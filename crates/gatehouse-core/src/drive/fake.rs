//! An in-memory Drive for tests (spec 12): shared drives, My Drive,
//! shortcuts, multiple parents, trashed items and orphans. Counts
//! `get_file` calls per id so tests can check what was fetched fresh.

use std::collections::HashMap;
use std::sync::Mutex;

use super::api::{
    Capped, DriveApi, DriveFuture, FilePage, SearchMode, SearchQuery, SearchScope, SheetTab,
};
use super::write::{Cell, DocText, NewFile, Permission, SheetWrite};
use super::{
    DriveError, DriveFile, FOLDER_MIME, SHORTCUT_MIME, SharedDrive, ShortcutDetails, valid_id,
};

pub const ROOT: &str = "my-root";
pub const DOC: &str = "application/vnd.google-apps.document";
pub const SHEET: &str = "application/vnd.google-apps.spreadsheet";
pub const SLIDES: &str = "application/vnd.google-apps.presentation";

#[derive(Default)]
pub struct FakeDrive {
    files: Mutex<HashMap<String, DriveFile>>,
    drives: Vec<SharedDrive>,
    /// Text content by id: what export or download returns.
    content: Mutex<HashMap<String, String>>,
    sheets: Mutex<HashMap<String, Vec<SheetTab>>>,
    /// Who can see what, by id. An id with no entry is private.
    permissions: Mutex<HashMap<String, Vec<Permission>>>,
    /// Ids whose permissions can't be read (a 403).
    pub permissions_fail: Mutex<Vec<String>>,
    /// Each Doc's revision; every update bumps it.
    revisions: Mutex<HashMap<String, u32>>,
    /// Every write, in order: "doc_update x-q1", "create Notes", and so on.
    pub writes: Mutex<Vec<String>>,
    next_id: Mutex<u32>,
    /// Ids whose `get_file` fails with a server error.
    pub failing: Mutex<Vec<String>>,
    /// Ids that exist but the user can't see (404), as a parent might be.
    pub hidden: Vec<String>,
    gets: Mutex<HashMap<String, usize>>,
    /// Every search query text, to check what was sent.
    pub searches: Mutex<Vec<SearchQuery>>,
    /// Every subfolder listing's parents.
    pub walks: Mutex<Vec<Vec<String>>>,
}

impl FakeDrive {
    pub fn new() -> Self {
        let mut d = Self::default();
        d.add(DriveFile {
            id: ROOT.into(),
            name: "My Drive".into(),
            mime_type: FOLDER_MIME.into(),
            ..Default::default()
        });
        d
    }

    fn add(&mut self, f: DriveFile) {
        self.files.get_mut().unwrap().insert(f.id.clone(), f);
    }

    /// A shared drive and its root folder.
    pub fn drive(mut self, id: &str, name: &str) -> Self {
        self.drives.push(SharedDrive {
            id: id.into(),
            name: name.into(),
        });
        self.add(DriveFile {
            id: id.into(),
            name: name.into(),
            mime_type: FOLDER_MIME.into(),
            drive_id: Some(id.into()),
            ..Default::default()
        });
        self
    }

    fn item(mut self, id: &str, name: &str, mime: &str, parents: &[&str]) -> Self {
        let drive_id = parents.first().and_then(|p| {
            self.files
                .get_mut()
                .unwrap()
                .get(*p)
                .and_then(|f| f.drive_id.clone())
        });
        self.add(DriveFile {
            id: id.into(),
            name: name.into(),
            mime_type: mime.into(),
            parents: parents.iter().map(|s| s.to_string()).collect(),
            drive_id,
            modified_time: Some("2026-12-01T10:00:00Z".into()),
            web_view_link: Some(format!("https://drive.example/{id}")),
            ..Default::default()
        });
        self
    }

    pub fn folder(self, id: &str, name: &str, parent: &str) -> Self {
        self.item(id, name, FOLDER_MIME, &[parent])
    }

    /// A Google Doc with `text` as its content.
    pub fn doc(self, id: &str, name: &str, parent: &str, text: &str) -> Self {
        let mut d = self.item(id, name, DOC, &[parent]);
        d.content.get_mut().unwrap().insert(id.into(), text.into());
        d
    }

    /// A file of any type with optional text content.
    pub fn file(
        self,
        id: &str,
        name: &str,
        mime: &str,
        parents: &[&str],
        text: Option<&str>,
    ) -> Self {
        let mut d = self.item(id, name, mime, parents);
        if let Some(t) = text {
            d.content.get_mut().unwrap().insert(id.into(), t.into());
        }
        d
    }

    pub fn sheet(self, id: &str, name: &str, parent: &str, tabs: Vec<SheetTab>) -> Self {
        let mut d = self.item(id, name, SHEET, &[parent]);
        d.sheets.get_mut().unwrap().insert(id.into(), tabs);
        d
    }

    pub fn shortcut(
        self,
        id: &str,
        name: &str,
        parent: &str,
        target: &str,
        target_mime: &str,
    ) -> Self {
        let mut d = self.item(id, name, SHORTCUT_MIME, &[parent]);
        d.files
            .get_mut()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .shortcut_details = Some(ShortcutDetails {
            target_id: Some(target.into()),
            target_mime_type: Some(target_mime.into()),
        });
        d
    }

    /// `id` is owned by `email`.
    pub fn owned_by(mut self, id: &str, email: &str) -> Self {
        self.files.get_mut().unwrap().get_mut(id).unwrap().owners = vec![crate::drive::Owner {
            email_address: Some(email.into()),
        }];
        self
    }

    pub fn trash(mut self, id: &str) -> Self {
        self.files.get_mut().unwrap().get_mut(id).unwrap().trashed = true;
        self
    }

    pub fn hide(mut self, id: &str) -> Self {
        self.hidden.push(id.into());
        self
    }

    /// Moves an item, as someone might between two calls.
    pub fn move_to(&self, id: &str, parent: &str) {
        let mut files = self.files.lock().unwrap();
        let drive_id = files.get(parent).and_then(|p| p.drive_id.clone());
        let f = files.get_mut(id).unwrap();
        f.parents = vec![parent.into()];
        f.drive_id = drive_id;
    }

    pub fn rename(&self, id: &str, name: &str) {
        self.files.lock().unwrap().get_mut(id).unwrap().name = name.into();
    }

    /// `id` is shared with `who`: an email, `anyone`, or `domain:<name>`.
    pub fn share(self, id: &str, who: &str) -> Self {
        let p = if who == "anyone" {
            Permission {
                kind: "anyone".into(),
                role: "reader".into(),
                ..Default::default()
            }
        } else if let Some(d) = who.strip_prefix("domain:") {
            Permission {
                kind: "domain".into(),
                role: "reader".into(),
                domain: Some(d.into()),
                ..Default::default()
            }
        } else {
            Permission {
                kind: "user".into(),
                role: "writer".into(),
                email_address: Some(who.into()),
                ..Default::default()
            }
        };
        self.permissions
            .lock()
            .unwrap()
            .entry(id.into())
            .or_default()
            .push(p);
        self
    }

    /// The current text of a Doc or text file.
    pub fn text_of(&self, id: &str) -> Option<String> {
        self.content.lock().unwrap().get(id).cloned()
    }

    pub fn sheet_of(&self, id: &str) -> Option<Vec<SheetTab>> {
        self.sheets.lock().unwrap().get(id).cloned()
    }

    pub fn file_of(&self, id: &str) -> Option<DriveFile> {
        self.files.lock().unwrap().get(id).cloned()
    }

    /// Someone else edits a Doc, so its revision moves on.
    pub fn bump_revision(&self, id: &str) {
        *self.revisions.lock().unwrap().entry(id.into()).or_default() += 1;
    }

    fn revision(&self, id: &str) -> String {
        format!(
            "rev-{}",
            self.revisions.lock().unwrap().get(id).copied().unwrap_or(0)
        )
    }

    pub fn writes(&self) -> Vec<String> {
        self.writes.lock().unwrap().clone()
    }

    pub fn gets(&self, id: &str) -> usize {
        self.gets.lock().unwrap().get(id).copied().unwrap_or(0)
    }

    fn lookup(&self, id: &str) -> Result<DriveFile, DriveError> {
        if !valid_id(id) {
            return Err(DriveError::BadId);
        }
        *self.gets.lock().unwrap().entry(id.into()).or_default() += 1;
        if self.failing.lock().unwrap().iter().any(|f| f == id) {
            return Err(DriveError::Http(500));
        }
        if self.hidden.iter().any(|h| h == id) {
            return Err(DriveError::NotFound);
        }
        self.files
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or(DriveError::NotFound)
    }

    fn content(&self, id: &str, cap: usize) -> Result<Capped, DriveError> {
        let text = self
            .content
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or(DriveError::Http(403))?;
        let bytes = text.into_bytes();
        Ok(Capped {
            truncated: bytes.len() > cap,
            bytes: bytes.into_iter().take(cap).collect(),
        })
    }
}

/// Pages of `size`, with the offset as the page token.
fn paged(mut files: Vec<DriveFile>, size: usize, token: Option<&str>) -> FilePage {
    files.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    let start: usize = token.and_then(|t| t.parse().ok()).unwrap_or(0);
    let end = (start + size).min(files.len());
    FilePage {
        files: files.get(start..end).unwrap_or_default().to_vec(),
        next_page_token: (end < files.len()).then(|| end.to_string()),
    }
}

impl DriveApi for FakeDrive {
    fn get_file<'a>(&'a self, id: &'a str) -> DriveFuture<'a, DriveFile> {
        Box::pin(async move { self.lookup(id) })
    }

    fn root_id(&self) -> DriveFuture<'_, String> {
        Box::pin(async { Ok(ROOT.to_owned()) })
    }

    fn list_children<'a>(
        &'a self,
        folder_id: &'a str,
        _drive_id: Option<&'a str>,
        page_token: Option<&'a str>,
    ) -> DriveFuture<'a, FilePage> {
        Box::pin(async move {
            let kids = self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| !f.trashed && f.parents.iter().any(|p| p == folder_id))
                .cloned()
                .collect();
            Ok(paged(kids, 3, page_token))
        })
    }

    fn search<'a>(
        &'a self,
        query: &'a SearchQuery,
        page_token: Option<&'a str>,
    ) -> DriveFuture<'a, FilePage> {
        Box::pin(async move {
            self.searches.lock().unwrap().push(query.clone());
            let needle = query.text.to_lowercase();
            let content = self.content.lock().unwrap();
            let hits = self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| !f.trashed && f.id != ROOT && !f.is_shared_drive_root())
                .filter(|f| match &query.scope {
                    SearchScope::Drive(d) => f.drive_id.as_deref() == Some(d),
                    SearchScope::Parents(ps) => f.parents.iter().any(|p| ps.contains(p)),
                })
                .filter(|f| {
                    f.name.to_lowercase().contains(&needle)
                        || (query.mode == SearchMode::Fulltext
                            && content
                                .get(&f.id)
                                .is_some_and(|c| c.to_lowercase().contains(&needle)))
                })
                .cloned()
                .collect();
            Ok(paged(hits, query.page_size as usize, page_token))
        })
    }

    fn subfolders<'a>(
        &'a self,
        parents: &'a [String],
        page_token: Option<&'a str>,
    ) -> DriveFuture<'a, FilePage> {
        Box::pin(async move {
            assert!(
                !parents.is_empty() && parents.len() <= super::api::PARENTS_PER_QUERY,
                "{} parents",
                parents.len()
            );
            self.walks.lock().unwrap().push(parents.to_vec());
            if parents
                .iter()
                .any(|p| self.failing.lock().unwrap().contains(p))
            {
                return Err(DriveError::Http(500));
            }
            let kids = self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| {
                    !f.trashed
                        && f.mime_type == FOLDER_MIME
                        && f.parents.iter().any(|p| parents.contains(p))
                })
                .cloned()
                .collect();
            Ok(paged(kids, 7, page_token))
        })
    }

    fn shared_drives(&self) -> DriveFuture<'_, Vec<SharedDrive>> {
        Box::pin(async { Ok(self.drives.clone()) })
    }

    fn export<'a>(&'a self, id: &'a str, mime: &'a str, cap: usize) -> DriveFuture<'a, Capped> {
        Box::pin(async move {
            let f = self.lookup(id)?;
            // Like Drive: Docs export to markdown or plain text, Slides to
            // plain text only.
            let ok = match f.mime_type.as_str() {
                DOC => mime == "text/markdown" || mime == "text/plain",
                SLIDES => mime == "text/plain",
                _ => false,
            };
            if !ok {
                return Err(DriveError::Http(400));
            }
            self.content(id, cap)
        })
    }

    fn download<'a>(&'a self, id: &'a str, cap: usize) -> DriveFuture<'a, Capped> {
        Box::pin(async move { self.content(id, cap) })
    }

    fn sheet_tabs<'a>(&'a self, id: &'a str) -> DriveFuture<'a, Vec<SheetTab>> {
        Box::pin(async move {
            self.sheets
                .lock()
                .unwrap()
                .get(id)
                .cloned()
                .ok_or(DriveError::NotFound)
        })
    }

    fn permissions<'a>(&'a self, id: &'a str) -> DriveFuture<'a, Vec<Permission>> {
        Box::pin(async move {
            self.lookup(id)?;
            if self
                .permissions_fail
                .lock()
                .unwrap()
                .iter()
                .any(|f| f == id)
            {
                return Err(DriveError::Http(403));
            }
            // Like Drive: an item's list includes what it inherits.
            let files = self.files.lock().unwrap();
            let perms = self.permissions.lock().unwrap();
            let mut out = Vec::new();
            let mut at = Some(id.to_owned());
            while let Some(i) = at {
                out.extend(perms.get(&i).cloned().unwrap_or_default());
                at = files.get(&i).and_then(|f| f.parents.first().cloned());
            }
            Ok(out)
        })
    }

    fn doc_text<'a>(&'a self, id: &'a str) -> DriveFuture<'a, DocText> {
        Box::pin(async move {
            let f = self.lookup(id)?;
            if f.mime_type != DOC {
                return Err(DriveError::Http(400));
            }
            // As the Docs API has it: the body starts at index 1 and ends
            // with a newline.
            let mut text = self.text_of(id).unwrap_or_default();
            if !text.ends_with('\n') {
                text.push('\n');
            }
            let mut d = DocText {
                revision_id: self.revision(id),
                ..Default::default()
            };
            let mut at = 1;
            for c in text.chars() {
                d.chars.push(c);
                d.index.push(at);
                at += c.len_utf16() as u32;
            }
            d.end_index = at;
            Ok(d)
        })
    }

    fn doc_update<'a>(
        &'a self,
        id: &'a str,
        revision: &'a str,
        requests: Vec<serde_json::Value>,
    ) -> DriveFuture<'a, ()> {
        Box::pin(async move {
            self.lookup(id)?;
            if revision != self.revision(id) {
                return Err(DriveError::Rejected(
                    "The required revision ID does not match the latest revision.".into(),
                ));
            }
            let mut content = self.content.lock().unwrap();
            let text = content.entry(id.into()).or_default();
            if !text.ends_with('\n') {
                text.push('\n');
            }
            // UTF-16 index (from 1) to byte offset in `text`.
            let byte_at = |text: &str, index: u64| -> usize {
                let mut at = 1u64;
                for (b, c) in text.char_indices() {
                    if at >= index {
                        return b;
                    }
                    at += c.len_utf16() as u64;
                }
                text.len()
            };
            for r in &requests {
                if let Some(d) = r.get("deleteContentRange") {
                    let s = byte_at(text, d["range"]["startIndex"].as_u64().unwrap());
                    let e = byte_at(text, d["range"]["endIndex"].as_u64().unwrap());
                    text.replace_range(s..e, "");
                } else if let Some(i) = r.get("insertText") {
                    let at = byte_at(text, i["location"]["index"].as_u64().unwrap());
                    text.insert_str(at, i["text"].as_str().unwrap());
                } else {
                    return Err(DriveError::Rejected("unknown request".into()));
                }
            }
            drop(content);
            self.bump_revision(id);
            self.writes.lock().unwrap().push(format!("doc_update {id}"));
            Ok(())
        })
    }

    fn sheet_write<'a>(
        &'a self,
        id: &'a str,
        range: &'a str,
        values: &'a [Vec<Cell>],
    ) -> DriveFuture<'a, SheetWrite> {
        Box::pin(async move {
            self.lookup(id)?;
            // Just enough A1: "Tab!B2" or "B2", top-left corner only.
            let (tab, cell) = match range.rsplit_once('!') {
                Some((t, c)) => (Some(t.trim_matches('\'').replace("''", "'")), c),
                None => (None, range),
            };
            let corner = cell.split(':').next().unwrap();
            let col = corner
                .chars()
                .take_while(char::is_ascii_alphabetic)
                .fold(0usize, |n, c| {
                    n * 26 + (c.to_ascii_uppercase() as usize - 64)
                })
                - 1;
            let row: usize = corner
                .trim_start_matches(|c: char| c.is_ascii_alphabetic())
                .parse::<usize>()
                .map_err(|_| DriveError::Rejected("Unable to parse range".into()))?
                - 1;
            let mut sheets = self.sheets.lock().unwrap();
            let tabs = sheets.get_mut(id).ok_or(DriveError::NotFound)?;
            let t = match &tab {
                Some(name) => tabs.iter_mut().find(|t| &t.title == name).ok_or_else(|| {
                    DriveError::Rejected(format!("Unable to parse range: {range}"))
                })?,
                None => tabs.first_mut().ok_or(DriveError::NotFound)?,
            };
            for (r, vals) in values.iter().enumerate() {
                while t.rows.len() <= row + r {
                    t.rows.push(Vec::new());
                }
                let line = &mut t.rows[row + r];
                for (c, v) in vals.iter().enumerate() {
                    while line.len() <= col + c {
                        line.push(String::new());
                    }
                    line[col + c] = v.text();
                }
            }
            self.writes
                .lock()
                .unwrap()
                .push(format!("sheet_write {id} {range}"));
            Ok(SheetWrite {
                updated_range: range.to_owned(),
                updated_cells: values.iter().map(|r| r.len() as u64).sum(),
            })
        })
    }

    fn replace_content<'a>(
        &'a self,
        id: &'a str,
        _mime: &'a str,
        content: &'a str,
    ) -> DriveFuture<'a, DriveFile> {
        Box::pin(async move {
            let f = self.lookup(id)?;
            self.content
                .lock()
                .unwrap()
                .insert(id.into(), content.into());
            self.writes.lock().unwrap().push(format!("replace {id}"));
            Ok(f)
        })
    }

    fn create<'a>(&'a self, file: &'a NewFile) -> DriveFuture<'a, DriveFile> {
        Box::pin(async move {
            let parent = self.lookup(&file.folder_id)?;
            let id = {
                let mut n = self.next_id.lock().unwrap();
                *n += 1;
                format!("new-{n}")
            };
            let f = DriveFile {
                id: id.clone(),
                name: file.name.clone(),
                mime_type: file.mime_type.clone(),
                parents: vec![file.folder_id.clone()],
                drive_id: parent.drive_id.clone(),
                modified_time: Some("2026-12-04T10:00:00Z".into()),
                web_view_link: Some(format!("https://drive.example/{id}")),
                ..Default::default()
            };
            self.files.lock().unwrap().insert(id.clone(), f.clone());
            if file.mime_type == SHEET {
                let rows = file
                    .content
                    .lines()
                    .map(|l| l.split(',').map(str::to_owned).collect())
                    .collect();
                self.sheets.lock().unwrap().insert(
                    id.clone(),
                    vec![SheetTab {
                        title: "Sheet1".into(),
                        rows,
                    }],
                );
            } else {
                self.content
                    .lock()
                    .unwrap()
                    .insert(id.clone(), file.content.clone());
            }
            self.writes
                .lock()
                .unwrap()
                .push(format!("create {} in {}", file.name, file.folder_id));
            Ok(f)
        })
    }
}
