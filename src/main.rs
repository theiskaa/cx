mod defaults;
mod headless;
mod lifecycle;
mod menu;
mod profiles;
mod prompt;
mod provider;
mod shell;
mod ui;

use anyhow::{bail, ensure, Context, Result};
use provider::Provider;
use std::path::Path;
use std::process::ExitCode;
use std::{env, ffi::OsString};

const USAGE: &str = "cx: run Codex and Claude Code under separate accounts

usage:
  cx                     pick an account
  cx <name> [args...]    run the CLI for that account
  cx add [name]          add an account and sign it in
  cx login [name]        sign an account in again
  cx remove [name]       remove an account
  cx rename [name] [new] rename an account
  cx list                list accounts
  cx default [name]      show or choose the account plain claude or codex opens
  cx default --reset <claude|codex>
                         go back to the CLI's own configuration

Use codex:<name> or claude:<name> to select a provider directly.
When a name matches both providers, cx asks which account to use.
Without a terminal, Codex accounts run through codex exec:
  git diff | cx work \"review this\"";

fn main() -> ExitCode {
    let mut args = env::args_os();
    let program = args.next().unwrap_or_default();
    let args: Vec<_> = args.collect();
    // The default-account launchers are links to cx named after each provider.
    let provider = Path::new(&program)
        .file_name()
        .and_then(|name| Provider::from_id(name.to_str()?));
    let result = match provider {
        Some(provider) => defaults::open(provider, &args),
        None => run(args),
    };
    match result {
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
    let text = |index: usize| {
        args.get(index)
            .map(|value| value.to_str().context("account name must be valid UTF-8"))
            .transpose()
    };
    let name = || {
        ensure!(args.len() <= 2, "usage: cx {verb} [name]");
        text(1)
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
        "rename" => {
            ensure!(args.len() <= 3, "usage: cx rename [name] [new name]");
            menu::rename(text(1)?, text(2)?)
        }
        "default" if args.get(1).is_some_and(|arg| arg == "--reset") => {
            let provider = text(2)?.and_then(Provider::from_id);
            match provider {
                Some(provider) if args.len() == 3 => menu::reset_default(provider),
                _ => bail!("usage: cx default --reset <claude|codex>"),
            }
        }
        "default" => match name()? {
            Some(name) => menu::set_default(name),
            None => menu::show_defaults(),
        },
        profile => menu::run(profile, &args[1..]),
    }
}
