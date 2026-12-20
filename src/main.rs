mod launch;
mod menu;
mod profiles;
mod prompt;
mod ui;

use anyhow::Result;
use std::env;
use std::process::ExitCode;

const USAGE: &str = "cx: run Codex under separate accounts

usage:
  cx                     pick an account
  cx <name> [args...]    run codex as that account
  cx add [name]          add an account and sign it in
  cx login [name]        sign an account in again
  cx remove [name]       remove an account
  cx list                list accounts

accounts live in ~/.codex-profiles (override with CX_PROFILES_DIR).
a new account links ~/.codex/config.toml so settings stay shared.";

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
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

fn run(args: Vec<String>) -> Result<()> {
    let Some(first) = args.first().map(String::as_str) else {
        return menu::main();
    };
    let name = args.get(1).map(String::as_str);
    match first {
        "help" | "-h" | "--help" => {
            println!("{USAGE}");
            Ok(())
        }
        "list" => menu::list(),
        "add" => menu::add(name),
        "login" => menu::login(name),
        "remove" => menu::remove(name),
        profile => {
            let home = profiles::existing(profile)?;
            launch::codex(&home, &args[1..])
        }
    }
}
