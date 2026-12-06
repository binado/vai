//! A terminal UI for the vai daemon.

mod app;
mod runner;
mod ui;

pub use app::{Action, App};
pub use runner::run;
pub use ui::{render, status_color};
