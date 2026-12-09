//! Shipyard core: an orchestrator that runs a team of AI agents on any git project.

pub mod api;
pub mod chat;
pub mod checks;
pub mod claude;
pub mod connections;
pub mod engine;
pub mod error;
pub mod export;
pub mod frontmatter;
pub mod generate;
pub mod git;
pub mod lessons;
pub mod library;
pub mod mcp;
pub mod models;
pub mod paths;
pub mod platform;
pub mod projects;
pub mod server;
pub mod settings;
pub mod skill_setup;
pub mod skills;
pub mod store;
pub mod system_agents;
pub mod types;
