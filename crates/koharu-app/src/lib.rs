//! Koharu's Tauri-managed application state, commands, and lifecycle.

mod app;
mod commands;
// Fork: the gallery's switch and its requests to the sites.
mod gallery;

pub use app::run;
pub use commands::bindings;
