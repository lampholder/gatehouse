//! What Gatehouse posts to Jira for Claude (Jira write handoff 4.1–4.3).
//!
//! Claude only ever supplies plain text. Gatehouse builds the Atlassian
//! Document Format itself, from a short allow-list of nodes and marks, and
//! defangs every web address on the way, so nothing Claude writes becomes
//! a live link, a smart card that Atlassian's servers fetch, or an image a
//! reader's browser fetches. Mentions are real only where the user approved
//! them. After posting, [`check_doc`] reads the stored document back
//! against the same allow-list.
//!
//! The text Claude writes:
//! - a blank line starts a new paragraph; a single line break stays one
//! - lines starting `- ` or `* ` make a bullet list, `1. ` a numbered one
//! - a block between lines of three backticks is a code block
//! - `` `code` `` is inline code and `**bold**` is bold
//! - `{@<account id>}` is a mention, if that account was approved;
//!   otherwise it stays as plain text
//!
//! Nothing else is markup. Wiki markup such as `[~accountid:…]`,
//! `[text|url]` or `!image!` is plain text, because Gatehouse never uses
//! the v2 API that would read it.

use std::collections::HashSet;

use serde_json::{Value, json};

/// Nodes Gatehouse may post, and accept back.
const NODES: &[&str] = &[
    "doc",
    "paragraph",
    "text",
    "hardBreak",
    "bulletList",
    "orderedList",
    "listItem",
    "codeBlock",
    "mention",
];
/// Marks Gatehouse may post, and accept back.
const MARKS: &[&str] = &["strong", "em", "code"];

/// Rewrites anything that looks like a web address, a hostname or an
/// email's domain so no mail client, chat preview or Jira itself turns it
/// into a link: `https` becomes `hxxps`, `http` `hxxp`, `ftp` `fxp`, and
/// every dot in a host becomes `[.]`. Filenames whose extension is a
/// real top-level domain (`README.md`) are caught too; that's accepted.
/// Running it twice changes nothing more.
pub fn defang(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        // A scheme, at the start of a word.
        if (i == 0 || !chars[i - 1].is_ascii_alphanumeric())
            && let Some((len, fanged)) = scheme_at(&chars[i..])
        {
            out.push_str(fanged);
            i += len;
            // The host, up to the path, port, query or fragment.
            while i < chars.len() && !"/:?#".contains(chars[i]) && !chars[i].is_whitespace() {
                if chars[i] == '.' {
                    out.push_str("[.]");
                } else {
                    out.push(chars[i]);
                }
                i += 1;
            }
            continue;
        }
        // A bare host: a run of letters, digits, hyphens and dots.
        if is_host_char(chars[i]) && (i == 0 || !is_host_char(chars[i - 1])) {
            let start = i;
            while i < chars.len() && is_host_char(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if looks_like_host(&word) {
                out.push_str(&word.replace('.', "[.]"));
            } else {
                out.push_str(&word);
            }
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn is_host_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_'
}

/// `(length, replacement)` if a scheme and `://` start here.
fn scheme_at(c: &[char]) -> Option<(usize, &'static str)> {
    let lower: String = c.iter().take(8).collect::<String>().to_ascii_lowercase();
    for (scheme, fanged) in [
        ("https://", "hxxps://"),
        ("http://", "hxxp://"),
        ("ftp://", "fxp://"),
    ] {
        if lower.starts_with(scheme) {
            return Some((scheme.chars().count(), fanged));
        }
    }
    None
}

/// `evil.example`, `logs.element.io`, `README.md`, `10.0.0.1`: two or
/// more labels, ending in letters (a top-level domain) or four numbers
/// (an IPv4 address). Not `1.5`, `e.g.` or `v2.0.1`.
fn looks_like_host(word: &str) -> bool {
    let word = word.trim_matches(|c| c == '.' || c == '-' || c == '_');
    let labels: Vec<&str> = word.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return false;
    }
    let last = labels[labels.len() - 1];
    let tld = last.len() >= 2 && last.chars().all(|c| c.is_ascii_alphabetic());
    let ipv4 = labels.len() == 4
        && labels
            .iter()
            .all(|l| l.len() <= 3 && l.chars().all(|c| c.is_ascii_digit()));
    tld || ipv4
}

/// A mention Gatehouse may post: an approved colleague.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub account_id: String,
    pub name: String,
}

/// Claude's plain text as an ADF document, defanged, with `mentions` the
/// only mentions in it. Returns the document and the account IDs it
/// mentions, in order of first appearance.
pub fn doc(text: &str, mentions: &[Mention]) -> (Value, Vec<String>) {
    let text = text.replace("\r\n", "\n");
    let mut used: Vec<String> = Vec::new();
    let mut blocks: Vec<Value> = Vec::new();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut i = 0;
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, blocks: &mut Vec<Value>, used: &mut Vec<String>| {
        if para.iter().any(|l| !l.trim().is_empty()) {
            let mut content = Vec::new();
            for (n, line) in para.iter().enumerate() {
                if n > 0 {
                    content.push(json!({ "type": "hardBreak" }));
                }
                content.extend(inline(line, mentions, used));
            }
            blocks.push(json!({ "type": "paragraph", "content": content }));
        }
        para.clear();
    };
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            flush(&mut para, &mut blocks, &mut used);
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code.push(lines[i]);
                i += 1;
            }
            i += 1; // the closing fence, if there is one
            let body = defang(&code.join("\n"));
            let mut node = json!({ "type": "codeBlock" });
            if !body.is_empty() {
                node["content"] = json!([{ "type": "text", "text": body }]);
            }
            blocks.push(node);
            continue;
        }
        if let Some(kind) = list_kind(trimmed) {
            flush(&mut para, &mut blocks, &mut used);
            let mut items = Vec::new();
            while i < lines.len() && list_kind(lines[i].trim_start()) == Some(kind) {
                let item = strip_marker(lines[i].trim_start());
                items.push(json!({
                    "type": "listItem",
                    "content": [{ "type": "paragraph", "content": inline(item, mentions, &mut used) }]
                }));
                i += 1;
            }
            blocks.push(json!({ "type": kind, "content": items }));
            continue;
        }
        if line.trim().is_empty() {
            flush(&mut para, &mut blocks, &mut used);
        } else {
            para.push(line);
        }
        i += 1;
    }
    flush(&mut para, &mut blocks, &mut used);
    (
        json!({ "type": "doc", "version": 1, "content": blocks }),
        used,
    )
}

fn list_kind(line: &str) -> Option<&'static str> {
    if line.starts_with("- ") || line.starts_with("* ") {
        return Some("bulletList");
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0 && digits <= 3 && line[digits..].starts_with(". ")).then_some("orderedList")
}

fn strip_marker(line: &str) -> &str {
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        return rest;
    }
    line.split_once(". ").map_or(line, |(_, rest)| rest)
}

/// One line's inline nodes: text with `code` and `strong` marks, and
/// approved mentions. Every text is defanged.
fn inline(line: &str, mentions: &[Mention], used: &mut Vec<String>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut rest = line;
    let mut plain = String::new();
    let push_text = |out: &mut Vec<Value>, t: &str, mark: Option<&str>| {
        if t.is_empty() {
            return;
        }
        let mut node = json!({ "type": "text", "text": defang(t) });
        if let Some(m) = mark {
            node["marks"] = json!([{ "type": m }]);
        }
        out.push(node);
    };
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
            && end > 0
        {
            push_text(&mut out, &std::mem::take(&mut plain), None);
            push_text(&mut out, &after[..end], Some("code"));
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            push_text(&mut out, &std::mem::take(&mut plain), None);
            push_text(&mut out, &after[..end], Some("strong"));
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("{@")
            && let Some(end) = after.find('}')
            && let Some(m) = mentions.iter().find(|m| m.account_id == after[..end])
        {
            push_text(&mut out, &std::mem::take(&mut plain), None);
            out.push(json!({
                "type": "mention",
                "attrs": { "id": m.account_id, "text": format!("@{}", m.name) }
            }));
            if !used.contains(&m.account_id) {
                used.push(m.account_id.clone());
            }
            rest = &after[end + 1..];
            continue;
        }
        let c = rest.chars().next().expect("not empty");
        plain.push(c);
        rest = &rest[c.len_utf8()..];
    }
    push_text(&mut out, &plain, None);
    out
}

/// Account IDs written as `{@…}` in `text`, approved or not.
pub fn mention_ids(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("{@") {
        let after = &rest[at + 2..];
        match after.find('}') {
            Some(end) if end > 0 && end <= 128 => {
                let id = after[..end].to_owned();
                if !out.contains(&id) {
                    out.push(id);
                }
                rest = &after[end + 1..];
            }
            _ => rest = after,
        }
    }
    out
}

/// Checks a document Jira stored against what Gatehouse may post: only
/// allowed nodes and marks, and mentions only of `approved` accounts.
/// Returns what didn't match, in words.
pub fn check_doc(v: &Value, approved: &HashSet<String>) -> Result<(), String> {
    let Some(kind) = v.get("type").and_then(Value::as_str) else {
        return Err("a node without a type".into());
    };
    if !NODES.contains(&kind) {
        return Err(format!("a {kind} node"));
    }
    if kind == "mention" {
        let id = v
            .get("attrs")
            .and_then(|a| a.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !approved.contains(id) {
            return Err("a mention that wasn't approved".into());
        }
    }
    for m in v
        .get("marks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let mark = m.get("type").and_then(Value::as_str).unwrap_or("unknown");
        if !MARKS.contains(&mark) {
            return Err(format!("a {mark} mark"));
        }
    }
    for c in v
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        check_doc(c, approved)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_addresses_and_hosts_are_defanged() {
        for (from, to) in [
            (
                "https://evil.example/x?d=1.2",
                "hxxps://evil[.]example/x?d=1.2",
            ),
            (
                "see HTTP://a.b.example:8080/",
                "see hxxp://a[.]b[.]example:8080/",
            ),
            ("mail ada@corp.example now", "mail ada@corp[.]example now"),
            ("logs.element.io/x", "logs[.]element[.]io/x"),
            ("README.md", "README[.]md"),
            ("host 10.0.0.1", "host 10[.]0[.]0[.]1"),
            ("ftp://files.example", "fxp://files[.]example"),
        ] {
            assert_eq!(defang(from), to, "{from}");
            assert_eq!(defang(to), to, "twice: {from}");
        }
        for same in ["version 1.5 or v2.0.1", "e.g. this", "end. Next", "3.14"] {
            assert_eq!(defang(same), same);
        }
    }

    fn texts(v: &Value, out: &mut Vec<String>) {
        if let Some(t) = v.get("text").and_then(Value::as_str) {
            out.push(t.to_owned());
        }
        for c in v
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            texts(c, out);
        }
    }

    #[test]
    fn links_cards_and_wiki_mentions_never_get_through() {
        // Acceptance test 5.
        let (d, used) = doc(
            "Logs at https://x.example/?q=secret and [~accountid:123] and \
             [click|https://y.example] and !https://z.example/i.png!",
            &[],
        );
        assert!(used.is_empty());
        check_doc(&d, &HashSet::new()).unwrap();
        let s = d.to_string();
        assert!(!s.contains("\"link\""));
        assert!(!s.contains("Card"));
        assert!(!s.contains("media"));
        let mut t = Vec::new();
        texts(&d, &mut t);
        let all = t.join("");
        assert!(all.contains("hxxps://x[.]example/?q=secret"));
        assert!(all.contains("[~accountid:123]"));
        assert!(!all.contains("https://"));
    }

    #[test]
    fn paragraphs_lists_code_and_marks() {
        let (d, _) = doc(
            "Intro line\nsecond line\n\n- one\n- `two`\n\n1. first\n2. **second**\n\n```\nlet x = a.example;\n```",
            &[],
        );
        let kinds: Vec<&str> = d["content"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            ["paragraph", "bulletList", "orderedList", "codeBlock"]
        );
        assert_eq!(d["content"][0]["content"][1]["type"], "hardBreak");
        assert_eq!(
            d["content"][1]["content"][1]["content"][0]["content"][0]["marks"][0]["type"],
            "code"
        );
        assert_eq!(
            d["content"][2]["content"][1]["content"][0]["content"][0]["marks"][0]["type"],
            "strong"
        );
        // Code is still defanged: it's still text in a notification email.
        assert_eq!(
            d["content"][3]["content"][0]["text"],
            "let x = a[.]example;"
        );
        check_doc(&d, &HashSet::new()).unwrap();
    }

    #[test]
    fn only_approved_mentions_become_mentions() {
        let sam = Mention {
            account_id: "acc-sam".into(),
            name: "Sam Patel".into(),
        };
        let (d, used) = doc("Hi {@acc-sam} and {@acc-eve}", &[sam]);
        assert_eq!(used, ["acc-sam"]);
        let p = &d["content"][0]["content"];
        assert_eq!(p[1]["type"], "mention");
        assert_eq!(p[1]["attrs"]["text"], "@Sam Patel");
        assert_eq!(p[2]["text"], " and {@acc-eve}");
        let ok: HashSet<String> = ["acc-sam".to_owned()].into();
        check_doc(&d, &ok).unwrap();
        assert!(check_doc(&d, &HashSet::new()).is_err());
        assert_eq!(mention_ids("{@a} {@b} {@a} {@}"), ["a", "b"]);
    }

    #[test]
    fn the_check_refuses_anything_else() {
        let none = HashSet::new();
        for bad in [
            json!({"type": "doc", "content": [{"type": "inlineCard", "attrs": {"url": "https://x"}}]}),
            json!({"type": "doc", "content": [{"type": "mediaSingle"}]}),
            json!({"type": "doc", "content": [{"type": "paragraph", "content": [
                {"type": "text", "text": "x", "marks": [{"type": "link", "attrs": {"href": "https://x"}}]}
            ]}]}),
            json!({"type": "doc", "content": [{"type": "paragraph", "content": [
                {"type": "mention", "attrs": {"id": "someone"}}
            ]}]}),
        ] {
            assert!(check_doc(&bad, &none).is_err(), "{bad}");
        }
    }
}
