//! Gatehouse core. All logic and all secrets live here, in the main app
//! process. The Tauri shell and the web UI only call into this crate.
//!
//! Modules arrive milestone by milestone (see `docs/HANDOFF.md` section 13).
//! M0: app state, the Unix socket server and the MCP server.
//! M1: Google sign-in, the Keychain and a browse-only Drive client.

pub mod auth;
pub mod claude_config;
pub mod drive;
mod fsutil;
pub mod mcp_server;
pub mod secrets;
pub mod socket;
pub mod state;
#[cfg(test)]
mod testutil;

pub use state::{Core, GoogleStatus, Snapshot};
