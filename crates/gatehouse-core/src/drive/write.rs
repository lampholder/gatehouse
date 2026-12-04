//! What edits need from Drive, Docs and Sheets (phase 6): types, and the
//! pure parts (reading a Doc's text with its indexes, building an upload),
//! tested without a network.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One entry of `permissions.list`: who can see an item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Permission {
    /// `user`, `group`, `domain` or `anyone`.
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub role: String,
    pub email_address: Option<String>,
    pub domain: Option<String>,
    #[serde(default)]
    pub deleted: bool,
}

/// A Doc's body text, with the Docs API index of every character, so a
/// passage found in the text can be turned into a range to edit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocText {
    pub revision_id: String,
    pub chars: Vec<char>,
    /// `index[i]` is where `chars[i]` starts, in UTF-16 units.
    pub index: Vec<u32>,
    /// The body's end. The last character (a newline) can't be deleted.
    pub end_index: u32,
}

impl DocText {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// Where character `i` ends.
    pub fn end_of(&self, i: usize) -> u32 {
        self.index[i] + self.chars[i].len_utf16() as u32
    }

    /// Characters `from..to` sit side by side in the document: nothing in
    /// between that isn't text (an image, a table cell's edge).
    pub fn contiguous(&self, from: usize, to: usize) -> bool {
        (from + 1..to).all(|i| self.index[i] == self.end_of(i - 1))
    }
}

/// The text runs of a `documents.get` reply, in order: paragraphs, and
/// paragraphs inside tables and tables of contents. Everything else takes up
/// indexes without text, which [`DocText::contiguous`] notices.
pub fn parse_doc(doc: &Value) -> DocText {
    let mut out = DocText {
        revision_id: doc["revisionId"].as_str().unwrap_or_default().to_owned(),
        ..Default::default()
    };
    let content = doc["body"]["content"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    walk(&content, &mut out);
    out.end_index = content
        .last()
        .and_then(|e| e["endIndex"].as_u64())
        .unwrap_or(1) as u32;
    out
}

fn walk(content: &[Value], out: &mut DocText) {
    for el in content {
        if let Some(elements) = el["paragraph"]["elements"].as_array() {
            for e in elements {
                let (Some(start), Some(text)) =
                    (e["startIndex"].as_u64(), e["textRun"]["content"].as_str())
                else {
                    continue;
                };
                let mut at = start as u32;
                for c in text.chars() {
                    out.chars.push(c);
                    out.index.push(at);
                    at += c.len_utf16() as u32;
                }
            }
        }
        if let Some(rows) = el["table"]["tableRows"].as_array() {
            for row in rows {
                for cell in row["tableCells"].as_array().into_iter().flatten() {
                    walk(cell["content"].as_array().map_or(&[], |v| v), out);
                }
            }
        }
        if let Some(toc) = el["tableOfContents"]["content"].as_array() {
            walk(toc, out);
        }
    }
}

/// One value for a Sheet cell. Text is always stored as text, never parsed
/// (so "=IMPORTXML(…)" can't become a formula); numbers and booleans are
/// stored as numbers and booleans, so formulas that add them up still work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    Bool(bool),
    Number(serde_json::Number),
    Text(String),
}

impl Cell {
    /// How the cell reads in a preview.
    pub fn text(&self) -> String {
        match self {
            Cell::Bool(true) => "TRUE".into(),
            Cell::Bool(false) => "FALSE".into(),
            Cell::Number(n) => n.to_string(),
            Cell::Text(t) => t.clone(),
        }
    }
}

impl From<&str> for Cell {
    fn from(s: &str) -> Self {
        Cell::Text(s.to_owned())
    }
}

/// What a write to a Sheet changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetWrite {
    pub updated_range: String,
    pub updated_cells: u64,
}

/// A file to create.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewFile {
    pub folder_id: String,
    pub name: String,
    /// What it becomes: a Google Doc, a Google Sheet, or `text/plain`.
    pub mime_type: String,
    /// What `content` is: Markdown, CSV or plain text. Drive converts it.
    pub media_type: String,
    pub content: String,
}

/// A `multipart/related` upload body: the metadata, then the content
/// (Drive's multipart upload). Returns the content type and the body.
pub fn multipart(metadata: &Value, media_type: &str, content: &[u8]) -> (String, Vec<u8>) {
    let boundary = loop {
        let mut b = [0u8; 16];
        let _ = getrandom::fill(&mut b);
        let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let boundary = format!("gatehouse_{hex}");
        if !content
            .windows(boundary.len())
            .any(|w| w == boundary.as_bytes())
        {
            break boundary;
        }
    };
    let mut body = Vec::with_capacity(content.len() + 512);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n\
             --{boundary}\r\nContent-Type: {media_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/related; boundary={boundary}"), body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(start: u64, text: &str) -> Value {
        json!({"startIndex": start, "endIndex": start + text.encode_utf16().count() as u64,
               "textRun": {"content": text}})
    }

    #[test]
    fn a_doc_reads_as_text_with_indexes() {
        let doc = json!({
            "revisionId": "rev-1",
            "body": {"content": [
                {"endIndex": 1, "sectionBreak": {}},
                {"startIndex": 1, "endIndex": 9, "paragraph": {"elements": [
                    run(1, "Hi "), run(4, "🦀 ok\n")
                ]}},
                {"startIndex": 9, "endIndex": 20, "table": {"tableRows": [{"tableCells": [
                    {"content": [{"paragraph": {"elements": [run(11, "a\n")]}}]},
                    {"content": [{"paragraph": {"elements": [run(14, "b\n")]}}]}
                ]}]}},
                {"startIndex": 20, "endIndex": 24, "paragraph": {"elements": [
                    {"startIndex": 20, "endIndex": 21, "inlineObjectElement": {}},
                    run(21, "z\n")
                ]}}
            ]}
        });
        let d = parse_doc(&doc);
        assert_eq!(d.revision_id, "rev-1");
        assert_eq!(d.text(), "Hi 🦀 ok\na\nb\nz\n");
        // The crab is two UTF-16 units.
        assert_eq!(&d.index[..8], &[1, 2, 3, 4, 6, 7, 8, 9][..8]);
        assert_eq!(d.end_index, 24);
        assert!(d.contiguous(0, 8));
        // Across a table cell's edge, or an image: not side by side.
        assert!(!d.contiguous(7, 9));
        assert!(!d.contiguous(9, 11));
        assert!(!d.contiguous(11, 13));
    }

    #[test]
    fn multipart_has_both_parts() {
        let (ct, body) = multipart(&json!({"name": "x"}), "text/markdown", b"# Hi");
        let boundary = ct.strip_prefix("multipart/related; boundary=").unwrap();
        let body = String::from_utf8(body).unwrap();
        assert!(body.starts_with(&format!("--{boundary}\r\nContent-Type: application/json")));
        assert!(body.contains("{\"name\":\"x\"}\r\n"));
        assert!(body.contains("Content-Type: text/markdown\r\n\r\n# Hi\r\n"));
        assert!(body.ends_with(&format!("--{boundary}--\r\n")));
    }
}
