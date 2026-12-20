//! Creates, lists, and removes local Codex profiles.

use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

/// An account as displayed by the picker and list command.
pub(crate) struct Profile {
    pub(crate) name: String,
    pub(crate) signed_in: Option<bool>,
    pub(crate) email: Option<String>,
}

fn dir() -> Result<PathBuf> {
    if let Some(dir) = env::var_os("CX_PROFILES_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let home = env::var_os("HOME").context("HOME is not set")?;
    Ok(Path::new(&home).join(".codex-profiles"))
}

fn check_existing_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        bail!("'{name}' is not a good name: use letters, digits, - and _");
    }
    if matches!(name, "login" | "list" | "help" | "default") {
        bail!("'{name}' is reserved, pick another name");
    }
    Ok(())
}

/// Checks whether a new account name can also be used as a launcher command.
pub(crate) fn check_name(name: &str) -> Result<()> {
    check_existing_name(name)?;
    // Older releases allowed these names. Existing profiles remain accessible in the picker.
    if matches!(name, "add" | "remove" | "codex" | "-h" | "--help") {
        bail!("'{name}' is reserved, pick another name");
    }
    Ok(())
}

/// Resolves a profile that already exists, including legacy names.
pub(crate) fn existing(name: &str) -> Result<PathBuf> {
    check_existing_name(name)?;
    let home = dir()?.join(name);
    match fs::metadata(&home) {
        Ok(metadata) if metadata.is_dir() => Ok(home),
        Ok(_) => bail!("{} is not a profile directory", home.display()),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            bail!("no account '{name}'; run: cx add {name}")
        }
        Err(error) => Err(error).with_context(|| format!("cannot access {}", home.display())),
    }
}

/// Creates a new profile and links any shared Codex configuration.
pub(crate) fn create(name: &str) -> Result<PathBuf> {
    check_name(name)?;
    let root = dir()?;
    fs::create_dir_all(&root).with_context(|| format!("cannot create {}", root.display()))?;
    let home = root.join(name);
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(&home) {
        if error.kind() == ErrorKind::AlreadyExists {
            bail!("'{name}' already exists; run: cx login {name}");
        }
        return Err(error).with_context(|| format!("cannot create {}", home.display()));
    }
    share_config(&home);
    Ok(home)
}

/// Signs out and deletes a profile, or unlinks a profile alias.
pub(crate) fn remove(name: &str) -> Result<()> {
    let home = existing(name)?;
    if !home.is_symlink() {
        crate::launch::logout(&home)?;
    }
    fs::remove_dir_all(&home).with_context(|| format!("cannot remove {}", home.display()))
}

/// Lists local profiles in name order with their Codex sign-in status.
pub(crate) fn all() -> Result<Vec<Profile>> {
    let root = dir()?;
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("cannot list {}", root.display())),
    };
    let mut profiles = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("cannot list {}", root.display()))?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if check_existing_name(&name).is_err() {
            continue;
        }
        let path = entry.path();
        match fs::metadata(&path) {
            Ok(metadata) if !metadata.is_dir() => continue,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", path.display()))
            }
            Ok(_) => {}
        }
        profiles.push(Profile {
            name,
            signed_in: crate::launch::signed_in(&path),
            email: email(&path.join("auth.json")),
        });
    }
    profiles.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(profiles)
}

fn share_config(profile: &Path) {
    let Some(user_home) = env::var_os("HOME") else {
        return;
    };
    let shared = Path::new(&user_home).join(".codex").join("config.toml");
    if shared.is_file() {
        if let Err(error) = symlink(&shared, profile.join("config.toml")) {
            eprintln!("could not link config.toml: {error}");
        }
    }
}

fn email(auth: &Path) -> Option<String> {
    let text = fs::read_to_string(auth).ok()?;
    let auth: serde_json::Value = serde_json::from_str(&text).ok()?;
    let token = auth.pointer("/tokens/id_token")?.as_str()?;
    let claims = URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&claims).ok()?;
    Some(claims.get("email")?.as_str()?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_allow_letters_digits_dash_and_underscore() {
        assert!(check_name("work-2_a").is_ok());
    }

    #[test]
    fn names_refuse_paths_and_empty() {
        assert!(check_name("a/b").is_err());
        assert!(check_name("..").is_err());
        assert!(check_name("").is_err());
    }

    #[test]
    fn names_refuse_command_words() {
        for name in ["list", "add", "help", "-h", "--help"] {
            assert!(check_name(name).is_err());
        }
        assert!(check_existing_name("--help").is_ok());
    }

    #[test]
    fn email_is_read_from_the_id_token_claims() {
        let claims = URL_SAFE_NO_PAD.encode(r#"{"email":"me@example.com"}"#);
        let auth = format!(r#"{{"tokens":{{"id_token":"x.{claims}.y"}}}}"#);
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("auth.json");
        fs::write(&file, auth).unwrap();
        assert_eq!(email(&file).as_deref(), Some("me@example.com"));
    }

    #[test]
    fn email_is_none_for_a_missing_file() {
        assert_eq!(email(Path::new("/nonexistent/auth.json")), None);
    }
}
