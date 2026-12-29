//! Chat drivers for Claude Code, Codex, Pi and ACP agents, and the hub that keeps one chat log per session.

pub mod acp;
pub mod claude;
pub mod codex;
pub mod detect;
pub mod driver;
pub mod hub;
pub mod log;
pub mod models;
pub mod pi;
pub mod provider;

pub use driver::{AgentOpts, Driver, DriverHooks, DriverOpts, McpServer, Prompt};
pub use hub::{ChatHub, HubHost, resume_argv};
pub use log::{ChatEvent, ChatLog, ItemBuffer, Items};
