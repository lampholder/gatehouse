//! Fixed texts returned to Claude. Wording is set by the handoff spec.

/// Returned by the sidecar for every `tools/call` while the app isn't reachable (spec 3.2).
pub const NOT_RUNNING: &str =
    "Gatehouse isn't running. Ask the user to open Gatehouse and start a session.";

/// Returned by every tool except `gatehouse_status` when no session is active (spec 6.1).
pub const NO_SESSION: &str =
    "[Gatehouse] No active profile. Ask the user to start a session in Gatehouse.";

/// Added to a reply to a tool called by its name from before 0.5.0.
pub const STALE_TOOL_LIST: &str = "[Gatehouse] This client's tool list is out of date: \
Gatehouse's Drive tools are named drive_… now, and it has Jira tools too (jira_…). \
The call below ran under its new name. Tell the user that restarting Claude refreshes the list.";

/// Returned when the Google refresh token has been revoked or expired (spec 4.1 step 7).
pub const NEEDS_SIGN_IN: &str = "Gatehouse needs the user to sign in to Google again.";

/// Returned for every Drive tool while the audit log can't be written (spec 7.2).
pub const AUDIT_UNAVAILABLE: &str = "[Gatehouse] Gatehouse can't write its audit log, so every call \
is refused until it can. Ask the user to check Gatehouse.";

/// Instructions sent in the MCP `initialize` result.
pub const SERVER_INSTRUCTIONS: &str = "Gatehouse gives access to the parts of the user's \
Google Drive that their active Gatehouse profile allows, for a limited time: read-only, or with \
edits if the profile allows them. Anything outside the profile is refused. Call \
gatehouse_status to see what is active.";
