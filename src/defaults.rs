//! Stores the account opened by a plain `claude` or `codex` and handles those launches.

use crate::lifecycle::lock_names;
use crate::profiles::{self, Profile};
use crate::provider::{is_cx, on_path, Provider};
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::{env, fs};

const LINK: &str = ".cx-default";

// Records that the user chose the CLI's own configuration, so sign-in does not undo it.
const OWN: &str = ".";

/// Finds the default account, failing if it was deleted outside cx.
pub(crate) fn get(provider: Provider) -> Result<Option<Profile>> {
    match provider.root()? {
        Some(root) => load(provider, &root),
        None => Ok(None),
    }
}

fn load(provider: Provider, root: &Path) -> Result<Option<Profile>> {
    let Some(target) = default_entry(root)? else {
        return Ok(None);
    };
    match profiles::at(provider, root.join(target))? {
        Some(profile) => Ok(Some(profile)),
        // Opening another account here could silently use the wrong identity.
        None => bail!(
            "the default {} account no longer exists; run: cx default {}:<name>",
            provider.label(),
            provider.id()
        ),
    }
}

/// Reports whether this account is its provider's default.
pub(crate) fn is_default(profile: &Profile) -> bool {
    let target = profile.entry.parent().map(default_entry);
    matches!(
        (target, profiles::entry_name(&profile.entry)),
        (Some(Ok(Some(target))), Ok(name)) if target == name
    )
}

/// Makes this account its provider's default.
pub(crate) fn set(profile: &Profile) -> Result<()> {
    let root = profile.entry.parent().context("invalid profile path")?;
    let _lock = lock_names(root)?;
    point(root, &profiles::entry_name(&profile.entry)?)
}

/// Points the default at an entry in this root. The caller holds the names lock.
pub(crate) fn point(root: &Path, entry: &str) -> Result<()> {
    replace_link(Path::new(entry), &root.join(LINK))
}

/// Restores the provider's own configuration for plain launches.
///
/// The launcher stays because open shells may have cached its path; without a default it
/// runs the real CLI unchanged.
pub(crate) fn reset(provider: Provider) -> Result<()> {
    let root = provider
        .root()?
        .with_context(|| format!("no profile directory configured for {}", provider.label()))?;
    fs::create_dir_all(&root).with_context(|| format!("cannot create {}", root.display()))?;
    let _lock = lock_names(&root)?;
    point(&root, OWN)
}

/// Reports whether the user asked for the provider's own configuration.
pub(crate) fn is_reset(provider: Provider) -> Result<bool> {
    let Some(root) = provider.root()? else {
        return Ok(false);
    };
    Ok(target(&root)?.is_some_and(|target| target == OWN))
}

/// Clears the default after its entry was removed, unless another was chosen meanwhile.
pub(crate) fn forget(root: &Path, entry: &str) -> Result<bool> {
    let _lock = lock_names(root)?;
    if default_entry(root)?.is_none_or(|target| target != entry) {
        return Ok(false);
    }
    let link = root.join(LINK);
    fs::remove_file(&link).with_context(|| format!("cannot remove {}", link.display()))?;
    Ok(true)
}

/// Reads the directory name of the default account, which may no longer exist.
pub(crate) fn default_entry(root: &Path) -> Result<Option<String>> {
    Ok(target(root)?.filter(|target| target != OWN))
}

/// Runs the provider exactly as typed, adding only the default account.
pub(crate) fn open(provider: Provider, args: &[OsString]) -> Result<()> {
    // An explicit directory also keeps nested launches in the session's own account.
    let home = match provider.selected_home() {
        Some(_) => None,
        // The other provider's settings must not affect this one's plain command.
        None => match provider.configured_root()? {
            Some(root) => load(provider, &root)?
                .map(|profile| profile.home())
                .transpose()?,
            None => None,
        },
    };
    provider.exec(home.as_deref(), args)
}

/// Links the provider's name to cx in the directory that goes first on `PATH`.
/// Returns whether the link is new.
pub(crate) fn install_shim(provider: Provider) -> Result<bool> {
    let dir = shim_dir().context("set HOME to use a default account")?;
    fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    // Shells skip a dangling link, so deleting cx leaves the real CLI reachable. The path the
    // user runs is preferred because a package manager may resolve it to a versioned one.
    let program = match on_path("cx").into_iter().find(|file| is_cx(file)) {
        Some(program) => program,
        None => env::current_exe()
            .and_then(|program| program.canonicalize())
            .context("cannot locate cx")?,
    };
    let link = dir.join(provider.id());
    let is_new = !link.is_symlink();
    replace_link(&program, &link)?;
    Ok(is_new)
}

/// The directory holding the `claude` and `codex` links to cx.
pub(crate) fn shim_dir() -> Option<PathBuf> {
    let home = env::var_os("HOME").filter(|home| !home.is_empty())?;
    Some(PathBuf::from(home).join(crate::shell::SHIM_DIR))
}

fn target(root: &Path) -> Result<Option<String>> {
    let link = root.join(LINK);
    match fs::read_link(&link) {
        Ok(target) => Ok(target.to_str().map(str::to_owned)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", link.display())),
    }
}

fn replace_link(target: &Path, link: &Path) -> Result<()> {
    let mut staged = link.as_os_str().to_owned();
    staged.push(format!(".{}", std::process::id()));
    symlink(target, &staged)
        .and_then(|()| {
            fs::rename(&staged, link).inspect_err(|_| {
                let _ = fs::remove_file(&staged);
            })
        })
        .with_context(|| format!("cannot update {}", link.display()))
}
