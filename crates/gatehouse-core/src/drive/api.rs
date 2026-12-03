//! [`DriveApi`]: what the policy layer and the MCP tools need from Drive,
//! and its implementation over the real client.
//!
//! Every call that names an item checks the id first ([`super::valid_id`]),
//! so nothing Claude supplies reaches a URL path or a `q` expression
//! unchecked.

use std::future::Future;
use std::pin::Pin;

use serde::Deserialize;

use super::{
    DriveClient, DriveError, DriveFile, FILE_FIELDS, FileList, Listing, SharedDrive, escape_q,
    file_list_params, valid_id,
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
    /// `corpora=allDrives`.
    AllDrives,
    /// `corpora=drive&driveId=…`: only one shared drive.
    Drive(String),
}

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
    /// The first page of shared drives the user is a member of.
    fn shared_drives(&self) -> DriveFuture<'_, Vec<SharedDrive>>;
    /// `files.export`, at most `cap` bytes.
    fn export<'a>(&'a self, id: &'a str, mime: &'a str, cap: usize) -> DriveFuture<'a, Capped>;
    /// `files.get?alt=media`, at most `cap` bytes.
    fn download<'a>(&'a self, id: &'a str, cap: usize) -> DriveFuture<'a, Capped>;
    /// Every tab of a Google Sheet.
    fn sheet_tabs<'a>(&'a self, id: &'a str) -> DriveFuture<'a, Vec<SheetTab>>;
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
    let mut p = vec![
        (
            "q",
            format!(
                "{field} contains '{}' and trashed = false",
                escape_q(&q.text)
            ),
        ),
        ("supportsAllDrives", "true".to_owned()),
        ("includeItemsFromAllDrives", "true".to_owned()),
        ("pageSize", q.page_size.to_string()),
        ("fields", format!("nextPageToken,files({FILE_FIELDS})")),
    ];
    match &q.scope {
        SearchScope::AllDrives => p.push(("corpora", "allDrives".to_owned())),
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
            if let SearchScope::Drive(id) = &query.scope {
                check(id)?;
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
                SearchScope::AllDrives,
            ),
            Some("tok"),
        ));
        assert_eq!(
            p["q"],
            r"fullText contains 'x\' or name contains \'' and trashed = false"
        );
        assert_eq!(p["corpora"], "allDrives");
        assert_eq!(p["supportsAllDrives"], "true");
        assert_eq!(p["includeItemsFromAllDrives"], "true");
        assert_eq!(p["pageToken"], "tok");
        assert!(p["fields"].contains("parents"));
        assert!(!p.contains_key("driveId"));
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
