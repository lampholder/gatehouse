//! The static MCP tool list (spec 6.1).
//!
//! The list doesn't depend on the active profile, so switching profiles never
//! needs `tools/list_changed`. Both the app and the sidecar's fallback server
//! serve exactly this list.
//!
//! Never add a tool for sharing, permissions, move, trash, delete or comments
//! (spec section 1 and 11).

use serde_json::{Value, json};

/// Tool names, so callers can match without string typos.
pub mod names {
    pub const GATEHOUSE_STATUS: &str = "gatehouse_status";
    pub const LIST_ROOTS: &str = "list_roots";
    pub const LIST_FOLDER: &str = "list_folder";
    pub const SEARCH: &str = "search";
    pub const GET_METADATA: &str = "get_metadata";
    pub const READ_FILE: &str = "read_file";
}

/// Limits from spec 6.1 and Q3.
pub mod limits {
    pub const SEARCH_DEFAULT: u32 = 10;
    pub const SEARCH_MAX: u32 = 50;
    pub const READ_DEFAULT_CHARS: u64 = 50_000;
    pub const READ_MAX_CHARS: u64 = 200_000;
    pub const QUERY_MAX_CHARS: u64 = 500;
}

fn read_only() -> Value {
    json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

fn id_prop(what: &str) -> Value {
    json!({ "type": "string", "description": what, "pattern": "^[A-Za-z0-9_-]{1,256}$" })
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
    use limits::*;
    vec![
        json!({
            "name": names::GATEHOUSE_STATUS,
            "title": "Gatehouse status",
            "description": "Shows which Gatehouse profile is active, its access level, when the \
                session ends and which Google account is signed in. Works when no session is active.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only()
        }),
        json!({
            "name": names::LIST_ROOTS,
            "title": "List entry points",
            "description": "Lists the drives, folders and files the active profile includes, as \
                starting points for list_folder and read_file.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only()
        }),
        json!({
            "name": names::LIST_FOLDER,
            "title": "List a folder",
            "description": "Lists the children of a folder or shared drive the active profile \
                allows. Items the profile excludes are left out and counted as hidden. A folder \
                that's only partly included can't be listed; use list_roots instead. A \
                shortcut whose target is outside the profile is marked resolvable: false. Each \
                item has Drive's webViewLink, to give the user.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "folder_id": id_prop("The folder's or shared drive's id."),
                    "page_token": { "type": "string", "description": "From a previous call, for the next page." }
                },
                "required": ["folder_id"],
                "additionalProperties": false
            },
            "annotations": read_only()
        }),
        json!({
            "name": names::SEARCH,
            "title": "Search Drive",
            "description": "Searches Drive and returns only results the active profile allows, \
                with counts of how many were examined and returned.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "minLength": 1, "maxLength": QUERY_MAX_CHARS },
                    "mode": {
                        "type": "string",
                        "enum": ["fulltext", "name"],
                        "default": "fulltext",
                        "description": "fulltext searches names and content; name searches names only."
                    },
                    "max_results": { "type": "integer", "minimum": 1, "maximum": SEARCH_MAX, "default": SEARCH_DEFAULT },
                    "page_token": { "type": "string", "description": "From a previous call, for more results." }
                },
                "required": ["query"],
                "additionalProperties": false
            },
            "annotations": read_only()
        }),
        json!({
            "name": names::GET_METADATA,
            "title": "Get file details",
            "description": "Returns a file's or folder's details (name, type, parents, size, last \
                modified) if the active profile allows it.",
            "inputSchema": {
                "type": "object",
                "properties": { "file_id": id_prop("The file's or folder's id.") },
                "required": ["file_id"],
                "additionalProperties": false
            },
            "annotations": read_only()
        }),
        json!({
            "name": names::READ_FILE,
            "title": "Read a file",
            "description": "Returns a file's text if the active profile allows it: Docs as \
                Markdown, every tab of a Sheet as CSV (or one tab, with tab), Slides as text, and \
                plain text files. Long files come back in chunks that end at a line or row break; \
                the reply says which offset to ask for next.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_id": id_prop("The file's id."),
                    "offset": { "type": "integer", "minimum": 0, "default": 0, "description": "Character to start from." },
                    "max_chars": { "type": "integer", "minimum": 1, "maximum": READ_MAX_CHARS, "default": READ_DEFAULT_CHARS },
                    "tab": { "type": "string", "minLength": 1, "description": "For a Google Sheet: read only the tab with this name." }
                },
                "required": ["file_id"],
                "additionalProperties": false
            },
            "annotations": read_only()
        }),
    ]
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
