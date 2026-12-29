pub mod cli;
pub mod client;
mod desktop;
pub mod mcp;
mod packages;
mod usage;
mod workflows;

#[cfg(test)]
use saturn_client::testing as fake;
