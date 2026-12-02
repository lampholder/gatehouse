//! Definitions shared by the Gatehouse app and the `gatehouse-mcp` sidecar.
//!
//! Anything both processes must agree on lives here, so the sidecar's
//! fallback server can never drift from what the app serves: the socket
//! path, the static tool list and the fixed user-facing messages.

pub mod messages;
pub mod paths;
pub mod tools;

/// Name reported in the MCP `serverInfo`.
pub const SERVER_NAME: &str = "gatehouse";

/// Version reported in the MCP `serverInfo`.
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
