//! Claude Desktop configuration (spec section 8).
//!
//! M0: the snippet only, for "Copy config". Reading, diffing, backing up and
//! writing the config file arrive in M5.

use std::path::Path;

use serde_json::{Value, json};

/// Key under `mcpServers`.
pub const SERVER_KEY: &str = "gatehouse";

/// The `mcpServers.gatehouse` entry.
pub fn server_entry(sidecar: &Path) -> Value {
    json!({ "command": sidecar.to_string_lossy(), "args": ["--stdio"] })
}

/// The JSON snippet the user can paste into `claude_desktop_config.json`.
pub fn snippet(sidecar: &Path) -> String {
    let v = json!({ "mcpServers": { SERVER_KEY: server_entry(sidecar) } });
    serde_json::to_string_pretty(&v).expect("a JSON value always serialises")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippet_points_at_the_sidecar_in_stdio_mode() {
        let p = Path::new("/Applications/Gatehouse.app/Contents/MacOS/gatehouse-mcp");
        let v: Value = serde_json::from_str(&snippet(p)).unwrap();
        assert_eq!(v["mcpServers"]["gatehouse"]["command"], p.to_str().unwrap());
        assert_eq!(v["mcpServers"]["gatehouse"]["args"], json!(["--stdio"]));
    }
}
