//! Stores profiles under a separate directory for each provider.

use crate::defaults;
use crate::lifecycle::{lock_account, lock_names, same_entry};
use crate::provider::Provider;
use anyhow::{bail, Context, Result};
use std::io::ErrorKind;
use std::os::unix::fs::{symlink, DirBuilderExt};
use std::path::{Path, PathBuf};
use std::{env, fs};

const LABEL: &str = ".cx-name";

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
    let provider = Provider::from_id(id)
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
    if matches!(
        name,
        "add" | "remove" | "rename" | "codex" | "claude" | "-h" | "--help"
    ) {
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
        for entry in find(&root, name, include_dangling)? {
            matches.push(Profile {
                provider,
                name: name.to_owned(),
                entry,
            });
        }
    }
    Ok(matches)
}

/// Finds every entry with this name. Copying a renamed account's directory also copies its
/// name, so there can be more than one.
fn find(root: &Path, name: &str, include_dangling: bool) -> Result<Vec<PathBuf>> {
    let direct = root.join(name);
    let mut found = Vec::new();
    if is_profile(&direct, include_dangling)? && label(&direct)?.is_none() {
        found.push(direct);
    }
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(error).with_context(|| format!("cannot list {}", root.display())),
    };
    // Problems in unrelated entries must not block this account.
    found.extend(
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|entry| matches!(label(entry), Ok(Some(label)) if label == name)),
    );
    Ok(found)
}

/// Reads the name set by `cx rename`, if it differs from the directory name.
pub(crate) fn label(entry: &Path) -> Result<Option<String>> {
    if entry.is_symlink() {
        return Ok(None);
    }
    let file = entry.join(LABEL);
    match fs::read_to_string(&file) {
        Ok(text) => {
            let name = text.trim();
            Ok(check_existing_name(name).is_ok().then(|| name.to_owned()))
        }
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(error) => Err(error).with_context(|| format!("cannot read {}", file.display())),
    }
}

/// Returns the entry's name on disk, which can differ in case from the path used to find it.
pub(crate) fn entry_name(entry: &Path) -> Result<String> {
    let path = if entry.is_symlink() {
        link_on_disk(entry)?
    } else {
        entry
            .canonicalize()
            .with_context(|| format!("cannot resolve {}", entry.display()))?
    };
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .context("invalid profile name")
}

// Canonicalizing a link would name its target instead.
fn link_on_disk(link: &Path) -> Result<PathBuf> {
    let inspect = || format!("cannot inspect {}", link.display());
    let metadata = fs::symlink_metadata(link).with_context(inspect)?;
    let root = link.parent().context("invalid profile path")?;
    let on_disk = fs::read_dir(root)
        .with_context(inspect)?
        .flatten()
        .find(|entry| {
            entry
                .metadata()
                .is_ok_and(|found| same_entry(&found, &metadata))
        });
    Ok(on_disk.map_or_else(|| link.to_owned(), |entry| entry.path()))
}

/// Loads the account stored at this entry, if it exists.
pub(crate) fn at(provider: Provider, entry: PathBuf) -> Result<Option<Profile>> {
    if !is_profile(&entry, false)? {
        return Ok(None);
    }
    let name = match label(&entry)? {
        Some(label) => label,
        None => entry_name(&entry)?,
    };
    Ok(Some(Profile {
        provider,
        name,
        entry,
    }))
}

/// Renames an account without moving its directory. Claude Code derives its keychain entry
/// from that path, and both providers store absolute paths inside it.
pub(crate) fn rename(profile: &Profile, name: &str) -> Result<()> {
    check_name(name)?;
    let entry = &profile.entry;
    let root = entry.parent().context("invalid profile path")?;
    let _names = lock_names(root)?;
    let current = fs::symlink_metadata(entry)
        .with_context(|| format!("cannot inspect {}", entry.display()))?;
    let is_other = |path: &Path| {
        fs::symlink_metadata(path).is_ok_and(|metadata| !same_entry(&metadata, &current))
    };
    if find(root, name, true)?.iter().any(|found| is_other(found)) {
        bail!(
            "{} account '{name}' already exists",
            profile.provider.label()
        );
    }
    if !current.is_symlink() {
        return set_label(entry, name);
    }
    let renamed = root.join(name);
    if is_other(&renamed) {
        bail!("{} is used by another account", renamed.display());
    }
    let was_default = defaults::is_default(profile);
    let default = defaults::default_entry(root)?;
    if !was_default && default.is_some_and(|default| default.eq_ignore_ascii_case(name)) {
        bail!(
            "'{name}' is still the missing default account; first run: cx default {}",
            profile.shortcut()
        );
    }
    fs::rename(entry, &renamed).with_context(|| format!("cannot rename {}", entry.display()))?;
    if was_default {
        defaults::point(root, name)?;
    }
    Ok(())
}

/// Stores the account name, which is implied when it matches the directory.
pub(crate) fn set_label(entry: &Path, name: &str) -> Result<()> {
    let file = entry.join(LABEL);
    let result = if entry_name(entry)? == name {
        match fs::remove_file(&file) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            result => result,
        }
    } else {
        let staged = entry.join(format!("{LABEL}.new"));
        fs::write(&staged, format!("{name}\n")).and_then(|()| fs::rename(&staged, &file))
    };
    result.with_context(|| format!("cannot update {}", file.display()))
}

/// Picks an unused directory, since a renamed account keeps the one it was created with.
fn free_entry(root: &Path, name: &str) -> Result<PathBuf> {
    // Reusing the directory of a missing default would silently make this account the default.
    let default = defaults::default_entry(root)?;
    let mut candidate = name.to_owned();
    let mut suffix = 2;
    loop {
        let entry = root.join(&candidate);
        match fs::symlink_metadata(&entry) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let is_default = |default: &String| default.eq_ignore_ascii_case(&candidate);
                if !default.as_ref().is_some_and(is_default) {
                    return Ok(entry);
                }
            }
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", entry.display()))
            }
            Ok(_) => {}
        }
        candidate = format!("{name}-{suffix}");
        suffix += 1;
    }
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
pub(crate) fn add(provider: Provider, name: &str) -> Result<Profile> {
    check_name(name)?;
    let root = provider
        .root()?
        .with_context(|| format!("no profile directory configured for {}", provider.label()))?;
    provider.require_installed()?;
    fs::create_dir_all(&root).with_context(|| format!("cannot create {}", root.display()))?;
    let names = lock_names(&root)?;
    if !find(&root, name, true)?.is_empty() {
        bail!(
            "{} account '{name}' already exists; run: cx login {}:{name}",
            provider.label(),
            provider.id()
        );
    }
    let home = free_entry(&root, name)?;
    let _lock = lock_account(&home)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&home)
        .with_context(|| format!("cannot create {}", home.display()))?;
    set_label(&home, name)?;
    // Sign-in waits for the browser, so other accounts must not wait for it.
    drop(names);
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
    })?;
    Ok(profile)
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
            // One unreadable entry must not hide the other accounts.
            let name = label(&home).ok().flatten().unwrap_or(name);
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
