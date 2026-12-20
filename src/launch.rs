//! Runs the installed Codex CLI with a profile's home directory.

use anyhow::{bail, Context, Result};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

fn command(home: &Path) -> Command {
    let mut cmd = Command::new("codex");
    cmd.env("CODEX_HOME", home);
    cmd
}

/// Replaces the launcher with Codex, forwarding its arguments.
pub(crate) fn codex(home: &Path, args: &[String]) -> Result<()> {
    let error = command(home).args(args).exec();
    bail!("cannot run codex: {error}")
}

/// Runs the interactive sign-in flow.
pub(crate) fn login(home: &Path) -> Result<()> {
    let status = command(home)
        .arg("login")
        .status()
        .context("cannot run codex login")?;
    if !status.success() {
        bail!("codex login did not finish");
    }
    Ok(())
}

/// Clears credentials through the storage backend configured for this profile.
pub(crate) fn logout(home: &Path) -> Result<()> {
    let status = command(home)
        .arg("logout")
        .status()
        .context("cannot run codex logout")?;
    if !status.success() {
        bail!("codex logout failed ({status}); kept {}", home.display());
    }
    Ok(())
}

/// Returns an unknown status when Codex cannot check credentials.
pub(crate) fn signed_in(home: &Path) -> Option<bool> {
    let output = command(home).args(["login", "status"]).output().ok()?;
    if output.status.success() {
        return Some(true);
    }
    // Codex also exits with 1 for configuration and credential-store errors.
    if output.status.code() == Some(1)
        && [&output.stderr, &output.stdout].iter().any(|stream| {
            String::from_utf8_lossy(stream)
                .lines()
                .any(|line| line.trim() == "Not logged in")
        })
    {
        return Some(false);
    }
    None
}
