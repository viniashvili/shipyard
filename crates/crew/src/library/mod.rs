//! Agent definitions, resolved in layers: built-in < global < project.

mod agents;
mod catalog;
mod config;
#[cfg(test)]
mod tests;

pub use agents::*;
pub use catalog::*;
pub use config::*;
