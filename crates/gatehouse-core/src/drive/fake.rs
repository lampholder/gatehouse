//! An in-memory Drive for tests (spec 12): shared drives, My Drive,
//! shortcuts, multiple parents, trashed items and orphans. Counts
//! `get_file` calls per id so tests can check what was fetched fresh.

use std::collections::HashMap;
use std::sync::Mutex;

use super::api::{
    Capped, DriveApi, DriveFuture, FilePage, SearchMode, SearchQuery, SearchScope, SheetTab,
};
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
    sheets: HashMap<String, Vec<SheetTab>>,
    /// Ids whose `get_file` fails with a server error.
    pub failing: Mutex<Vec<String>>,
    /// Ids that exist but the user can't see (404), as a parent might be.
    pub hidden: Vec<String>,
    gets: Mutex<HashMap<String, usize>>,
    /// Every search query text, to check what was sent.
    pub searches: Mutex<Vec<SearchQuery>>,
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
        d.sheets.insert(id.into(), tabs);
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
                    SearchScope::AllDrives => true,
                    SearchScope::Drive(d) => f.drive_id.as_deref() == Some(d),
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
        Box::pin(async move { self.sheets.get(id).cloned().ok_or(DriveError::NotFound) })
    }
}
