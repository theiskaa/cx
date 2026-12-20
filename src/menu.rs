//! Account selection shared by launch, login, and removal.

use crate::profiles::{self, Profile};
use crate::provider::{Provider, Status};
use crate::{prompt, ui};
use anyhow::{bail, Result};
use std::ffi::OsString;

fn rows(profiles: &[Profile], marks: bool) -> Vec<String> {
    let rows = profiles
        .iter()
        .map(|profile| {
            let status = profile
                .home()
                .map_or(Status::Unknown, |home| profile.provider.status(&home));
            let mut name = format!("{}  {}", profile.provider.label(), profile.name);
            if marks {
                let mark = match status {
                    Status::SignedIn(_) | Status::External(_) => ui::ok(),
                    _ => ui::unknown(),
                };
                name = format!("{mark} {name}");
            }
            vec![name, ui::dim(status.label())]
        })
        .collect::<Vec<_>>();
    ui::columns(&rows)
}

/// Opens the picker, including actions for creating and removing accounts.
pub(crate) fn main() -> Result<()> {
    if !ui::interactive() {
        println!("{}", crate::USAGE);
        return Ok(());
    }
    let profiles = profiles::all(false)?;
    if profiles.is_empty() {
        println!("No accounts yet.");
        return add(None);
    }
    let mut items = rows(&profiles, false);
    items.push(ui::cmd("+ Add an account"));
    items.push(ui::cmd("– Remove an account"));
    let choice = prompt::select("Choose an account", &items, "run: cx <name>")?;
    if let Some(profile) = profiles.get(choice) {
        let home = profile.home()?;
        if matches!(profile.provider.status(&home), Status::SignedOut) {
            crate::lifecycle::login(profile)?;
        }
        profile.provider.launch(&home, &[])
    } else if choice == profiles.len() {
        add(None)
    } else {
        remove(None)
    }
}

/// Lists all accounts with provider and sign-in state.
pub(crate) fn list() -> Result<()> {
    let profiles = profiles::all(false)?;
    if profiles.is_empty() {
        println!("No accounts yet; run: {}", ui::cmd("cx add"));
    }
    for row in rows(&profiles, true) {
        println!("{row}");
    }
    Ok(())
}

/// Creates an account, asking for its provider in a terminal.
pub(crate) fn add(input: Option<&str>) -> Result<()> {
    let input = match input {
        Some(input) => input.to_owned(),
        None => prompt::name("Name for this account", "run: cx add <provider>:<name>")?,
    };
    let (provider, name) = profiles::selector(&input)?;
    profiles::check_name(name)?;
    let provider = match provider {
        Some(provider) => provider,
        None if ui::interactive() => {
            let items = Provider::ALL.map(|p| p.label().to_owned());
            Provider::ALL
                [prompt::select("Choose a provider", &items, "use a provider:name shortcut")?]
        }
        None => Provider::Codex,
    };
    profiles::add(provider, name)?;
    println!(
        "{} Added {} account {name}. Run it with: {}",
        ui::ok(),
        provider.label(),
        ui::cmd(format!("cx {name}"))
    );
    Ok(())
}

fn pick(input: Option<&str>, question: &str, include_dangling: bool) -> Result<Profile> {
    let mut profiles = match input {
        Some(input) => {
            let mut matches = profiles::matches(input, include_dangling)?;
            match matches.len() {
                0 => bail!("no account '{input}'; run: cx add {input}"),
                1 => return Ok(matches.remove(0)),
                _ if !ui::interactive() => {
                    let choices = matches
                        .iter()
                        .map(Profile::shortcut)
                        .collect::<Vec<_>>()
                        .join(" or ");
                    bail!("multiple accounts named '{input}'; choose {choices}");
                }
                _ => matches,
            }
        }
        None => profiles::all(include_dangling)?,
    };
    if profiles.is_empty() {
        bail!("no accounts yet; run: cx add");
    }
    let choice = prompt::select(question, &rows(&profiles, false), "pass an account name")?;
    Ok(profiles.swap_remove(choice))
}

/// Resolves a shortcut and forwards remaining arguments to its CLI.
pub(crate) fn run(input: &str, args: &[OsString]) -> Result<()> {
    let profile = pick(Some(input), "Run which account?", false)?;
    profile.provider.launch(&profile.home()?, args)
}

/// Signs in to the selected account.
pub(crate) fn login(input: Option<&str>) -> Result<()> {
    let profile = pick(input, "Sign in to which account?", false)?;
    crate::lifecycle::login(&profile)?;
    println!("{} Signed in {}.", ui::ok(), profile.shortcut());
    Ok(())
}

/// Confirms the provider and name before signing out and deleting local data.
pub(crate) fn remove(input: Option<&str>) -> Result<()> {
    let profile = pick(input, "Remove which account?", true)?;
    let shortcut = profile.shortcut();
    let removal = crate::lifecycle::Removal::prepare(&profile)?;
    if !prompt::confirm(
        &format!("Remove {shortcut} and its local profile data?"),
        &format!("run: cx remove {shortcut} in a terminal"),
    )? {
        println!("Kept {shortcut}.");
        return Ok(());
    }
    removal.confirm()?;
    println!("{} Removed {shortcut}.", ui::ok());
    Ok(())
}
