//! Gatehouse core. All logic and all secrets live here, in the main app
//! process. The Tauri shell and the web UI only call into this crate.
//!
//! Modules arrive milestone by milestone (see `docs/HANDOFF.md` section 13).
//! M0: app state, the Unix socket server and the MCP server.

pub mod claude_config;
pub mod mcp_server;
pub mod socket;
pub mod state;

pub use state::{Core, Snapshot};
