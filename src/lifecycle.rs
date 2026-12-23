//! Serializes profile creation and removal and binds confirmation to an existing entry.

use crate::profiles::{self, Profile};
use anyhow::{bail, Context, Result};
use nix::fcntl::{open, Flock, FlockArg, OFlag};
use nix::sys::stat::Mode;
use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// Locks the name in its parent directory, including when the profile is absent.
pub(crate) fn lock_account(path: &Path) -> Result<Flock<File>> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("invalid profile name")?;
    lock(&path.with_file_name(format!(".cx-lock-{name}")))
}

/// Serializes changes to the names and default account within a provider's root.
pub(crate) fn lock_names(root: &Path) -> Result<Flock<File>> {
    lock(&root.join(".cx-names-lock"))
}

fn lock(path: &Path) -> Result<Flock<File>> {
    // Keep the lock file after unlocking so all contenders lock the same inode.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("cannot open lock {}", path.display()))?;
    Flock::lock(lock, FlockArg::LockExclusive)
        .map_err(|(_, error)| error)
        .with_context(|| format!("cannot lock {}", path.display()))
}

/// Serializes sign-in with removal of the selected account directory.
pub(crate) fn login(profile: &Profile) -> Result<()> {
    let home = profile.home()?;
    let original = File::open(&home)?;
    // Aliases to another profile in this root share the target account's lock.
    let lock_path = if home.parent() == profile.entry.parent() {
        &home
    } else {
        &profile.entry
    };
    let _lock = lock_account(lock_path)?;
    let current = fs::metadata(&profile.entry)?;
    let pinned = original.metadata()?;
    if !same_entry(&current, &pinned) || profile.home()? != home {
        bail!(
            "account changed before sign-in: {}",
            profile.entry.display()
        );
    }
    profile.provider.auth(&home, "login")
}

pub(crate) fn same_entry(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    (left.dev(), left.ino()) == (right.dev(), right.ino())
}

/// Holds the original entry open so its inode cannot be reused during confirmation.
pub(crate) struct Removal<'a> {
    profile: &'a Profile,
    original: File,
    label: Option<String>,
}

impl<'a> Removal<'a> {
    /// Pins a directory or the symlink itself before displaying the confirmation.
    pub(crate) fn prepare(profile: &'a Profile) -> Result<Self> {
        #[cfg(target_os = "linux")]
        let flags = nix::libc::O_PATH | nix::libc::O_NOFOLLOW;
        #[cfg(target_os = "macos")]
        let flags = if profile.entry.is_symlink() {
            nix::libc::O_SYMLINK
        } else {
            nix::libc::O_NOFOLLOW | nix::libc::O_DIRECTORY
        };
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let flags = nix::libc::O_NOFOLLOW;
        // OpenOptions masks O_ACCMODE, which includes O_PATH on musl.
        let flags = OFlag::from_bits_retain(flags) | OFlag::O_CLOEXEC;
        let original = open(profile.entry.as_path(), flags, Mode::empty())
            .map(File::from)
            .with_context(|| format!("cannot open {}", profile.entry.display()))?;
        Ok(Self {
            profile,
            original,
            label: profiles::label(&profile.entry)?,
        })
    }

    /// Removes the confirmed entry while excluding concurrent adds and removals.
    pub(crate) fn confirm(self) -> Result<()> {
        let entry = &self.profile.entry;
        let _lock = lock_account(entry)?;
        let original = self.original.metadata()?;
        let verify = || -> Result<()> {
            let current = fs::symlink_metadata(entry)
                .with_context(|| format!("account changed before removal: {}", entry.display()))?;
            if !same_entry(&current, &original) || profiles::label(entry)? != self.label {
                bail!("account changed before removal: {}", entry.display());
            }
            Ok(())
        };
        verify()?;
        if original.is_symlink() {
            fs::remove_file(entry)
        } else {
            self.profile
                .provider
                .auth(&entry.canonicalize()?, "logout")?;
            verify()?;
            fs::remove_dir_all(entry).inspect_err(|_| {
                // The name may already be gone, but a retry needs it to find what is left.
                if let Some(label) = &self.label {
                    let _ = profiles::set_label(entry, label);
                }
            })
        }
        .with_context(|| format!("cannot remove {}", entry.display()))
    }
}
