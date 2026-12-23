//! Account selection shared by launch, login, and removal.

use crate::profiles::{self, Profile};
use crate::provider::{Provider, Status};
use crate::{defaults, prompt, shell, ui};
use anyhow::{bail, ensure, Context, Result};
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
            let mut row = vec![name, ui::dim(status.label())];
            if defaults::is_default(profile) {
                row.push(ui::dim("default"));
            }
            if is_repeated(profile, profiles) {
                row.push(ui::dim(profile.entry.display()));
            }
            row
        })
        .collect::<Vec<_>>();
    ui::columns(&rows)
}

fn is_repeated(profile: &Profile, profiles: &[Profile]) -> bool {
    let same = |other: &&Profile| other.shortcut() == profile.shortcut();
    profiles.iter().filter(same).count() > 1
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
    items.push(ui::cmd("~ Rename an account"));
    items.push(ui::cmd("– Remove an account"));
    let choice = prompt::select("Choose an account", &items, "run: cx <name>")?;
    if let Some(profile) = profiles.get(choice) {
        let home = profile.home()?;
        if matches!(profile.provider.status(&home), Status::SignedOut) {
            crate::lifecycle::login(profile)?;
            report_default(adopt_first(profile))?;
        }
        profile.provider.launch(&home, &[])
    } else if choice == profiles.len() {
        add(None)
    } else if choice == profiles.len() + 1 {
        rename(None, None)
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
    let profile = profiles::add(provider, name)?;
    println!(
        "{} Added {} account {name}. Run it with: {}",
        ui::ok(),
        provider.label(),
        ui::cmd(format!("cx {name}"))
    );
    let has_default = adopt_first(&profile);
    if matches!(has_default, Ok(false)) {
        println!(
            "To open it with a plain {}, run: {}",
            ui::cmd(provider.id()),
            ui::cmd(format!("cx default {}", profile.shortcut()))
        );
    }
    report_default(has_default)
}

/// Makes a first account the default unless the CLI already has a sign-in of its own.
/// Returns whether the provider has a default afterwards.
fn adopt_first(profile: &Profile) -> Result<bool> {
    let provider = profile.provider;
    if defaults::get(provider)?.is_some() {
        return Ok(true);
    }
    let accounts = profiles::all(false)?;
    let is_only = accounts.iter().filter(|p| p.provider == provider).count() == 1;
    if !is_only || defaults::is_reset(provider)? || !provider.is_signed_out_by_default() {
        return Ok(false);
    }
    use_as_default(profile)?;
    Ok(true)
}

// The sign-in itself succeeded, so a problem with the default is only a warning.
fn report_default(result: Result<bool>) -> Result<()> {
    match result {
        Err(error) if prompt::is_cancel(&error) => Err(error),
        Err(error) => {
            eprintln!("could not set the default account: {error:#}");
            Ok(())
        }
        Ok(_) => Ok(()),
    }
}

fn use_as_default(profile: &Profile) -> Result<()> {
    defaults::set(profile)?;
    println!(
        "{} {} is the default for {}.",
        ui::ok(),
        profile.shortcut(),
        ui::cmd(profile.provider.id())
    );
    shell::connect(profile.provider)
}

/// Chooses the account opened by the plain CLI command.
pub(crate) fn set_default(input: &str) -> Result<()> {
    use_as_default(&pick(Some(input), "Open which account by default?", false)?)
}

/// Shows what each plain CLI command opens and finishes any missing shell setup.
pub(crate) fn show_defaults() -> Result<()> {
    let mut chosen = Vec::new();
    let mut failed = false;
    let mut rows = Vec::new();
    for provider in Provider::ALL {
        let default = match defaults::get(provider) {
            Ok(default) => default,
            Err(error) => {
                rows.push(vec![provider.id().to_owned(), format!("{error:#}")]);
                failed = true;
                continue;
            }
        };
        let opens = match (provider.selected_home(), &default) {
            (Some(home), _) => format!(
                "{} (from {})",
                home.to_string_lossy(),
                provider.home_variable()
            ),
            (None, Some(profile)) => profile.shortcut(),
            (None, None) => format!("{} (no default account)", provider.own_home()),
        };
        rows.push(vec![provider.id().to_owned(), opens]);
        if let Some(profile) = default {
            if provider.selected_home().is_some() {
                rows.push(vec![
                    String::new(),
                    format!("{} in a new terminal", profile.shortcut()),
                ]);
            }
            chosen.push(provider);
        }
    }
    for row in ui::columns(&rows) {
        println!("{row}");
    }
    if chosen.is_empty() && !failed {
        println!("Choose one with: {}", ui::cmd("cx default <name>"));
    }
    chosen.into_iter().try_for_each(shell::connect)
}

/// Stops cx from choosing an account for the plain CLI command.
pub(crate) fn reset_default(provider: Provider) -> Result<()> {
    defaults::reset(provider)?;
    report_own_home(provider);
    Ok(())
}

fn report_own_home(provider: Provider) {
    println!(
        "{} {} opens {} again.",
        ui::ok(),
        ui::cmd(provider.id()),
        provider.own_home()
    );
}

/// Renames an account, keeping its sign-in, history, and default status.
pub(crate) fn rename(input: Option<&str>, new: Option<&str>) -> Result<()> {
    let profile = pick(input, "Rename which account?", true)?;
    let new = match new {
        Some(new) => new.to_owned(),
        None => prompt::name("New name", "run: cx rename <name> <new name>")?,
    };
    let (provider, name) = profiles::selector(&new)?;
    ensure!(
        provider.is_none_or(|provider| provider == profile.provider),
        "an account cannot move to another provider; add a new one instead"
    );
    let old = profile.shortcut();
    profiles::rename(&profile, name)?;
    println!(
        "{} Renamed {old} to {}:{name}.",
        ui::ok(),
        profile.provider.id()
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
                    if matches.iter().any(|profile| is_repeated(profile, &matches)) {
                        let entries = matches
                            .iter()
                            .map(|profile| profile.entry.display().to_string())
                            .collect::<Vec<_>>()
                            .join(" and ");
                        bail!(
                            "multiple accounts named '{input}': {entries}; \
                             run cx rename in a terminal to tell them apart"
                        );
                    }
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
    let profile = match Provider::from_id(input) {
        // An older account may itself be named after a provider.
        Some(provider) if profiles::matches(input, false)?.is_empty() => defaults::get(provider)?
            .with_context(|| {
            format!("no default {input} account; run: cx default {input}:<name>")
        })?,
        _ => pick(Some(input), "Run which account?", false)?,
    };
    profile.provider.launch(&profile.home()?, args)
}

/// Signs in to the selected account.
pub(crate) fn login(input: Option<&str>) -> Result<()> {
    let profile = pick(input, "Sign in to which account?", false)?;
    crate::lifecycle::login(&profile)?;
    println!("{} Signed in {}.", ui::ok(), profile.shortcut());
    report_default(adopt_first(&profile))
}

/// Confirms the provider and name before signing out and deleting local data.
pub(crate) fn remove(input: Option<&str>) -> Result<()> {
    let profile = pick(input, "Remove which account?", true)?;
    let shortcut = profile.shortcut();
    let removal = crate::lifecycle::Removal::prepare(&profile)?;
    if !prompt::confirm(
        &format!("Remove {shortcut} and its local profile data?"),
        false,
        &format!("run: cx remove {shortcut} in a terminal"),
    )? {
        println!("Kept {shortcut}.");
        return Ok(());
    }
    let entry = profiles::entry_name(&profile.entry);
    removal.confirm()?;
    println!("{} Removed {shortcut}.", ui::ok());
    let root = profile.entry.parent().context("invalid profile path")?;
    if defaults::forget(root, &entry?)? {
        report_own_home(profile.provider);
    }
    Ok(())
}
