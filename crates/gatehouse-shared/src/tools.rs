//! The static MCP tool list (spec 6.1). Every service's tools are named
//! `<service>_…`; only `gatehouse_status` isn't.
//!
//! The list doesn't depend on the active profile, so switching profiles never
//! needs `tools/list_changed`. Both the app and the sidecar's fallback server
//! serve exactly this list.
//!
//! Never add a tool for sharing, permissions, move, trash, delete or comments
//! (spec section 1 and 11). The edit tools (phase 6) only change content
//! and create files; they work only when the active profile allows edits.

use serde_json::{Value, json};

/// Tool names, so callers can match without string typos.
pub mod names {
    pub const GATEHOUSE_STATUS: &str = "gatehouse_status";
    pub const LIST_ROOTS: &str = "drive_list_roots";
    pub const LIST_FOLDER: &str = "drive_list_folder";
    pub const SEARCH: &str = "drive_search";
    pub const GET_METADATA: &str = "drive_get_metadata";
    pub const READ_FILE: &str = "drive_read_file";
    pub const EDIT_DOC: &str = "drive_edit_doc";
    pub const WRITE_SHEET: &str = "drive_write_sheet";
    pub const REPLACE_TEXT_FILE: &str = "drive_replace_text_file";
    pub const CREATE_FILE: &str = "drive_create_file";

    /// The tools that change Drive.
    pub const EDITS: &[&str] = &[EDIT_DOC, WRITE_SHEET, REPLACE_TEXT_FILE, CREATE_FILE];

    /// Every Drive tool.
    pub const DRIVE: &[&str] = &[
        LIST_ROOTS,
        LIST_FOLDER,
        SEARCH,
        GET_METADATA,
        READ_FILE,
        EDIT_DOC,
        WRITE_SHEET,
        REPLACE_TEXT_FILE,
        CREATE_FILE,
    ];

    /// The service a tool belongs to: the part of its name before the
    /// first `_`. `None` for `gatehouse_status`.
    pub fn service_of(tool: &str) -> Option<&str> {
        if tool == GATEHOUSE_STATUS {
            return None;
        }
        tool.split_once('_').map(|(service, _)| service)
    }
}

/// Limits from spec 6.1 and Q3.
pub mod limits {
    pub const SEARCH_DEFAULT: u32 = 10;
    pub const SEARCH_MAX: u32 = 50;
    pub const READ_DEFAULT_CHARS: u64 = 50_000;
    pub const READ_MAX_CHARS: u64 = 200_000;
    pub const QUERY_MAX_CHARS: u64 = 500;
    /// Text Claude may send in one edit, or as a new file's content.
    pub const EDIT_MAX_CHARS: u64 = 200_000;
    pub const SHEET_MAX_CELLS: u64 = 10_000;
    pub const CELL_MAX_CHARS: u64 = 50_000;
    pub const NAME_MAX_CHARS: u64 = 255;
}

fn read_only() -> Value {
    json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

/// Changes content: not read-only, not idempotent.
fn edits(destructive: bool) -> Value {
    json!({
        "readOnlyHint": false,
        "destructiveHint": destructive,
        "idempotentHint": false,
        "openWorldHint": false
    })
}

const EDIT_NOTE: &str = " Works only when the active profile allows Drive edits, and only on \
    files in it. The user may have to approve the change in Gatehouse first: if the reply says \
    it's waiting, call again with exactly the same arguments.";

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
            "description": "Shows which Gatehouse profile is active, the services it includes and \
                its access in each, when the session ends, and which accounts Gatehouse is \
                signed in with. Works when no session is active.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only()
        }),
        json!({
            "name": names::LIST_ROOTS,
            "title": "List entry points",
            "description": "Lists the drives, folders and files the active profile includes, as \
                starting points for drive_list_folder and drive_read_file.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only()
        }),
        json!({
            "name": names::LIST_FOLDER,
            "title": "List a folder",
            "description": "Lists the children of a folder or shared drive the active profile \
                allows. Items the profile excludes are left out. A folder \
                that's only partly included can't be listed; use drive_list_roots instead. A \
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
            "description": "Searches the places the active profile includes, and nothing else \
                in Drive. Results come from each included drive and folder in turn, so they're \
                not in one relevance order; follow next_page_token for more. notes says if a \
                part of the profile couldn't be searched fully.",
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
        json!({
            "name": names::EDIT_DOC,
            "title": "Edit a Google Doc",
            "description": format!("Changes a Google Doc in place, keeping its formatting and \
                comments. find is an exact passage of the document's plain text (no Markdown \
                marks such as # or **, and link text without the URL) that occurs once; it's \
                replaced with replace. To insert, include the text next to the spot in both. \
                Leave find out to add replace at the end. Fails if the Doc changed since \
                Gatehouse looked, so read it again and retry.{EDIT_NOTE}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_id": id_prop("The Doc's id."),
                    "find": { "type": "string", "minLength": 1, "maxLength": EDIT_MAX_CHARS },
                    "replace": { "type": "string", "maxLength": EDIT_MAX_CHARS, "description": "Plain text. Empty deletes find." }
                },
                "required": ["file_id", "replace"],
                "additionalProperties": false
            },
            "annotations": edits(true)
        }),
        json!({
            "name": names::WRITE_SHEET,
            "title": "Write cells in a Google Sheet",
            "description": format!("Writes values into a range of a Google Sheet, row by row, \
                replacing what's there. Send numbers and true/false as JSON numbers and \
                booleans, not strings, so they're stored as numbers that formulas can use. \
                Strings are stored as text exactly as given: text starting with = is text, \
                not a formula.{EDIT_NOTE}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_id": id_prop("The Sheet's id."),
                    "range": { "type": "string", "minLength": 2, "maxLength": 200, "description": "A1 notation, such as 'Budget'!A2:C10, or A2 for the first tab." },
                    "values": {
                        "type": "array",
                        "items": { "type": "array", "items": {
                            "anyOf": [
                                { "type": "string", "maxLength": CELL_MAX_CHARS },
                                { "type": "number" },
                                { "type": "boolean" }
                            ]
                        } },
                        "minItems": 1
                    }
                },
                "required": ["file_id", "range", "values"],
                "additionalProperties": false
            },
            "annotations": edits(true)
        }),
        json!({
            "name": names::REPLACE_TEXT_FILE,
            "title": "Replace a text file",
            "description": format!("Replaces the whole content of a plain text, Markdown, CSV \
                or JSON file (not a Google Doc or Sheet). Its name, folder and sharing stay \
                the same.{EDIT_NOTE}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_id": id_prop("The file's id."),
                    "content": { "type": "string", "maxLength": EDIT_MAX_CHARS }
                },
                "required": ["file_id", "content"],
                "additionalProperties": false
            },
            "annotations": edits(true)
        }),
        json!({
            "name": names::CREATE_FILE,
            "title": "Create a file",
            "description": format!("Creates a file in a folder the active profile includes: a \
                Google Doc from Markdown, a Google Sheet from CSV (one tab), or a plain text \
                file. Returns its id and link.{EDIT_NOTE}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "folder_id": id_prop("The folder or shared drive to create it in."),
                    "name": { "type": "string", "minLength": 1, "maxLength": NAME_MAX_CHARS },
                    "kind": { "type": "string", "enum": ["doc", "sheet", "text"] },
                    "content": { "type": "string", "maxLength": EDIT_MAX_CHARS }
                },
                "required": ["folder_id", "name", "kind", "content"],
                "additionalProperties": false
            },
            "annotations": edits(false)
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_edit_tools_change_anything() {
        for tool in tool_list() {
            let name = tool["name"].as_str().expect("name");
            assert!(
                !tool["description"].as_str().unwrap_or("").is_empty(),
                "{name}"
            );
            assert_eq!(tool["inputSchema"]["type"], "object", "{name}");
            let edits = names::EDITS.contains(&name);
            assert_eq!(tool["annotations"]["readOnlyHint"], !edits, "{name}");
            if edits {
                assert!(
                    tool["description"]
                        .as_str()
                        .unwrap()
                        .contains("allows Drive edits")
                );
            }
        }
        assert_eq!(names::EDITS.len(), 4);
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
    fn every_tool_but_status_is_named_for_its_service() {
        for tool in tool_list() {
            let name = tool["name"].as_str().unwrap();
            if name == names::GATEHOUSE_STATUS {
                assert_eq!(names::service_of(name), None);
                continue;
            }
            assert_eq!(names::service_of(name), Some("drive"), "{name}");
            assert!(names::DRIVE.contains(&name), "{name}");
        }
        assert_eq!(names::DRIVE.len(), tool_list().len() - 1);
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
