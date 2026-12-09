//! Shipyard's native desktop UI (GPUI) over the in-process `crew` server.
//!
//! Pure logic (theme, routes, state folding, ported helpers) lives in plain modules with unit tests;
//! `app`, `components` and `views` are the GPUI layer.

pub mod api;
pub mod app;
pub mod appearance;
pub mod components;
pub mod diff;
pub mod groups;
pub mod models;
pub mod native;
#[cfg(test)]
mod no_cost;
pub mod route;
pub mod settings_layout;
pub mod state;
pub mod theme;
pub mod types;
pub mod util;
pub mod views;
