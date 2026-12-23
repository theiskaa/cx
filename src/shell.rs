//! Puts the default-account launchers first on the shell's `PATH`.

use crate::provider::Provider;
use crate::{defaults, prompt, ui};
use anyhow::{Context, Result};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::{env, ffi::OsString};

/// Location of the launchers relative to the home directory.
pub(crate) const SHIM_DIR: &str = ".local/share/cx/bin";

struct Startup {
    file: PathBuf,
    line: String,
}

impl Startup {
    fn detect() -> Option<Self> {
        let set = |name| env::var_os(name).filter(|value: &OsString| !value.is_empty());
        let home = PathBuf::from(set("HOME")?);
        let shell = PathBuf::from(set("SHELL")?);
        let export = format!("export PATH=\"$HOME/{SHIM_DIR}:$PATH\"");
        let (file, line) = match shell.file_name()?.to_str()? {
            "zsh" => (
                set("ZDOTDIR").map_or(home, PathBuf::from).join(".zshrc"),
                export,
            ),
            "bash" => (bash_startup(&home), export),
            "fish" => (
                set("XDG_CONFIG_HOME")
                    .map_or_else(|| home.join(".config"), PathBuf::from)
                    .join("fish/config.fish"),
                format!("set -gx PATH \"$HOME/{SHIM_DIR}\" $PATH"),
            ),
            _ => return None,
        };
        Some(Self { file, line })
    }

    fn is_configured(&self) -> Result<bool> {
        match fs::read(&self.file) {
            Ok(text) => Ok(String::from_utf8_lossy(&text).contains(&self.line)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
            Err(error) => {
                Err(error).with_context(|| format!("cannot read {}", self.file.display()))
            }
        }
    }

    fn configure(&self) -> Result<()> {
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.file)
            .and_then(|mut file| {
                file.write_all(
                    format!("\n# cx: open the default account\n{}\n", self.line).as_bytes(),
                )
            })
            .with_context(|| format!("cannot update {}", self.file.display()))
    }
}

// macOS terminals start login shells, which read only the first of these files.
fn bash_startup(home: &Path) -> PathBuf {
    if !cfg!(target_os = "macos") {
        return home.join(".bashrc");
    }
    [".bash_profile", ".bash_login", ".profile"]
        .map(|name| home.join(name))
        .into_iter()
        .find(|file| file.is_file())
        .unwrap_or_else(|| home.join(".bash_profile"))
}

/// Makes a plain `claude` or `codex` go through cx, asking before editing a startup file.
pub(crate) fn connect(provider: Provider) -> Result<()> {
    let is_new = defaults::install_shim(provider)?;
    let command = ui::cmd(provider.id());
    if provider.opens_through_cx() {
        if is_new {
            // Shells cache the path of a command they have already run.
            println!("Open a new terminal or run hash -r for {command} to use it.");
        }
        return Ok(());
    }
    let Some(startup) = Startup::detect() else {
        println!("To make {command} open it, put $HOME/{SHIM_DIR} first on your PATH.");
        return Ok(());
    };
    let file = startup.file.display();
    if startup.is_configured()? {
        println!("Open a new terminal for {command} to use it.");
        println!("If it still does not, move the cx line to the end of {file}.");
        return Ok(());
    }
    let question = format!("Update {file} so {} opens it?", provider.id());
    if ui::interactive() && prompt::confirm(&question, true, "edit the file yourself")? {
        startup.configure()?;
        println!(
            "{} Updated {file}. Open a new terminal to use it.",
            ui::ok()
        );
    } else {
        println!("To make {command} open it, add this to the end of {file}:");
        println!("  {}", startup.line);
    }
    Ok(())
}
