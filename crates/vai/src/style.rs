//! Colors for the messages vai writes to standard error.
//!
//! Every style is built with `for_stderr`, so `console` drops the escape codes
//! when stderr is not a terminal, when `NO_COLOR` is set, or when `CLICOLOR=0`.

use clap::builder::styling::{AnsiColor, Effects, Styles};
use console::Style;

/// Prints `error: <message>`, with a red label.
pub fn error(message: impl std::fmt::Display) {
    labelled(Style::new().red().bold(), "error", message);
}

/// Prints `warning: <message>`, with a yellow label.
pub fn warning(message: impl std::fmt::Display) {
    labelled(Style::new().yellow().bold(), "warning", message);
}

/// Prints `<message>` dimmed, for a hint that follows a failure.
pub fn hint(message: impl std::fmt::Display) {
    eprintln!("{}", dim().apply_to(message));
}

/// The style of a failure mark and of the text beside it.
pub fn failure() -> Style {
    Style::new().red().for_stderr()
}

/// The style of secondary text.
pub fn dim() -> Style {
    Style::new().dim().for_stderr()
}

/// The colors of `--help` and of usage errors. clap applies its own color
/// choice, which also honors `NO_COLOR`.
pub fn help() -> Styles {
    Styles::styled()
        .header(AnsiColor::Yellow.on_default() | Effects::BOLD)
        .usage(AnsiColor::Yellow.on_default() | Effects::BOLD)
        .literal(AnsiColor::Green.on_default() | Effects::BOLD)
        .placeholder(AnsiColor::Cyan.on_default())
        .error(AnsiColor::Red.on_default() | Effects::BOLD)
        .valid(AnsiColor::Green.on_default())
        .invalid(AnsiColor::Yellow.on_default())
}

fn labelled(style: Style, label: &str, message: impl std::fmt::Display) {
    eprintln!("{}: {message}", style.for_stderr().apply_to(label));
}
