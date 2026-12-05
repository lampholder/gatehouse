//! [`DriveApi`]: what the policy layer and the MCP tools need from Drive,
//! and its implementation over the real client.
//!
//! Every call that names an item checks the id first ([`super::valid_id`]),
//! so nothing Claude supplies reaches a URL path or a `q` expression
//! unchecked.

use std::future::Future;
use std::pin::Pin;

use serde::Deserialize;

use super::write::{Cell, DocText, NewFile, Permission, SheetWrite, multipart, parse_doc};
use super::{
    Body, DriveClient, DriveError, DriveFile, FILE_FIELDS, FOLDER_MIME, FileList, Listing,
    SharedDrive, escape_q, file_list_params, valid_id,
};

pub type DriveFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, DriveError>> + Send + 'a>>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilePage {
    pub files: Vec<DriveFile>,
    pub next_page_token: Option<String>,
}

/// Bytes read up to a cap, and whether there was more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capped {
    pub bytes: Vec<u8>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    Fulltext,
    Name,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchScope {
    /// `corpora=drive&driveId=…`: one whole shared drive.
    Drive(String),
    /// Direct children of these folders (spec 5.5: at most
    /// [`PARENTS_PER_QUERY`]), in any drive. Never all of Drive: there's no
    /// way to ask for that.
    Parents(Vec<String>),
}

/// Folder ids in one `in parents` clause, to keep the query short.
pub const PARENTS_PER_QUERY: usize = 50;
/// Page size for listing subfolders.
const SUBFOLDER_PAGE: u32 = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    pub mode: SearchMode,
    pub scope: SearchScope,
    pub page_size: u32,
}

/// One tab of a spreadsheet, as formatted values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetTab {
    pub title: String,
    pub rows: Vec<Vec<String>>,
}

/// What Gatehouse needs from Drive. Object-safe so the tools can hold an
/// `Arc<dyn DriveApi>`.
pub trait DriveApi: Send + Sync {
    /// `files.get` with the standard projection. Never cached here.
    fn get_file<'a>(&'a self, id: &'a str) -> DriveFuture<'a, DriveFile>;
    /// The id of the user's My Drive root.
    fn root_id(&self) -> DriveFuture<'_, String>;
    /// One page of a folder's children, trashed ones left out.
    fn list_children<'a>(
        &'a self,
        folder_id: &'a str,
        drive_id: Option<&'a str>,
        page_token: Option<&'a str>,
    ) -> DriveFuture<'a, FilePage>;
    fn search<'a>(
        &'a self,
        query: &'a SearchQuery,
        page_token: Option<&'a str>,
    ) -> DriveFuture<'a, FilePage>;
    /// One page of the folders directly inside any of `parents` (at most
    /// [`PARENTS_PER_QUERY`]), trashed ones left out. Shortcuts aren't
    /// folders, so they aren't followed.
    fn subfolders<'a>(
        &'a self,
        parents: &'a [String],
        page_token: Option<&'a str>,
    ) -> DriveFuture<'a, FilePage>;
    /// The first page of shared drives the user is a member of.
    fn shared_drives(&self) -> DriveFuture<'_, Vec<SharedDrive>>;
    /// `files.export`, at most `cap` bytes.
    fn export<'a>(&'a self, id: &'a str, mime: &'a str, cap: usize) -> DriveFuture<'a, Capped>;
    /// `files.get?alt=media`, at most `cap` bytes.
    fn download<'a>(&'a self, id: &'a str, cap: usize) -> DriveFuture<'a, Capped>;
    /// Every tab of a Google Sheet.
    fn sheet_tabs<'a>(&'a self, id: &'a str) -> DriveFuture<'a, Vec<SheetTab>>;

    // -- Edits (phase 6). Never sharing, moving, trashing or deleting. -------

    /// Who can see an item, inherited access included.
    fn permissions<'a>(&'a self, id: &'a str) -> DriveFuture<'a, Vec<Permission>>;
    /// A Google Doc's body text with its indexes, and its revision.
    fn doc_text<'a>(&'a self, id: &'a str) -> DriveFuture<'a, DocText>;
    /// `documents.batchUpdate`, refused by Google if the Doc is no longer at
    /// `revision`.
    fn doc_update<'a>(
        &'a self,
        id: &'a str,
        revision: &'a str,
        requests: Vec<serde_json::Value>,
    ) -> DriveFuture<'a, ()>;
    /// Writes `values` into `range` as they are: never parsed as formulas.
    fn sheet_write<'a>(
        &'a self,
        id: &'a str,
        range: &'a str,
        values: &'a [Vec<Cell>],
    ) -> DriveFuture<'a, SheetWrite>;
    /// Replaces a file's content. Its name, place and sharing stay.
    fn replace_content<'a>(
        &'a self,
        id: &'a str,
        mime: &'a str,
        content: &'a str,
    ) -> DriveFuture<'a, DriveFile>;
    fn create<'a>(&'a self, file: &'a NewFile) -> DriveFuture<'a, DriveFile>;
}

fn check(id: &str) -> Result<(), DriveError> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(DriveError::BadId)
    }
}

/// Query parameters for a search (spec 5.5 step 1 and 2). Pure.
pub fn search_params(q: &SearchQuery, page_token: Option<&str>) -> Vec<(&'static str, String)> {
    let field = match q.mode {
        SearchMode::Fulltext => "fullText",
        SearchMode::Name => "name",
    };
    let mut text = format!(
        "{field} contains '{}' and trashed = false",
        escape_q(&q.text)
    );
    if let SearchScope::Parents(ids) = &q.scope {
        text.push_str(&format!(" and {}", parents_clause(ids)));
    }
    let mut p = vec![
        ("q", text),
        ("supportsAllDrives", "true".to_owned()),
        ("includeItemsFromAllDrives", "true".to_owned()),
        ("pageSize", q.page_size.to_string()),
        ("fields", format!("nextPageToken,files({FILE_FIELDS})")),
    ];
    match &q.scope {
        // `corpora=drive` would need membership of the folder's drive; see
        // `file_list_params`. The parents clause is what limits it.
        SearchScope::Parents(_) => p.push(("corpora", "allDrives".to_owned())),
        SearchScope::Drive(id) => {
            p.push(("corpora", "drive".to_owned()));
            p.push(("driveId", id.clone()));
        }
    }
    if let Some(t) = page_token {
        p.push(("pageToken", t.to_owned()));
    }
    p
}

/// `('a' in parents or 'b' in parents)`.
fn parents_clause(ids: &[String]) -> String {
    let each: Vec<String> = ids
        .iter()
        .map(|id| format!("'{}' in parents", escape_q(id)))
        .collect();
    format!("({})", each.join(" or "))
}

/// Query parameters for listing subfolders (spec 5.5, the folder tree). Pure.
pub fn subfolder_params(
    parents: &[String],
    page_token: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut p = vec![
        (
            "q",
            format!(
                "mimeType = '{FOLDER_MIME}' and trashed = false and {}",
                parents_clause(parents)
            ),
        ),
        ("corpora", "allDrives".to_owned()),
        ("supportsAllDrives", "true".to_owned()),
        ("includeItemsFromAllDrives", "true".to_owned()),
        ("pageSize", SUBFOLDER_PAGE.to_string()),
        ("fields", format!("nextPageToken,files({FILE_FIELDS})")),
    ];
    if let Some(t) = page_token {
        p.push(("pageToken", t.to_owned()));
    }
    p
}

/// An empty or oversized parents list, or a bad id, never makes a query:
/// with no parents clause it would search all of Drive.
fn check_parents(ids: &[String]) -> Result<(), DriveError> {
    if ids.is_empty() || ids.len() > PARENTS_PER_QUERY {
        return Err(DriveError::BadId);
    }
    ids.iter().try_for_each(|id| check(id))
}

/// A sheet name as an A1 range: quoted, with quotes doubled.
pub fn a1_sheet(title: &str) -> String {
    format!("'{}'", title.replace('\'', "''"))
}

#[derive(Deserialize)]
struct Spreadsheet {
    #[serde(default)]
    sheets: Vec<Sheet>,
}

#[derive(Deserialize)]
struct Sheet {
    properties: SheetProperties,
}

#[derive(Deserialize)]
struct SheetProperties {
    title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BatchValues {
    #[serde(default)]
    value_ranges: Vec<ValueRange>,
}

#[derive(Deserialize)]
struct ValueRange {
    #[serde(default)]
    values: Vec<Vec<serde_json::Value>>,
}

fn cell(v: serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s,
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

impl DriveApi for DriveClient {
    fn get_file<'a>(&'a self, id: &'a str) -> DriveFuture<'a, DriveFile> {
        Box::pin(async move {
            check(id)?;
            self.get_json(
                &format!("files/{id}"),
                &[
                    ("fields", FILE_FIELDS.to_owned()),
                    ("supportsAllDrives", "true".to_owned()),
                ],
            )
            .await
        })
    }

    fn root_id(&self) -> DriveFuture<'_, String> {
        Box::pin(async move {
            #[derive(Deserialize)]
            struct Id {
                id: String,
            }
            let r: Id = self
                .get_json("files/root", &[("fields", "id".to_owned())])
                .await?;
            Ok(r.id)
        })
    }

    fn list_children<'a>(
        &'a self,
        folder_id: &'a str,
        drive_id: Option<&'a str>,
        page_token: Option<&'a str>,
    ) -> DriveFuture<'a, FilePage> {
        Box::pin(async move {
            check(folder_id)?;
            let listing = Listing::Folder {
                folder_id: folder_id.to_owned(),
                drive_id: drive_id.map(str::to_owned),
            };
            let list: FileList = self
                .get_json("files", &file_list_params(&listing, page_token))
                .await?;
            Ok(FilePage {
                files: list.files.into_iter().filter(|f| !f.trashed).collect(),
                next_page_token: list.next_page_token,
            })
        })
    }

    fn search<'a>(
        &'a self,
        query: &'a SearchQuery,
        page_token: Option<&'a str>,
    ) -> DriveFuture<'a, FilePage> {
        Box::pin(async move {
            match &query.scope {
                SearchScope::Drive(id) => check(id)?,
                SearchScope::Parents(ids) => check_parents(ids)?,
            }
            let list: FileList = self
                .get_json("files", &search_params(query, page_token))
                .await?;
            Ok(FilePage {
                files: list.files,
                next_page_token: list.next_page_token,
            })
        })
    }

    fn subfolders<'a>(
        &'a self,
        parents: &'a [String],
        page_token: Option<&'a str>,
    ) -> DriveFuture<'a, FilePage> {
        Box::pin(async move {
            check_parents(parents)?;
            let list: FileList = self
                .get_json("files", &subfolder_params(parents, page_token))
                .await?;
            Ok(FilePage {
                files: list.files,
                next_page_token: list.next_page_token,
            })
        })
    }

    fn shared_drives(&self) -> DriveFuture<'_, Vec<SharedDrive>> {
        Box::pin(async move {
            Ok(self
                .browse(&Listing::SharedDrives, None)
                .await?
                .items
                .into_iter()
                .map(|i| SharedDrive {
                    id: i.id,
                    name: i.name,
                })
                .collect())
        })
    }

    fn export<'a>(&'a self, id: &'a str, mime: &'a str, cap: usize) -> DriveFuture<'a, Capped> {
        Box::pin(async move {
            check(id)?;
            self.get_capped(
                &format!("files/{id}/export"),
                &[("mimeType", mime.to_owned())],
                cap,
            )
            .await
        })
    }

    fn download<'a>(&'a self, id: &'a str, cap: usize) -> DriveFuture<'a, Capped> {
        Box::pin(async move {
            check(id)?;
            self.get_capped(
                &format!("files/{id}"),
                &[
                    ("alt", "media".to_owned()),
                    ("supportsAllDrives", "true".to_owned()),
                ],
                cap,
            )
            .await
        })
    }

    fn sheet_tabs<'a>(&'a self, id: &'a str) -> DriveFuture<'a, Vec<SheetTab>> {
        Box::pin(async move {
            check(id)?;
            let base = format!("{}/spreadsheets/{id}", self.auth.endpoints().sheets);
            let book: Spreadsheet = self
                .get_url_json(&base, &[("fields", "sheets.properties.title".to_owned())])
                .await?;
            let titles: Vec<String> = book
                .sheets
                .into_iter()
                .map(|s| s.properties.title)
                .collect();
            if titles.is_empty() {
                return Ok(Vec::new());
            }
            let mut params: Vec<(&str, String)> =
                titles.iter().map(|t| ("ranges", a1_sheet(t))).collect();
            params.push(("valueRenderOption", "FORMATTED_VALUE".to_owned()));
            params.push(("majorDimension", "ROWS".to_owned()));
            let values: BatchValues = self
                .get_url_json(&format!("{base}/values:batchGet"), &params)
                .await?;
            let mut ranges = values.value_ranges.into_iter();
            Ok(titles
                .into_iter()
                .map(|title| SheetTab {
                    title,
                    rows: ranges
                        .next()
                        .map(|r| {
                            r.values
                                .into_iter()
                                .map(|row| row.into_iter().map(cell).collect())
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect())
        })
    }

    fn permissions<'a>(&'a self, id: &'a str) -> DriveFuture<'a, Vec<Permission>> {
        Box::pin(self.permissions_impl(id))
    }

    fn doc_text<'a>(&'a self, id: &'a str) -> DriveFuture<'a, DocText> {
        Box::pin(async move {
            check(id)?;
            let url = url_with(&self.ep().docs, &["documents", id])?;
            let doc: serde_json::Value = self
                .get_url_json(
                    &url,
                    &[
                        ("suggestionsViewMode", "SUGGESTIONS_INLINE".to_owned()),
                        ("fields", "revisionId,body(content)".to_owned()),
                    ],
                )
                .await?;
            Ok(parse_doc(&doc))
        })
    }

    fn doc_update<'a>(
        &'a self,
        id: &'a str,
        revision: &'a str,
        requests: Vec<serde_json::Value>,
    ) -> DriveFuture<'a, ()> {
        Box::pin(async move {
            check(id)?;
            let url = url_with(
                &self.ep().docs,
                &["documents", &format!("{id}:batchUpdate")],
            )?;
            let _: serde_json::Value = self
                .write_json(
                    reqwest::Method::POST,
                    &url,
                    &[],
                    Body::Json(serde_json::json!({
                        "requests": requests,
                        "writeControl": { "requiredRevisionId": revision },
                    })),
                )
                .await?;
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
            check(id)?;
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Updated {
                #[serde(default)]
                updated_range: String,
                #[serde(default)]
                updated_cells: u64,
            }
            let url = url_with(&self.ep().sheets, &["spreadsheets", id, "values", range])?;
            let r: Updated = self
                .write_json(
                    reqwest::Method::PUT,
                    &url,
                    // RAW: "=IMPORTXML(…)" stays text, so a formula can't
                    // send the sheet's data anywhere.
                    &[("valueInputOption", "RAW".to_owned())],
                    Body::Json(serde_json::json!({
                        "range": range,
                        "majorDimension": "ROWS",
                        "values": values,
                    })),
                )
                .await?;
            Ok(SheetWrite {
                updated_range: r.updated_range,
                updated_cells: r.updated_cells,
            })
        })
    }

    fn replace_content<'a>(
        &'a self,
        id: &'a str,
        mime: &'a str,
        content: &'a str,
    ) -> DriveFuture<'a, DriveFile> {
        Box::pin(async move {
            check(id)?;
            let url = url_with(&self.ep().upload, &["files", id])?;
            self.write_json(
                reqwest::Method::PATCH,
                &url,
                &[
                    ("uploadType", "media".to_owned()),
                    ("supportsAllDrives", "true".to_owned()),
                    ("fields", FILE_FIELDS.to_owned()),
                ],
                Body::Raw {
                    content_type: format!("{mime}; charset=UTF-8"),
                    bytes: content.as_bytes().to_vec(),
                },
            )
            .await
        })
    }

    fn create<'a>(&'a self, file: &'a NewFile) -> DriveFuture<'a, DriveFile> {
        Box::pin(async move {
            check(&file.folder_id)?;
            let meta = serde_json::json!({
                "name": file.name,
                "mimeType": file.mime_type,
                "parents": [file.folder_id],
            });
            let (content_type, bytes) = multipart(
                &meta,
                &format!("{}; charset=UTF-8", file.media_type),
                file.content.as_bytes(),
            );
            let url = url_with(&self.ep().upload, &["files"])?;
            self.write_json(
                reqwest::Method::POST,
                &url,
                &[
                    ("uploadType", "multipart".to_owned()),
                    ("supportsAllDrives", "true".to_owned()),
                    ("fields", FILE_FIELDS.to_owned()),
                ],
                Body::Raw {
                    content_type,
                    bytes,
                },
            )
            .await
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PermissionList {
    #[serde(default)]
    permissions: Vec<Permission>,
    next_page_token: Option<String>,
}

/// Enough pages for any real file; past this, Gatehouse can't be sure, and
/// the caller refuses.
const MAX_PERMISSION_PAGES: usize = 10;

/// `base` with `segments` appended to its path, each percent-encoded.
fn url_with(base: &str, segments: &[&str]) -> Result<String, DriveError> {
    let mut url = url::Url::parse(base).map_err(|e| DriveError::Network(e.to_string()))?;
    url.path_segments_mut()
        .map_err(|_| DriveError::Network("bad endpoint".into()))?
        .extend(segments);
    Ok(url.into())
}

impl DriveClient {
    fn ep(&self) -> &crate::auth::google::Endpoints {
        self.auth.endpoints()
    }
}

impl DriveClient {
    async fn permissions_impl(&self, id: &str) -> Result<Vec<Permission>, DriveError> {
        check(id)?;
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..MAX_PERMISSION_PAGES {
            let mut params = vec![
                ("supportsAllDrives", "true".to_owned()),
                ("pageSize", "100".to_owned()),
                (
                    "fields",
                    "nextPageToken,permissions(type,role,emailAddress,domain,deleted)".to_owned(),
                ),
            ];
            if let Some(t) = &token {
                params.push(("pageToken", t.clone()));
            }
            let page: PermissionList = self
                .get_json(&format!("files/{id}/permissions"), &params)
                .await?;
            out.extend(page.permissions);
            match page.next_page_token {
                Some(t) => token = Some(t),
                None => return Ok(out),
            }
        }
        Err(DriveError::Rejected(
            "this item is shared with too many people to check".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(text: &str, mode: SearchMode, scope: SearchScope) -> SearchQuery {
        SearchQuery {
            text: text.into(),
            mode,
            scope,
            page_size: 50,
        }
    }

    fn map(p: Vec<(&'static str, String)>) -> std::collections::HashMap<&'static str, String> {
        p.into_iter().collect()
    }

    #[test]
    fn search_escapes_the_query_and_sets_every_drive_flag() {
        let p = map(search_params(
            &q(
                "x' or name contains '",
                SearchMode::Fulltext,
                SearchScope::Parents(vec!["f1".into(), "f'2".into()]),
            ),
            Some("tok"),
        ));
        assert_eq!(
            p["q"],
            r"fullText contains 'x\' or name contains \'' and trashed = false and ('f1' in parents or 'f\'2' in parents)"
        );
        assert_eq!(p["corpora"], "allDrives");
        assert_eq!(p["supportsAllDrives"], "true");
        assert_eq!(p["includeItemsFromAllDrives"], "true");
        assert_eq!(p["pageToken"], "tok");
        assert!(p["fields"].contains("parents"));
        assert!(!p.contains_key("driveId"));
    }

    #[test]
    fn subfolders_are_listed_by_parent_and_never_follow_shortcuts() {
        let p = map(subfolder_params(&["a".into(), "b".into()], None));
        assert_eq!(
            p["q"],
            "mimeType = 'application/vnd.google-apps.folder' and trashed = false \
             and ('a' in parents or 'b' in parents)"
        );
        assert_eq!(p["corpora"], "allDrives");
        assert!(!p.contains_key("pageToken"));
    }

    #[test]
    fn a_query_never_goes_out_without_its_scope() {
        assert!(check_parents(&[]).is_err());
        let many: Vec<String> = (0..=PARENTS_PER_QUERY).map(|i| format!("f{i}")).collect();
        assert!(check_parents(&many).is_err());
        assert!(check_parents(&["ok".into(), "no way".into()]).is_err());
        assert!(check_parents(&["ok".into()]).is_ok());
    }

    #[test]
    fn search_in_one_drive() {
        let p = map(search_params(
            &q(r"a\b", SearchMode::Name, SearchScope::Drive("D1".into())),
            None,
        ));
        assert_eq!(p["q"], r"name contains 'a\\b' and trashed = false");
        assert_eq!(p["corpora"], "drive");
        assert_eq!(p["driveId"], "D1");
        assert!(!p.contains_key("pageToken"));
    }

    #[test]
    fn sheet_names_are_quoted_for_ranges() {
        assert_eq!(a1_sheet("Q1"), "'Q1'");
        assert_eq!(a1_sheet("Bob's tab!"), "'Bob''s tab!'");
    }

    #[test]
    fn ids_are_checked() {
        assert!(valid_id("1aF3-x_Y"));
        assert!(!valid_id(""));
        assert!(!valid_id("../secret"));
        assert!(!valid_id("a b"));
        assert!(!valid_id("a?alt=media"));
        assert!(!valid_id(&"a".repeat(257)));
    }
}
