use crate::ui;
use anyhow::{anyhow, Result};
use console::style;
use dialoguer::{theme::ColorfulTheme, Confirm, Input, Select};

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Stopped.")
    }
}

impl std::error::Error for Cancelled {}

pub fn is_cancel(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Cancelled>().is_some()
}

fn theme() -> ColorfulTheme {
    ColorfulTheme {
        success_prefix: style("✓".to_owned()).green(),
        error_prefix: style("✗".to_owned()).red(),
        ..ColorfulTheme::default()
    }
}

fn ready(instead: &str) -> Result<()> {
    if !ui::interactive() {
        return Err(anyhow!(
            "this asks a question, so run it in a terminal, or {instead}"
        ));
    }
    discard_typed_ahead();
    Ok(())
}

fn discard_typed_ahead() {
    use std::os::fd::AsFd;
    let _ = nix::sys::termios::tcflush(
        std::io::stdin().as_fd(),
        nix::sys::termios::FlushArg::TCIFLUSH,
    );
}

fn failed(error: dialoguer::Error) -> anyhow::Error {
    let _ = console::Term::stderr().show_cursor();
    let dialoguer::Error::IO(error) = error;
    match error.kind() {
        std::io::ErrorKind::Interrupted | std::io::ErrorKind::UnexpectedEof => {
            anyhow::Error::new(Cancelled)
        }
        _ => error.into(),
    }
}

pub fn select(question: &str, items: &[String], instead: &str) -> Result<usize> {
    ready(instead)?;
    Select::with_theme(&theme())
        .with_prompt(question)
        .items(items)
        .default(0)
        .interact_opt()
        .map_err(failed)?
        .ok_or_else(|| anyhow::Error::new(Cancelled))
}

pub fn confirm(question: &str, default: bool, instead: &str) -> Result<bool> {
    ready(instead)?;
    Confirm::with_theme(&theme())
        .with_prompt(question)
        .default(default)
        .interact_opt()
        .map_err(failed)?
        .ok_or_else(|| anyhow::Error::new(Cancelled))
}

pub fn name(question: &str, instead: &str) -> Result<String> {
    ready(instead)?;
    Input::<String>::with_theme(&theme())
        .with_prompt(question)
        .validate_with(|answer: &String| {
            crate::profiles::check_name(answer.trim()).map_err(|error| error.to_string())
        })
        .interact_text()
        .map(|answer| answer.trim().to_owned())
        .map_err(failed)
}
