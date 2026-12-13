//! Atlassian Document Format to plain, Markdown-ish text (Jira handoff 4.3).
//!
//! Descriptions, comments and rich-text custom fields come back as ADF, a
//! JSON tree. Claude gets the text, with headings, lists, quotes, code and
//! tables kept readable. Mentions keep their display text; links keep
//! their URL. Anything unknown contributes its text children, so nothing
//! written is silently lost.

use serde_json::Value;

/// The text of an ADF document (or any node). Not ADF? Then a string as it
/// is, and anything else as compact JSON.
pub fn to_text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.to_owned();
    }
    if v.get("type").and_then(Value::as_str).is_none() {
        return v.to_string();
    }
    let mut out = String::new();
    block(v, &mut out, "");
    tidy(&out)
}

/// Plain text as an ADF document, for a comment: a paragraph per blank-line
/// break, with hard breaks inside. Nothing is read as markup, so what Claude
/// writes appears as written.
pub fn from_text(text: &str) -> Value {
    let paragraphs: Vec<Value> = text
        .replace("\r\n", "\n")
        .split("\n\n")
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let mut content = Vec::new();
            for (i, line) in p.split('\n').enumerate() {
                if i > 0 {
                    content.push(serde_json::json!({ "type": "hardBreak" }));
                }
                if !line.is_empty() {
                    content.push(serde_json::json!({ "type": "text", "text": line }));
                }
            }
            serde_json::json!({ "type": "paragraph", "content": content })
        })
        .collect();
    serde_json::json!({ "type": "doc", "version": 1, "content": paragraphs })
}

/// Whether `v` looks like an ADF document.
pub fn is_doc(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("doc") && v.get("content").is_some()
}

fn children(v: &Value) -> &[Value] {
    v.get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn attr<'a>(v: &'a Value, name: &str) -> Option<&'a str> {
    v.get("attrs")?.get(name)?.as_str()
}

/// A block node, each line prefixed with `indent` (for lists and quotes).
fn block(v: &Value, out: &mut String, indent: &str) {
    let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "doc" => {
            for c in children(v) {
                block(c, out, indent);
            }
        }
        "paragraph" => {
            let t = inline_all(children(v));
            line(out, indent, &t);
            out.push('\n');
        }
        "heading" => {
            let level = v
                .get("attrs")
                .and_then(|a| a.get("level"))
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 6) as usize;
            let t = inline_all(children(v));
            line(out, indent, &format!("{} {t}", "#".repeat(level)));
            out.push('\n');
        }
        "bulletList" | "orderedList" => {
            let ordered = kind == "orderedList";
            let start = v
                .get("attrs")
                .and_then(|a| a.get("order"))
                .and_then(Value::as_u64)
                .unwrap_or(1);
            for (n, item) in children(v).iter().enumerate() {
                let marker = if ordered {
                    format!("{}. ", start + n as u64)
                } else {
                    "- ".to_owned()
                };
                list_item(item, out, indent, &marker);
            }
            out.push('\n');
        }
        "taskList" => {
            for item in children(v) {
                let done = attr(item, "state") == Some("DONE");
                let marker = if done { "- [x] " } else { "- [ ] " };
                list_item(item, out, indent, marker);
            }
            out.push('\n');
        }
        "blockquote" => {
            let inner = format!("{indent}> ");
            for c in children(v) {
                block(c, out, &inner);
            }
        }
        "codeBlock" => {
            let lang = attr(v, "language").unwrap_or("");
            line(out, indent, &format!("```{lang}"));
            let code: String = children(v).iter().map(inline).collect();
            for l in code.lines() {
                line(out, indent, l);
            }
            line(out, indent, "```");
            out.push('\n');
        }
        "rule" => {
            line(out, indent, "---");
            out.push('\n');
        }
        "panel" | "expand" | "nestedExpand" | "layoutSection" | "layoutColumn"
        | "bodiedExtension" => {
            if let Some(title) = attr(v, "title").filter(|t| !t.is_empty()) {
                line(out, indent, &format!("**{title}**"));
            }
            for c in children(v) {
                block(c, out, indent);
            }
        }
        "table" => {
            for row in children(v) {
                let cells: Vec<String> = children(row)
                    .iter()
                    .map(|cell| {
                        let mut s = String::new();
                        for c in children(cell) {
                            block(c, &mut s, "");
                        }
                        tidy(&s).replace('\n', " ").replace('|', "\\|")
                    })
                    .collect();
                line(out, indent, &format!("| {} |", cells.join(" | ")));
            }
            out.push('\n');
        }
        "mediaSingle" | "mediaGroup" => {
            for c in children(v) {
                let name = attr(c, "alt").or_else(|| attr(c, "id")).unwrap_or("");
                line(
                    out,
                    indent,
                    &format!("[attachment {name}]").replace(" ]", "]"),
                );
            }
            out.push('\n');
        }
        "blockCard" | "embedCard" => {
            if let Some(url) = attr(v, "url") {
                line(out, indent, url);
                out.push('\n');
            }
        }
        // Inline content where a block was expected, or a node this doesn't
        // know: keep its text.
        _ => {
            let t = inline(v);
            if !t.trim().is_empty() {
                line(out, indent, &t);
                out.push('\n');
            }
        }
    }
}

fn list_item(item: &Value, out: &mut String, indent: &str, marker: &str) {
    let mut inner = String::new();
    let pad = " ".repeat(marker.chars().count());
    for c in children(item) {
        // A task item holds inline content directly.
        if c.get("type").and_then(Value::as_str) == Some("text") {
            inner.push_str(&inline(c));
        } else {
            block(c, &mut inner, "");
        }
    }
    let inner = tidy(&inner);
    // Inside a list item, blank lines only spread it out.
    for (n, l) in inner.lines().filter(|l| !l.trim().is_empty()).enumerate() {
        if n == 0 {
            line(out, indent, &format!("{marker}{l}"));
        } else {
            line(out, indent, &format!("{pad}{l}"));
        }
    }
}

fn line(out: &mut String, indent: &str, text: &str) {
    out.push_str(indent);
    out.push_str(text);
    out.push('\n');
}

fn inline_all(nodes: &[Value]) -> String {
    nodes.iter().map(inline).collect()
}

fn inline(v: &Value) -> String {
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "text" => {
            let text = v.get("text").and_then(Value::as_str).unwrap_or("");
            let link = v.get("marks").and_then(Value::as_array).and_then(|marks| {
                marks.iter().find_map(|m| {
                    (m.get("type").and_then(Value::as_str) == Some("link"))
                        .then(|| attr(m, "href"))
                        .flatten()
                })
            });
            match link {
                Some(href) if href != text => format!("[{text}]({href})"),
                _ => text.to_owned(),
            }
        }
        "hardBreak" => "\n".to_owned(),
        "mention" => attr(v, "text")
            .map(str::to_owned)
            .unwrap_or_else(|| "@someone".to_owned()),
        "emoji" => attr(v, "text")
            .or_else(|| attr(v, "shortName"))
            .unwrap_or("")
            .to_owned(),
        "inlineCard" => attr(v, "url").unwrap_or("").to_owned(),
        "date" => v
            .get("attrs")
            .and_then(|a| a.get("timestamp"))
            .and_then(|t| {
                t.as_str()
                    .and_then(|s| s.parse::<i64>().ok())
                    .or(t.as_i64())
            })
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_default(),
        "status" => attr(v, "text")
            .map(|t| format!("[{t}]"))
            .unwrap_or_default(),
        "placeholder" => String::new(),
        _ => inline_all(children(v)),
    }
}

/// At most one blank line in a row, and no blank lines at either end.
fn tidy(s: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for l in s.lines() {
        let l = l.trim_end();
        if l.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() && blank > 0 {
            out.push('\n');
        }
        blank = 0;
        out.push_str(l);
        out.push('\n');
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {

    #[test]
    fn text_becomes_paragraphs_and_comes_back_the_same() {
        let doc = from_text("First line\nsecond line\n\nNew paragraph with *no* markup");
        assert!(is_doc(&doc));
        assert_eq!(doc["content"].as_array().unwrap().len(), 2);
        assert_eq!(
            to_text(&doc),
            "First line\nsecond line\n\nNew paragraph with *no* markup"
        );
    }

    use super::*;
    use serde_json::json;

    fn p(content: Value) -> Value {
        json!({"type": "paragraph", "content": content})
    }

    fn t(s: &str) -> Value {
        json!({"type": "text", "text": s})
    }

    #[test]
    fn paragraphs_headings_and_marks() {
        let doc = json!({"type": "doc", "version": 1, "content": [
            {"type": "heading", "attrs": {"level": 2}, "content": [t("Plan")]},
            p(json!([t("Hello "), {"type": "text", "text": "world", "marks": [{"type": "strong"}]}])),
            p(json!([{"type": "text", "text": "the spec", "marks": [{"type": "link", "attrs": {"href": "https://example.com/s"}}]}])),
        ]});
        assert_eq!(
            to_text(&doc),
            "## Plan\n\nHello world\n\n[the spec](https://example.com/s)"
        );
    }

    #[test]
    fn lists_nest() {
        let doc = json!({"type": "doc", "content": [
            {"type": "bulletList", "content": [
                {"type": "listItem", "content": [p(json!([t("one")]))]},
                {"type": "listItem", "content": [
                    p(json!([t("two")])),
                    {"type": "orderedList", "content": [
                        {"type": "listItem", "content": [p(json!([t("a")]))]},
                        {"type": "listItem", "content": [p(json!([t("b")]))]}
                    ]}
                ]}
            ]}
        ]});
        assert_eq!(to_text(&doc), "- one\n- two\n  1. a\n  2. b");
    }

    #[test]
    fn mentions_code_quotes_and_tables() {
        let doc = json!({"type": "doc", "content": [
            p(json!([{"type": "mention", "attrs": {"id": "x", "text": "@Ada"}}, t(" please look")])),
            {"type": "codeBlock", "attrs": {"language": "rust"}, "content": [t("fn a() {}\nfn b() {}")]},
            {"type": "blockquote", "content": [p(json!([t("quoted")]))]},
            {"type": "table", "content": [
                {"type": "tableRow", "content": [
                    {"type": "tableHeader", "content": [p(json!([t("Name")]))]},
                    {"type": "tableHeader", "content": [p(json!([t("A|B")]))]}
                ]}
            ]}
        ]});
        assert_eq!(
            to_text(&doc),
            "@Ada please look\n\n```rust\nfn a() {}\nfn b() {}\n```\n\n> quoted\n\n| Name | A\\|B |"
        );
    }

    #[test]
    fn unknown_nodes_keep_their_text_and_non_adf_passes_through() {
        let doc = json!({"type": "doc", "content": [
            {"type": "somethingNew", "content": [t("kept")]}
        ]});
        assert_eq!(to_text(&doc), "kept");
        assert_eq!(to_text(&json!("plain")), "plain");
        assert_eq!(to_text(&json!({"a": 1})), "{\"a\":1}");
        assert!(is_doc(&json!({"type": "doc", "content": []})));
        assert!(!is_doc(&json!({"type": "paragraph"})));
    }
}
