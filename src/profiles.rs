//! Stores profiles under a separate directory for each provider.

use crate::{lifecycle::lock_account, provider::Provider};
use anyhow::{bail, Context, Result};
use std::io::ErrorKind;
use std::os::unix::fs::{symlink, DirBuilderExt};
use std::path::{Path, PathBuf};
use std::{env, fs};

/// A named account and the directory used by its provider.
pub(crate) struct Profile {
    pub(crate) provider: Provider,
    pub(crate) name: String,
    pub(crate) entry: PathBuf,
}

impl Profile {
    /// Returns the unambiguous command-line name for this account.
    pub(crate) fn shortcut(&self) -> String {
        format!("{}:{}", self.provider.id(), self.name)
    }

    /// Resolves the stable path used by the provider for credential storage.
    pub(crate) fn home(&self) -> Result<PathBuf> {
        self.entry
            .canonicalize()
            .with_context(|| format!("cannot resolve {}", self.entry.display()))
    }
}

/// Splits an optional provider prefix from a profile name.
pub(crate) fn selector(input: &str) -> Result<(Option<Provider>, &str)> {
    let Some((id, name)) = input.split_once(':') else {
        check_existing_name(input)?;
        return Ok((None, input));
    };
    let provider = Provider::ALL
        .into_iter()
        .find(|provider| provider.id() == id)
        .with_context(|| format!("unknown provider '{id}'; use codex or claude"))?;
    check_existing_name(name)?;
    Ok((Some(provider), name))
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

/// Finds exact matches without probing the sign-in state of unrelated accounts.
pub(crate) fn matches(input: &str, include_dangling: bool) -> Result<Vec<Profile>> {
    let (selected, name) = selector(input)?;
    let mut matches = Vec::new();
    for provider in Provider::ALL {
        if selected.is_some_and(|selected| provider != selected) {
            continue;
        }
        let Some(root) = provider.root()? else {
            if selected.is_some() {
                bail!("no profile directory configured for {}", provider.label());
            }
            continue;
        };
        let home = root.join(name);
        if is_profile(&home, include_dangling)? {
            matches.push(Profile {
                provider,
                name: name.to_owned(),
                entry: home,
            });
        }
    }
    Ok(matches)
}

fn is_profile(path: &Path, include_dangling: bool) -> Result<bool> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(metadata.is_dir()),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Ok(include_dangling && path.is_symlink())
        }
        Err(error) => Err(error).with_context(|| format!("cannot inspect {}", path.display())),
    }
}

/// Creates and signs in an account under the same name lock used by removal.
pub(crate) fn add(provider: Provider, name: &str) -> Result<()> {
    check_name(name)?;
    let root = provider
        .root()?
        .with_context(|| format!("no profile directory configured for {}", provider.label()))?;
    provider.require_installed()?;
    fs::create_dir_all(&root).with_context(|| format!("cannot create {}", root.display()))?;
    let home = root.join(name);
    let _lock = lock_account(&home)?;
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(&home) {
        if error.kind() == ErrorKind::AlreadyExists {
            bail!(
                "{} account '{name}' already exists; run: cx login {}:{name}",
                provider.label(),
                provider.id()
            );
        }
        return Err(error).with_context(|| format!("cannot create {}", home.display()));
    }
    if provider == Provider::Codex {
        share_config(&home);
    }
    let profile = Profile {
        provider,
        name: name.to_owned(),
        entry: home,
    };
    println!("Sign in to {} in your browser.", provider.label());
    provider.auth(&profile.home()?, "login").with_context(|| {
        format!(
            "account created; retry with: cx login {}",
            profile.shortcut()
        )
    })
}

/// Lists accounts grouped by provider and sorted by name within each group.
pub(crate) fn all(include_dangling: bool) -> Result<Vec<Profile>> {
    let mut profiles = Vec::new();
    for provider in Provider::ALL {
        let Some(root) = provider.root()? else {
            continue;
        };
        let entries = match fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("cannot list {}", root.display()))
            }
        };
        let start = profiles.len();
        for entry in entries {
            let entry = entry.with_context(|| format!("cannot list {}", root.display()))?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let home = entry.path();
            if check_existing_name(&name).is_ok() && is_profile(&home, include_dangling)? {
                profiles.push(Profile {
                    provider,
                    name,
                    entry: home,
                });
            }
        }
        profiles[start..].sort_by(|a, b| a.name.cmp(&b.name));
    }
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
}
