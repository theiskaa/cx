use crate::profiles::{self, Profile};
use crate::{launch, prompt, ui};
use anyhow::{bail, Context, Result};

fn row(profile: &Profile) -> Vec<String> {
    let state = match (&profile.email, profile.signed_in) {
        (Some(email), Some(true)) => ui::dim(email),
        (None, Some(true)) => ui::dim("signed in"),
        (_, Some(false)) => ui::dim("not signed in"),
        (_, None) => ui::dim("sign-in status unknown"),
    };
    vec![profile.name.clone(), state]
}

fn lines(profiles: &[Profile]) -> Vec<String> {
    let rows: Vec<Vec<String>> = profiles.iter().map(row).collect();
    ui::columns(&rows)
}

pub fn main() -> Result<()> {
    if !ui::interactive() {
        println!("{}", crate::USAGE);
        return Ok(());
    }
    let profiles = profiles::all()?;
    if profiles.is_empty() {
        println!("No accounts yet.");
        return add(None);
    }

    let mut items = lines(&profiles);
    items.push(ui::cmd("+ Add an account"));
    items.push(ui::cmd("– Remove an account"));
    let choice = prompt::select("Run Codex as", &items, "run: cx <name>")?;

    match choice {
        n if n < profiles.len() => {
            let profile = &profiles[n];
            let home = profiles::existing(&profile.name)?;
            if profile.signed_in == Some(false) {
                launch::login(&home)?;
            }
            launch::codex(&home, &[])
        }
        n if n == profiles.len() => add(None),
        _ => remove(None),
    }
}

pub fn list() -> Result<()> {
    let profiles = profiles::all()?;
    if profiles.is_empty() {
        println!("No accounts yet; run: {}", ui::cmd("cx add"));
        return Ok(());
    }
    let rows: Vec<Vec<String>> = profiles
        .iter()
        .map(|profile| {
            let mark = if profile.signed_in == Some(true) {
                ui::ok()
            } else {
                ui::unknown()
            };
            let mut cells = row(profile);
            cells[0] = format!("{mark} {}", profile.name);
            cells
        })
        .collect();
    for line in ui::columns(&rows) {
        println!("{line}");
    }
    Ok(())
}

pub fn add(name: Option<&str>) -> Result<()> {
    let name = match name {
        Some(name) => name.to_owned(),
        None => prompt::name("Name for this account", "run: cx add <name>")?,
    };
    let home = profiles::create(&name)?;
    println!("Sign in to the account in your browser.");
    launch::login(&home)
        .with_context(|| format!("account {name} created; retry with: cx login {name}"))?;
    println!(
        "{} Added {name}. Run it with: {}",
        ui::ok(),
        ui::cmd(format!("cx {name}"))
    );
    Ok(())
}

pub fn login(name: Option<&str>) -> Result<()> {
    let name = pick(name, "Sign in again as", "run: cx login <name>")?;
    launch::login(&profiles::existing(&name)?)?;
    println!("{} Signed in {name}.", ui::ok());
    Ok(())
}

pub fn remove(name: Option<&str>) -> Result<()> {
    let name = pick(name, "Remove which account", "run: cx remove <name>")?;
    if !prompt::confirm(
        &format!("Remove {name} and its local profile data?"),
        "run: cx remove <name> in a terminal",
    )? {
        println!("Kept {name}.");
        return Ok(());
    }
    profiles::remove(&name)?;
    println!("{} Removed {name}.", ui::ok());
    Ok(())
}

fn pick(name: Option<&str>, question: &str, instead: &str) -> Result<String> {
    if let Some(name) = name {
        return Ok(name.to_owned());
    }
    let profiles = profiles::all()?;
    if profiles.is_empty() {
        bail!("no accounts yet; run: cx add");
    }
    let choice = prompt::select(question, &lines(&profiles), instead)?;
    Ok(profiles[choice].name.clone())
}
