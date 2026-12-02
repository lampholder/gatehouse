//! The static MCP tool list (spec 6.1).
//!
//! The list doesn't depend on the active profile, so switching profiles never
//! needs `tools/list_changed`. Both the app and the sidecar's fallback server
//! serve exactly this list. Tools are added here milestone by milestone; M0
//! has `gatehouse_status` only.
//!
//! Never add a tool for sharing, permissions, move, trash, delete or comments
//! (spec section 1 and 11).

use serde_json::{Value, json};

/// Tool names, so callers can match without string typos.
pub mod names {
    pub const GATEHOUSE_STATUS: &str = "gatehouse_status";
}

/// Words that must never appear in a tool name. Checked by a unit test.
pub const FORBIDDEN_TOOL_WORDS: &[&str] = &[
    "share",
    "permission",
    "move",
    "trash",
    "delete",
    "remove",
    "comment",
];

/// The tool list as MCP `Tool` objects (`name`, `description`, `inputSchema`, `annotations`).
pub fn tool_list() -> Vec<Value> {
    vec![json!({
        "name": names::GATEHOUSE_STATUS,
        "title": "Gatehouse status",
        "description": "Shows which Gatehouse profile is active, its access level, when the \
    session ends and which Google account is signed in. Works when no session is active.",
        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_read_only_and_well_formed() {
        for tool in tool_list() {
            let name = tool["name"].as_str().expect("name");
            assert!(
                !tool["description"].as_str().unwrap_or("").is_empty(),
                "{name}"
            );
            assert_eq!(tool["inputSchema"]["type"], "object", "{name}");
            assert_eq!(tool["annotations"]["readOnlyHint"], true, "{name}");
        }
    }

    #[test]
    fn no_tool_touches_sharing_permissions_move_trash_delete_or_comments() {
        for tool in tool_list() {
            let name = tool["name"].as_str().unwrap().to_ascii_lowercase();
            for word in FORBIDDEN_TOOL_WORDS {
                assert!(
                    !name.contains(word),
                    "tool {name} contains forbidden word {word}"
                );
            }
        }
    }

    #[test]
    fn names_are_unique() {
        let list = tool_list();
        let mut names: Vec<_> = list.iter().map(|t| t["name"].as_str().unwrap()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), list.len());
    }
}
