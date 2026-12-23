use console::{measure_text_width, style};
use std::fmt::Display;
use std::io::IsTerminal;

pub fn ok() -> String {
    style("✓").green().to_string()
}

pub fn fail() -> String {
    style("✗").red().to_string()
}

pub fn unknown() -> String {
    style("–").dim().to_string()
}

pub fn cmd(text: impl Display) -> String {
    style(text).cyan().to_string()
}

pub fn dim(text: impl Display) -> String {
    style(text).dim().to_string()
}

pub fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Reports whether a full-screen interface can run.
pub fn terminal() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

pub fn columns(rows: &[Vec<String>]) -> Vec<String> {
    let widest = rows
        .iter()
        .map(|row| row.first().map_or(0, |cell| measure_text_width(cell)))
        .max()
        .unwrap_or(0);
    rows.iter()
        .map(|row| {
            let first = row.first().map_or("", String::as_str);
            let pad = widest.saturating_sub(measure_text_width(first));
            let rest = row.get(1..).unwrap_or_default().join("  ");
            format!("{first}{}  {rest}", " ".repeat(pad))
        })
        .collect()
}
