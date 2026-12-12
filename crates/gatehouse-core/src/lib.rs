//! Gatehouse core. All logic and all secrets live here, in the main app
//! process. The Tauri shell and the web UI only call into this crate.
//!
//! Modules arrive milestone by milestone (see `docs/HANDOFF.md` section 13).
//! M0: app state, the Unix socket server and the MCP server.
//! M1: Google sign-in, the Keychain and a browse-only Drive client.
//! M2: the policy engine and profiles.
//! M3: resolving items, sessions and the read-only MCP tools.
//! M4: the audit log.
//! Phase 6: edits, the approvals they wait on and the sharing check.

pub mod approvals;
pub mod audit;
pub mod auth;
pub mod claude_config;
pub mod drive;
mod fsutil;
pub mod gate;
pub mod jira;
pub mod mcp_server;
pub mod policy;
pub mod profiles;
pub mod resolve;
pub mod risk;
pub mod secrets;
pub mod services;
pub mod session;
pub mod settings;
pub mod sharing;
pub mod socket;
pub mod state;
#[cfg(test)]
mod testutil;

pub use state::{Core, GoogleStatus, Snapshot, Traffic};
