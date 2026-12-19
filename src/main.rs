use std::env;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "cx: run Codex under separate accounts

usage:
  cx login <name>        sign a profile in (creates it on first use)
  cx <name> [args...]    run codex as that profile
  cx list                list profiles

profiles live in ~/.codex-profiles (override with CX_PROFILES_DIR).
a new profile links ~/.codex/config.toml so settings stay shared.";

const RESERVED: [&str; 4] = ["login", "list", "help", "default"];

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("cx: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<(), String> {
    let Some(first) = args.first().map(String::as_str) else {
        println!("{USAGE}");
        return Ok(());
    };
    match first {
        "help" | "-h" | "--help" => {
            println!("{USAGE}");
            Ok(())
        }
        "list" => list(),
        "login" => {
            let name = args.get(1).ok_or("usage: cx login <name>")?;
            let home = prepare(name)?;
            launch(&home, &["login".to_string()])
        }
        name => {
            let home = existing(name)?;
            launch(&home, &args[1..])
        }
    }
}

fn profiles_dir() -> Result<PathBuf, String> {
    if let Some(dir) = env::var_os("CX_PROFILES_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let home = env::var_os("HOME").ok_or("HOME is not set")?;
    Ok(Path::new(&home).join(".codex-profiles"))
}

fn check_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(format!(
            "bad profile name '{name}': use letters, digits, - and _"
        ));
    }
    if RESERVED.contains(&name) {
        return Err(format!("'{name}' is reserved, pick another name"));
    }
    Ok(())
}

fn existing(name: &str) -> Result<PathBuf, String> {
    check_name(name)?;
    let home = profiles_dir()?.join(name);
    if !home.is_dir() {
        return Err(format!("no profile '{name}'; run: cx login {name}"));
    }
    Ok(home)
}

fn prepare(name: &str) -> Result<PathBuf, String> {
    check_name(name)?;
    let home = profiles_dir()?.join(name);
    if home.is_dir() {
        return Ok(home);
    }
    fs::create_dir_all(&home).map_err(|e| format!("cannot create {}: {e}", home.display()))?;
    share_config(&home);
    Ok(home)
}

fn share_config(profile: &Path) {
    let Some(user_home) = env::var_os("HOME") else {
        return;
    };
    let shared = Path::new(&user_home).join(".codex").join("config.toml");
    if shared.is_file() {
        if let Err(e) = symlink(&shared, profile.join("config.toml")) {
            eprintln!("cx: could not link config.toml: {e}");
        }
    }
}

fn list() -> Result<(), String> {
    let dir = profiles_dir()?;
    let Ok(entries) = fs::read_dir(&dir) else {
        println!("no profiles yet; run: cx login <name>");
        return Ok(());
    };
    let mut names: Vec<(String, bool)> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let signed_in = e.path().join("auth.json").is_file();
            e.file_name().into_string().ok().map(|n| (n, signed_in))
        })
        .collect();
    names.sort();
    if names.is_empty() {
        println!("no profiles yet; run: cx login <name>");
    }
    for (name, signed_in) in names {
        let state = if signed_in {
            "signed in"
        } else {
            "not signed in"
        };
        println!("{name}\t{state}");
    }
    Ok(())
}

fn launch(home: &Path, args: &[String]) -> Result<(), String> {
    let error = Command::new("codex")
        .env("CODEX_HOME", home)
        .args(args)
        .exec();
    Err(format!("cannot run codex: {error}"))
}
