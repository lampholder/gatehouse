//! The edit tools (phase 6): change a Doc, write a Sheet's cells, replace a
//! text file, create a file.
//!
//! Every write goes through the same checks, in this order, and stops at the
//! first that fails:
//! 1. The active profile allows edits.
//! 2. Google granted Gatehouse edit access.
//! 3. The item (or, for a new file, its folder) is in the profile, exactly
//!    as for a read.
//! 4. Nobody outside the user's organisation can see it ([`crate::sharing`]).
//!    If Gatehouse can't tell, that's a no.
//! 5. The change itself makes sense (the passage is there, once).
//! 6. If the profile asks first, the user allows it ([`crate::approvals`]).
//!
//! Nothing here moves, trashes, deletes or shares anything; those calls
//! don't exist.

use gatehouse_shared::tools::{limits, names};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Ctx, DOC_MIME, DOWNLOAD_CAP, Done, DriveService, SHEET_MIME, drive_done, pretty, sheets_text,
};
use crate::approvals::{self, ChangeView, Verdict};
use crate::drive::{Cell, DocText, DriveFile, NewFile, SheetTab};
use crate::policy::AllowedBy;
use crate::sharing;
use crate::state::GoogleStatus;

pub const EDITS_OFF: &str = "[Gatehouse] The active profile is read-only. If the user wants \
Claude to make this change, they can allow edits in the profile, in Gatehouse.";
pub const NO_EDIT_ACCESS: &str = "[Gatehouse] Gatehouse doesn't have edit access to Google \
Drive yet. Ask the user to give it edit access in Gatehouse (in the profile's settings).";
pub const DECLINED: &str = "[Gatehouse] The user declined this change in Gatehouse.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EditDocArgs {
    file_id: String,
    find: Option<String>,
    replace: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WriteSheetArgs {
    file_id: String,
    range: String,
    values: Vec<Vec<Cell>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplaceArgs {
    file_id: String,
    content: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(super) enum Kind {
    Doc,
    Sheet,
    Text,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateArgs {
    folder_id: String,
    name: String,
    kind: Kind,
    content: String,
}

/// A write that passed the checks up to the change itself.
struct Cleared {
    file: DriveFile,
    by: AllowedBy,
}

fn too_long(what: &str, max: u64) -> Done {
    Done::error(
        format!("[Gatehouse] {what} can be at most {max} characters."),
        "error",
        None,
    )
}

fn chars(s: &str) -> u64 {
    s.chars().count() as u64
}

/// Doc text as compared: a non-breaking space is a space, and a soft line
/// break (Docs stores U+000B) is a line break. One for one, so indexes
/// still line up.
fn norm(c: char) -> char {
    match c {
        '\u{a0}' => ' ',
        '\u{b}' => '\n',
        c => c,
    }
}

/// Where `needle` starts in `hay`, every time.
fn find_all(hay: &[char], needle: &[char]) -> Vec<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return Vec::new();
    }
    (0..=hay.len() - needle.len())
        .filter(|&i| {
            hay[i..i + needle.len()]
                .iter()
                .zip(needle)
                .all(|(a, b)| norm(*a) == norm(*b))
        })
        .collect()
}

impl DriveService {
    /// Checks 1 to 4 for an existing item, or for the folder of a new one.
    async fn clear_write(&self, ctx: &Ctx, id: &str) -> Result<Cleared, Done> {
        if !ctx.profile.services.drive.access.edits {
            return Err(Done::error(EDITS_OFF, "deny", Some("edits_off")).with_ids(&[id]));
        }
        let snap = self.core.snapshot();
        if !snap.google_can_edit {
            return Err(
                Done::error(NO_EDIT_ACCESS, "error", Some("needs_edit_access")).with_ids(&[id]),
            );
        }
        let (file, by) = self.check(ctx, id).await?;
        let GoogleStatus::SignedIn { email, .. } = snap.google else {
            return Err(Done::error(
                NO_EDIT_ACCESS,
                "error",
                Some("needs_edit_access"),
            ));
        };
        let perms = match self.resolver.api().permissions(&file.id).await {
            Ok(p) => p,
            Err(crate::drive::DriveError::Auth(a)) => return Err(super::auth_done(a)),
            Err(_) => {
                return Err(Done::error(
                    format!(
                        "[Gatehouse] Gatehouse couldn't check who can see {:?}, so it won't \
                         change it.",
                        file.name
                    ),
                    "deny",
                    Some("sharing_unknown"),
                )
                .with_ids(&[&file.id]));
            }
        };
        if let Some(e) = sharing::exposure(&perms, &email) {
            let mut d = Done::error(
                format!(
                    "[Gatehouse] {:?} isn't changed: {}. Gatehouse only writes where nobody \
                     outside the user's organisation can read it.",
                    file.name,
                    e.words()
                ),
                "deny",
                Some("shared_externally"),
            )
            .with_ids(&[&file.id]);
            d.detail = Some(e.code().to_owned());
            return Err(d);
        }
        Ok(Cleared { file, by })
    }

    /// Check 6: the user's Allow, if the profile asks for it. `Ok(true)` if
    /// they were asked and allowed it.
    async fn approve(
        &self,
        ctx: &Ctx,
        tool: &str,
        args: &Value,
        view: ChangeView,
        ids: &[&str],
    ) -> Result<bool, Done> {
        if !ctx.profile.services.drive.access.ask_before_edits {
            return Ok(false);
        }
        let key = approvals::key(&ctx.profile.id, tool, args);
        match self.approvals.ask(key, view).await {
            Verdict::Allowed => Ok(true),
            Verdict::Denied | Verdict::TimedOut => {
                Err(Done::error(DECLINED, "deny", Some("denied_by_user")).with_ids(ids))
            }
            Verdict::StillWaiting => Err(Done::error(
                format!(
                    "[Gatehouse] This change is waiting for the user to allow it in \
                     Gatehouse. Nothing has changed yet. Tell the user, then call {tool} \
                     again with exactly the same arguments to carry on."
                ),
                "pending",
                Some("awaiting_approval"),
            )
            .with_ids(ids)),
        }
    }

    pub(super) async fn edit_doc(&self, ctx: &Ctx, a: EditDocArgs, raw: &Value) -> Done {
        if a.find
            .as_deref()
            .is_some_and(|f| chars(f) > limits::EDIT_MAX_CHARS)
        {
            return too_long("find", limits::EDIT_MAX_CHARS);
        }
        if chars(&a.replace) > limits::EDIT_MAX_CHARS {
            return too_long("replace", limits::EDIT_MAX_CHARS);
        }
        if a.find.as_deref() == Some("") || (a.find.is_none() && a.replace.is_empty()) {
            return Done::error(
                "[Gatehouse] Give find (a passage to change) or replace (text to add).",
                "error",
                None,
            );
        }
        let Cleared { file, by } = match self.clear_write(ctx, &a.file_id).await {
            Ok(c) => c,
            Err(d) => return d,
        };
        if file.mime_type != DOC_MIME {
            return Done::error(
                "[Gatehouse] edit_doc only changes Google Docs. For a Sheet use write_sheet; \
                 for a text file, replace_text_file.",
                "error",
                None,
            )
            .with_ids(&[&file.id]);
        }
        let doc = match self.resolver.api().doc_text(&file.id).await {
            Ok(d) => d,
            Err(e) => return drive_done(e).with_ids(&[&file.id]),
        };
        let (requests, removed, where_) = match plan_doc_edit(&doc, a.find.as_deref(), &a.replace) {
            Ok(p) => p,
            Err(msg) => {
                return Done::error(format!("[Gatehouse] {msg}"), "error", None)
                    .with_ids(&[&file.id])
                    .named(&file.name);
            }
        };
        let mut view =
            ChangeView::new(&ctx.profile.name, names::EDIT_DOC, "Edit a Doc", &file.name);
        view.link = file.web_view_link.clone();
        view.removed = removed.as_deref().map(approvals::preview);
        view.added = (!a.replace.is_empty()).then(|| approvals::preview(&a.replace));
        view.detail = Some(where_.to_owned());
        let asked = match self
            .approve(ctx, names::EDIT_DOC, raw, view, &[&file.id])
            .await
        {
            Ok(asked) => asked,
            Err(d) => return d.named(&file.name),
        };
        if let Err(e) = self
            .resolver
            .api()
            .doc_update(&file.id, &doc.revision_id, requests)
            .await
        {
            return write_failed(e, &file, true);
        }
        let what = match &removed {
            Some(r) => format!(
                "replaced a passage of {} characters with {} characters",
                chars(r),
                chars(&a.replace)
            ),
            None => format!("added {} characters at the end", chars(&a.replace)),
        };
        done_write(
            format!("[Gatehouse] Changed {:?}: {what}.", file.name),
            &file,
            &by,
            asked,
            format!(
                "{}replace:\n{}",
                a.find
                    .map(|f| format!("find:\n{f}\n\n"))
                    .unwrap_or_default(),
                a.replace
            ),
        )
    }

    pub(super) async fn write_sheet(&self, ctx: &Ctx, a: WriteSheetArgs, raw: &Value) -> Done {
        let cells: u64 = a.values.iter().map(|r| r.len() as u64).sum();
        if a.values.is_empty() || cells == 0 {
            return Done::error("[Gatehouse] values has no cells.", "error", None);
        }
        if cells > limits::SHEET_MAX_CELLS {
            return Done::error(
                format!(
                    "[Gatehouse] At most {} cells at a time.",
                    limits::SHEET_MAX_CELLS
                ),
                "error",
                None,
            );
        }
        if a.values
            .iter()
            .flatten()
            .any(|c| matches!(c, Cell::Text(t) if chars(t) > limits::CELL_MAX_CHARS))
        {
            return too_long("A cell", limits::CELL_MAX_CHARS);
        }
        if a.range.is_empty() || chars(&a.range) > 200 || a.range.chars().any(char::is_control) {
            return Done::error("[Gatehouse] That isn't a range.", "error", None);
        }
        let Cleared { file, by } = match self.clear_write(ctx, &a.file_id).await {
            Ok(c) => c,
            Err(d) => return d,
        };
        if file.mime_type != SHEET_MIME {
            return Done::error(
                "[Gatehouse] write_sheet only changes Google Sheets.",
                "error",
                None,
            )
            .with_ids(&[&file.id]);
        }
        let added = sheets_text(&[SheetTab {
            title: a.range.clone(),
            rows: a
                .values
                .iter()
                .map(|r| r.iter().map(Cell::text).collect())
                .collect(),
        }]);
        let mut view = ChangeView::new(
            &ctx.profile.name,
            names::WRITE_SHEET,
            "Write cells in a Sheet",
            &file.name,
        );
        view.link = file.web_view_link.clone();
        view.added = Some(approvals::preview(&added));
        view.detail = Some(format!(
            "{} · {cells} cell{}",
            a.range,
            if cells == 1 { "" } else { "s" }
        ));
        let asked = match self
            .approve(ctx, names::WRITE_SHEET, raw, view, &[&file.id])
            .await
        {
            Ok(asked) => asked,
            Err(d) => return d.named(&file.name),
        };
        let wrote = match self
            .resolver
            .api()
            .sheet_write(&file.id, &a.range, &a.values)
            .await
        {
            Ok(w) => w,
            Err(e) => return write_failed(e, &file, false),
        };
        done_write(
            format!(
                "[Gatehouse] Wrote {} cells to {} in {:?}.",
                wrote.updated_cells, wrote.updated_range, file.name
            ),
            &file,
            &by,
            asked,
            added,
        )
    }

    pub(super) async fn replace_text_file(&self, ctx: &Ctx, a: ReplaceArgs, raw: &Value) -> Done {
        if chars(&a.content) > limits::EDIT_MAX_CHARS {
            return too_long("content", limits::EDIT_MAX_CHARS);
        }
        let Cleared { file, by } = match self.clear_write(ctx, &a.file_id).await {
            Ok(c) => c,
            Err(d) => return d,
        };
        let mime = file.mime_type.clone();
        if !(mime.starts_with("text/") || mime == "application/json") {
            return Done::error(
                "[Gatehouse] replace_text_file only changes plain text, Markdown, CSV and JSON \
                 files. For a Doc use edit_doc; for a Sheet, write_sheet.",
                "error",
                None,
            )
            .with_ids(&[&file.id]);
        }
        let mut view = ChangeView::new(
            &ctx.profile.name,
            names::REPLACE_TEXT_FILE,
            "Replace a text file",
            &file.name,
        );
        view.link = file.web_view_link.clone();
        view.added = Some(approvals::preview(&a.content));
        if ctx.profile.services.drive.access.ask_before_edits
            && let Ok(old) = self.resolver.api().download(&file.id, DOWNLOAD_CAP).await
        {
            view.removed = Some(approvals::preview(&String::from_utf8_lossy(&old.bytes)));
        }
        view.detail = Some("The whole file".into());
        let asked = match self
            .approve(ctx, names::REPLACE_TEXT_FILE, raw, view, &[&file.id])
            .await
        {
            Ok(asked) => asked,
            Err(d) => return d.named(&file.name),
        };
        if let Err(e) = self
            .resolver
            .api()
            .replace_content(&file.id, &mime, &a.content)
            .await
        {
            return write_failed(e, &file, false);
        }
        done_write(
            format!(
                "[Gatehouse] Replaced the content of {:?} ({} characters).",
                file.name,
                chars(&a.content)
            ),
            &file,
            &by,
            asked,
            a.content,
        )
    }

    pub(super) async fn create_file(&self, ctx: &Ctx, a: CreateArgs, raw: &Value) -> Done {
        let name = a.name.trim().to_owned();
        if name.is_empty()
            || chars(&name) > limits::NAME_MAX_CHARS
            || name.chars().any(char::is_control)
        {
            return Done::error(
                format!(
                    "[Gatehouse] The name must be 1 to {} characters, with no line breaks.",
                    limits::NAME_MAX_CHARS
                ),
                "error",
                None,
            );
        }
        if chars(&a.content) > limits::EDIT_MAX_CHARS {
            return too_long("content", limits::EDIT_MAX_CHARS);
        }
        let Cleared { file: folder, by } = match self.clear_write(ctx, &a.folder_id).await {
            Ok(c) => c,
            Err(d) => return d,
        };
        if !folder.is_folder() {
            return Done::error(
                "[Gatehouse] folder_id isn't a folder or shared drive.",
                "error",
                None,
            )
            .with_ids(&[&folder.id]);
        }
        let (mime, media, what) = match a.kind {
            Kind::Doc => (DOC_MIME, "text/markdown", "Create a Doc"),
            Kind::Sheet => (SHEET_MIME, "text/csv", "Create a Sheet"),
            Kind::Text => ("text/plain", "text/plain", "Create a text file"),
        };
        let mut view = ChangeView::new(
            &ctx.profile.name,
            names::CREATE_FILE,
            what,
            &format!("{name} in {}", folder.name),
        );
        view.link = folder.web_view_link.clone();
        view.added = Some(approvals::preview(&a.content));
        let asked = match self
            .approve(ctx, names::CREATE_FILE, raw, view, &[&folder.id])
            .await
        {
            Ok(asked) => asked,
            Err(d) => return d.named(&folder.name),
        };
        let new = NewFile {
            folder_id: folder.id.clone(),
            name: name.clone(),
            mime_type: mime.to_owned(),
            media_type: media.to_owned(),
            content: a.content.clone(),
        };
        let made = match self.resolver.api().create(&new).await {
            Ok(f) => f,
            Err(e) => return write_failed(e, &folder, false),
        };
        let mut body = json!({
            "id": made.id,
            "name": made.name,
            "mimeType": made.mime_type,
            "folder": { "id": folder.id, "name": folder.name },
        });
        if let Some(l) = &made.web_view_link {
            body["webViewLink"] = json!(l);
        }
        let mut d = done_write(
            format!("[Gatehouse] Created {:?}.\n{}", made.name, pretty(&body)),
            &made,
            &by,
            asked,
            a.content,
        );
        d.file_ids = vec![folder.id.clone(), made.id.clone()];
        d
    }
}

/// A change made: what Claude is told, and the record.
fn done_write(text: String, file: &DriveFile, by: &AllowedBy, asked: bool, sent: String) -> Done {
    let mut text = text;
    if let Some(l) = &file.web_view_link {
        text.push_str(&format!("\n[Gatehouse] Link: {l}"));
    }
    let mut d = Done::ok(text, by, vec![file.id.clone()]).named(&file.name);
    if asked {
        d.reason = Some("approved_by_user");
    }
    d.sent = Some(sent);
    d
}

/// Google refused or failed. A Doc that moved on since Gatehouse read it
/// needs reading again.
fn write_failed(e: crate::drive::DriveError, file: &DriveFile, doc: bool) -> Done {
    use crate::drive::DriveError;
    let d = match e {
        DriveError::Rejected(msg) if doc && msg.to_ascii_lowercase().contains("revision") => {
            Done::error(
                "[Gatehouse] The Doc changed since Gatehouse read it, so nothing was changed. \
                 Read it again and retry.",
                "error",
                Some("write_conflict"),
            )
        }
        DriveError::Rejected(msg) => Done::error(
            format!("[Gatehouse] Google refused the change: {msg}"),
            "error",
            Some("write_refused"),
        ),
        other => {
            let mut d = drive_done(other);
            d.body = "[Gatehouse] Google Drive returned an error, so the change may not have \
                      been made. Check before trying again."
                .into();
            d.reason = Some("write_failed");
            d
        }
    };
    d.with_ids(&[&file.id]).named(&file.name)
}

/// The Docs requests for an edit, the text taken out (if any), and where.
fn plan_doc_edit(
    doc: &DocText,
    find: Option<&str>,
    replace: &str,
) -> Result<(Vec<Value>, Option<String>, &'static str), String> {
    let Some(find) = find else {
        let at = doc.end_index.saturating_sub(1).max(1);
        return Ok((
            vec![json!({"insertText": {"location": {"index": at}, "text": replace}})],
            None,
            "Added at the end",
        ));
    };
    let needle: Vec<char> = find.chars().collect();
    let hits = find_all(&doc.chars, &needle);
    let start = match hits.as_slice() {
        [] => {
            return Err(
                "find isn't in the Doc. Quote its plain text exactly: no Markdown \
                        marks (#, **, list dashes), and a link's text without its URL."
                    .into(),
            );
        }
        [one] => *one,
        many => {
            return Err(format!(
                "find occurs {} times in the Doc. Include more of the text around it so it \
                 occurs once.",
                many.len()
            ));
        }
    };
    let end = start + needle.len();
    if !doc.contiguous(start, end) {
        return Err(
            "find runs across a table cell, an image or another element. Change a \
                    passage within one paragraph or cell."
                .into(),
        );
    }
    let (s, e) = (doc.index[start], doc.end_of(end - 1));
    if e >= doc.end_index {
        return Err("find can't include the Doc's very last line break.".into());
    }
    let mut requests =
        vec![json!({"deleteContentRange": {"range": {"startIndex": s, "endIndex": e}}})];
    if !replace.is_empty() {
        requests.push(json!({"insertText": {"location": {"index": s}, "text": replace}}));
    }
    let removed: String = doc.chars[start..end].iter().collect();
    Ok((requests, Some(removed), "Replaces one passage"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> DocText {
        let mut d = DocText {
            revision_id: "r".into(),
            ..Default::default()
        };
        let mut at = 1;
        for c in text.chars() {
            d.chars.push(c);
            d.index.push(at);
            at += c.len_utf16() as u32;
        }
        d.end_index = at;
        d
    }

    #[test]
    fn a_passage_becomes_a_range() {
        let d = doc("Hello 🦀 world\n");
        let (r, removed, _) = plan_doc_edit(&d, Some("🦀 world"), "there").unwrap();
        assert_eq!(removed.as_deref(), Some("🦀 world"));
        assert_eq!(
            r,
            vec![
                json!({"deleteContentRange": {"range": {"startIndex": 7, "endIndex": 15}}}),
                json!({"insertText": {"location": {"index": 7}, "text": "there"}}),
            ]
        );
        // Deleting only.
        let (r, _, _) = plan_doc_edit(&d, Some("Hello "), "").unwrap();
        assert_eq!(r.len(), 1);
        // Appending goes before the final line break.
        let (r, removed, _) = plan_doc_edit(&d, None, "!").unwrap();
        assert_eq!(removed, None);
        assert_eq!(r[0]["insertText"]["location"]["index"], 15);
    }

    #[test]
    fn bad_passages_are_explained() {
        let d = doc("a b a b\n");
        assert!(
            plan_doc_edit(&d, Some("zzz"), "x")
                .unwrap_err()
                .contains("isn't in")
        );
        assert!(
            plan_doc_edit(&d, Some("a b"), "x")
                .unwrap_err()
                .contains("2 times")
        );
        assert!(
            plan_doc_edit(&d, Some("b\n"), "x")
                .unwrap_err()
                .contains("last line break")
        );
        // A gap in the indexes: something that isn't text sits there.
        let mut gap = doc("ab\n");
        gap.index[1] += 1;
        gap.index[2] += 1;
        gap.end_index += 1;
        assert!(
            plan_doc_edit(&gap, Some("ab"), "x")
                .unwrap_err()
                .contains("across")
        );
    }

    #[test]
    fn spaces_and_soft_breaks_match_loosely() {
        let d = doc("one\u{a0}two\u{b}three\n");
        let (_, removed, _) = plan_doc_edit(&d, Some("one two\nthree"), "x").unwrap();
        assert_eq!(removed.as_deref(), Some("one\u{a0}two\u{b}three"));
    }
}
