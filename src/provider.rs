//! Provider-specific commands, credential status, and profile locations.

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// An installed CLI that can manage account credentials.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Provider {
    Codex,
    Claude,
}

/// Authentication state reported by the provider.
pub(crate) enum Status {
    SignedIn(Option<String>),
    External(String),
    SignedOut,
    Unknown,
}

impl Status {
    /// Describes the active identity or the reason it is unavailable.
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::SignedIn(Some(email)) => email,
            Self::SignedIn(None) => "signed in",
            Self::External(source) => source,
            Self::SignedOut => "not signed in",
            Self::Unknown => "sign-in status unknown",
        }
    }
}

impl Provider {
    /// Display order in the provider and account pickers.
    pub(crate) const ALL: [Self; 2] = [Self::Codex, Self::Claude];

    /// The executable name and prefix used by direct shortcuts.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }

    /// Human-readable tool name.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
        }
    }

    /// Resolves the provider's storage root and rejects overlapping account trees.
    pub(crate) fn root(self) -> Result<Option<PathBuf>> {
        let Some(root) = self.configured_root()? else {
            return Ok(None);
        };
        let other = match self {
            Self::Codex => Self::Claude,
            Self::Claude => Self::Codex,
        };
        let here = resolved_root(&root)?;
        if let Some(other_root) = other.configured_root()? {
            let there = resolved_root(&other_root)?;
            if here.starts_with(&there) || there.starts_with(&here) {
                bail!(
                    "Codex and Claude Code need separate profile directories: {} and {}",
                    root.display(),
                    other_root.display()
                );
            }
        }
        Ok(Some(here))
    }

    fn configured_root(self) -> Result<Option<PathBuf>> {
        let (variable, folder) = match self {
            Self::Codex => ("CX_PROFILES_DIR", ".codex-profiles"),
            Self::Claude => ("CX_CLAUDE_PROFILES_DIR", ".claude-profiles"),
        };
        let root = match env::var_os(variable) {
            Some(dir) if dir.is_empty() => bail!("{variable} is empty"),
            Some(dir) => PathBuf::from(dir),
            None => match env::var_os("HOME") {
                Some(home) => PathBuf::from(home).join(folder),
                None => return Ok(None),
            },
        };
        Ok(Some(std::path::absolute(root)?))
    }

    /// Checks that this CLI is executable before allocating a profile.
    pub(crate) fn require_installed(self) -> Result<()> {
        let path = env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
        let installed = env::split_paths(&path).any(|dir| {
            let file = dir.join(self.id());
            file.is_file() && nix::unistd::access(&file, nix::unistd::AccessFlags::X_OK).is_ok()
        });
        if !installed {
            bail!(
                "cannot find executable '{}' on PATH; install {} before adding an account",
                self.id(),
                self.label()
            );
        }
        Ok(())
    }

    fn command(self, home: &Path) -> Command {
        let mut cmd = Command::new(self.id());
        match self {
            Self::Codex => cmd.env("CODEX_HOME", home),
            Self::Claude => cmd
                .env("CLAUDE_CONFIG_DIR", home)
                .env_remove("CLAUDE_SECURESTORAGE_CONFIG_DIR"),
        };
        cmd
    }

    /// Replaces cx with the selected CLI and forwards the user's arguments.
    pub(crate) fn launch(self, home: &Path, args: &[OsString]) -> Result<()> {
        if self == Self::Claude {
            match claude_auth_options(args) {
                Some(options) => {
                    if let Status::External(source) = self.status_with_options(home, &options) {
                        eprintln!("Claude Code is using {source} for this launch.");
                    }
                }
                None => eprintln!(
                    "Could not determine Claude authentication from the supplied options."
                ),
            }
        }
        let error = self.command(home).args(args).exec();
        bail!("cannot run {}: {error}", self.id())
    }

    /// Runs login or logout with the same profile directory used at launch.
    pub(crate) fn auth(self, home: &Path, action: &str) -> Result<()> {
        let mut cmd = self.command(home);
        if self == Self::Claude {
            cmd.arg("auth");
        }
        let status = cmd
            .arg(action)
            .status()
            .with_context(|| format!("cannot run {} {action}", self.label()))?;
        if !status.success() {
            bail!("{} {action} failed ({status})", self.label());
        }
        Ok(())
    }

    /// Reads the identity reported by the provider's credential backend.
    pub(crate) fn status(self, home: &Path) -> Status {
        self.status_with_options(home, &[])
    }

    fn status_with_options(self, home: &Path, options: &[&OsStr]) -> Status {
        let args: &[&str] = match self {
            Self::Codex => &["login", "status"],
            Self::Claude => &["auth", "status", "--json"],
        };
        let Ok(output) = self.command(home).args(options).args(args).output() else {
            return Status::Unknown;
        };
        match self {
            Self::Codex => codex_status(home, &output),
            Self::Claude => claude_status(&output),
        }
    }
}

fn claude_auth_options(args: &[OsString]) -> Option<Vec<&OsStr>> {
    let mut options = Vec::new();
    let mut args = args.iter().map(OsString::as_os_str);
    let mut might_be_value = false;
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        let takes_value = arg == "--settings" || arg == "--setting-sources";
        let switch = matches!(
            arg.to_str(),
            Some("--bare" | "--restricted" | "--safe-mode")
        ) || arg.as_encoded_bytes().starts_with(b"--settings=")
            || arg.as_encoded_bytes().starts_with(b"--setting-sources=");
        if takes_value || switch {
            // A preceding option may consume this token as literal prompt text.
            if might_be_value {
                return None;
            }
            options.push(arg);
            if takes_value {
                options.push(args.next()?);
            }
            might_be_value = false;
        } else {
            let bytes = arg.as_encoded_bytes();
            might_be_value = bytes.starts_with(b"-")
                && !bytes.contains(&b'=')
                && !matches!(
                    arg.to_str(),
                    Some("-p" | "--print" | "-c" | "--continue" | "--verbose")
                );
        }
    }
    Some(options)
}

// A root may not exist yet even though one of its ancestors is a symlink.
fn resolved_root(path: &Path) -> Result<PathBuf> {
    match path.canonicalize() {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = path.parent().context("missing filesystem root")?;
            let name = path.file_name().context("invalid profile root")?;
            Ok(resolved_root(parent)?.join(name))
        }
        Err(error) => Err(error).with_context(|| format!("cannot access {}", path.display())),
    }
}

fn codex_status(home: &Path, output: &Output) -> Status {
    if output.status.success() {
        return Status::SignedIn(email(&home.join("auth.json")));
    }
    // Codex also exits with 1 for configuration and credential-store errors.
    if output.status.code() == Some(1)
        && [&output.stderr, &output.stdout].iter().any(|stream| {
            String::from_utf8_lossy(stream)
                .lines()
                .any(|line| line.trim() == "Not logged in")
        })
    {
        return Status::SignedOut;
    }
    Status::Unknown
}

fn claude_status(output: &Output) -> Status {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
        return Status::Unknown;
    };
    match (output.status.code(), value["loggedIn"].as_bool()) {
        (Some(0), Some(true)) => match value["authMethod"].as_str() {
            Some(method) if method != "claude.ai" && method != "none" => {
                Status::External(format!("external authentication ({method})"))
            }
            _ => Status::SignedIn(value["email"].as_str().map(str::to_owned)),
        },
        (Some(1), Some(false)) => Status::SignedOut,
        _ => Status::Unknown,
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
