mod lifecycle;
mod menu;
mod profiles;
mod prompt;
mod provider;
mod ui;

use anyhow::{ensure, Context, Result};
use std::process::ExitCode;
use std::{env, ffi::OsString};

const USAGE: &str = "cx: run Codex and Claude Code under separate accounts

usage:
  cx                     pick an account
  cx <name> [args...]    run the CLI for that account
  cx add [name]          add an account and sign it in
  cx login [name]        sign an account in again
  cx remove [name]       remove an account
  cx list                list accounts

Use codex:<name> or claude:<name> to select a provider directly.
When a name matches both providers, cx asks which account to use.";

fn main() -> ExitCode {
    match run(env::args_os().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if prompt::is_cancel(&error) => {
            eprintln!("Stopped.");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("{} {error:#}", ui::fail());
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<OsString>) -> Result<()> {
    let Some(first) = args.first() else {
        return menu::main();
    };
    let verb = first
        .to_str()
        .context("command or account name must be valid UTF-8")?;
    let name = || {
        ensure!(args.len() <= 2, "usage: cx {verb} [name]");
        args.get(1)
            .map(|value| value.to_str().context("account name must be valid UTF-8"))
            .transpose()
    };
    match verb {
        "help" | "-h" | "--help" => {
            println!("{USAGE}");
            Ok(())
        }
        "list" => {
            ensure!(args.len() == 1, "usage: cx list");
            menu::list()
        }
        "add" => menu::add(name()?),
        "login" => menu::login(name()?),
        "remove" => menu::remove(name()?),
        profile => menu::run(profile, &args[1..]),
    }
}
