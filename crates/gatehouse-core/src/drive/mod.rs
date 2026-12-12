//! A thin Drive v3 (and Sheets v4) client over `reqwest` (spec 3.1, 5.1).
//!
//! [`DriveClient`] does the HTTP. [`DriveApi`] is the trait the policy layer
//! uses, so `resolve` and the MCP tools are tested against an in-memory fake
//! (spec 12).
//!
//! Logging: status codes only. Never names, ids or query text.

mod api;
#[cfg(test)]
pub(crate) mod fake;
pub mod write;

pub use api::{
    Capped, DriveApi, DriveFuture, FilePage, PARENTS_PER_QUERY, SearchMode, SearchQuery,
    SearchScope, SheetTab,
};
pub use write::{Cell, DocText, NewFile, Permission, SheetWrite};

use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::auth::{Auth, AuthError};

pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
pub const SHORTCUT_MIME: &str = "application/vnd.google-apps.shortcut";

/// The standard file projection (spec 5.1).
pub const FILE_FIELDS: &str = "id,name,mimeType,parents,driveId,trashed,size,modifiedTime,\
webViewLink,shortcutDetails(targetId,targetMimeType),owners(emailAddress)";

const PAGE_SIZE: &str = "100";
const MAX_ATTEMPTS: u32 = 3;

/// Escapes a string for a single-quoted literal in a Drive `q` expression:
/// backslash first, then single quote (spec 5.1).
pub fn escape_q(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// The standard projection (spec 5.1). Serialised as Drive spells it, for
/// `get_metadata`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFile {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub parents: Vec<String>,
    pub drive_id: Option<String>,
    #[serde(default)]
    pub trashed: bool,
    pub size: Option<String>,
    pub modified_time: Option<String>,
    /// Drive's own link to the item, for any file type.
    pub web_view_link: Option<String>,
    pub shortcut_details: Option<ShortcutDetails>,
    /// Who owns it. Drive gives owners for My Drive items only; items in
    /// a shared drive belong to the drive. Used for the risk rating, never
    /// shown to Claude.
    #[serde(default, skip_serializing)]
    pub owners: Vec<Owner>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Owner {
    pub email_address: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutDetails {
    pub target_id: Option<String>,
    pub target_mime_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SharedDrive {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

impl DriveFile {
    pub fn is_folder(&self) -> bool {
        self.mime_type == FOLDER_MIME
    }

    pub fn is_shortcut(&self) -> bool {
        self.mime_type == SHORTCUT_MIME
    }

    /// A shared drive's root folder: its id is the drive id (spec 5.2).
    pub fn is_shared_drive_root(&self) -> bool {
        self.drive_id.as_deref() == Some(self.id.as_str())
    }
}

/// Drive ids are letters, digits, `-` and `_`. Anything else is refused
/// before it goes near a URL path or a `q` expression.
pub fn valid_id(id: &str) -> bool {
    (1..=256).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    #[serde(default)]
    files: Vec<DriveFile>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveList {
    #[serde(default)]
    drives: Vec<SharedDrive>,
    next_page_token: Option<String>,
}

/// What to list in the browse tree.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Listing {
    /// The "Shared drives" tab.
    SharedDrives,
    /// The "My Drive" tab: the children of the user's My Drive root.
    MyDrive,
    /// The "Shared with me" tab.
    SharedWithMe,
    /// A folder's (or a shared drive's) children. `drive_id` is set for
    /// folders in a shared drive.
    Folder {
        folder_id: String,
        drive_id: Option<String>,
    },
}

/// One row of the browse tree, as the UI gets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BrowseItem {
    pub id: String,
    pub name: String,
    /// `drive`, `folder`, `file` or `shortcut`.
    pub kind: &'static str,
    pub mime_type: String,
    pub modified_time: Option<String>,
    pub size: Option<u64>,
    pub drive_id: Option<String>,
    /// The folder to list when this row is expanded: the item itself for a
    /// drive or folder, the target for a shortcut to a folder. `None` when it
    /// can't be expanded.
    pub children_of: Option<String>,
    /// For a shortcut, what it points at. Profile rules go on the target,
    /// because access is decided on the target (spec 5.3).
    pub target_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BrowsePage {
    pub items: Vec<BrowseItem>,
    pub next_page_token: Option<String>,
}

impl From<SharedDrive> for BrowseItem {
    fn from(d: SharedDrive) -> Self {
        Self {
            // A shared drive's root folder id equals its drive id (spec 5.2).
            children_of: Some(d.id.clone()),
            drive_id: Some(d.id.clone()),
            id: d.id,
            name: d.name,
            kind: "drive",
            mime_type: String::new(),
            modified_time: None,
            size: None,
            target_id: None,
        }
    }
}

impl From<DriveFile> for BrowseItem {
    fn from(f: DriveFile) -> Self {
        let (kind, children_of) = if f.mime_type == FOLDER_MIME {
            ("folder", Some(f.id.clone()))
        } else if f.mime_type == SHORTCUT_MIME {
            let target = f.shortcut_details.as_ref().and_then(|s| {
                (s.target_mime_type.as_deref() == Some(FOLDER_MIME))
                    .then(|| s.target_id.clone())
                    .flatten()
            });
            ("shortcut", target)
        } else {
            ("file", None)
        };
        let target_id = if kind == "shortcut" {
            f.shortcut_details
                .as_ref()
                .and_then(|s| s.target_id.clone())
        } else {
            None
        };
        Self {
            target_id,
            id: f.id,
            name: f.name,
            kind,
            mime_type: f.mime_type,
            modified_time: f.modified_time,
            size: f.size.and_then(|s| s.parse().ok()),
            drive_id: f.drive_id,
            children_of,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DriveError {
    #[error(transparent)]
    Auth(#[from] AuthError),
    /// 404: it doesn't exist, or the user can't see it.
    #[error("Not found in Google Drive.")]
    NotFound,
    #[error("That isn't a valid Drive id.")]
    BadId,
    #[error("Google Drive returned HTTP {0}.")]
    Http(u16),
    #[error("Couldn't reach Google Drive: {0}")]
    Network(String),
    /// Google refused a write and said why (a 400, 403 or 409).
    #[error("Google refused the change: {0}")]
    Rejected(String),
}

/// What a call sends.
pub(crate) enum Body {
    None,
    Json(serde_json::Value),
    Raw {
        content_type: String,
        bytes: Vec<u8>,
    },
}

/// Google's own words for a refused write, from its error body: short, and
/// never the request.
async fn google_message(resp: reqwest::Response) -> String {
    let v: serde_json::Value = resp.json().await.unwrap_or_default();
    let msg = v["error"]["message"]
        .as_str()
        .unwrap_or("no reason given")
        .trim();
    msg.chars().take(300).collect()
}

/// Query parameters for a files.list call (spec 5.1). Pure, so it's tested
/// without a network.
pub fn file_list_params(
    listing: &Listing,
    page_token: Option<&str>,
) -> Vec<(&'static str, String)> {
    let parent_q = |id: &str| format!("'{}' in parents and trashed = false", escape_q(id));
    let (q, corpora) = match listing {
        Listing::SharedDrives => unreachable!("shared drives use drives.list"),
        Listing::MyDrive => (parent_q("root"), "user"),
        Listing::SharedWithMe => ("sharedWithMe = true and trashed = false".to_owned(), "user"),
        // `corpora=drive` would need the user to be a member of the drive,
        // which isn't true for a folder shared out of someone else's shared
        // drive. `allDrives` works for both; a parent query is narrow enough
        // that its cost doesn't matter.
        Listing::Folder {
            folder_id,
            drive_id,
        } => (
            parent_q(folder_id),
            if drive_id.is_some() {
                "allDrives"
            } else {
                "user"
            },
        ),
    };
    let mut p = vec![
        ("q", q),
        ("corpora", corpora.to_owned()),
        ("supportsAllDrives", "true".to_owned()),
        ("includeItemsFromAllDrives", "true".to_owned()),
        ("orderBy", "folder,name_natural".to_owned()),
        ("pageSize", PAGE_SIZE.to_owned()),
        ("fields", format!("nextPageToken,files({FILE_FIELDS})")),
    ];
    if let Some(t) = page_token {
        p.push(("pageToken", t.to_owned()));
    }
    p
}

pub struct DriveClient {
    auth: Arc<Auth>,
    retry_base: Duration,
}

impl DriveClient {
    pub fn new(auth: Arc<Auth>) -> Self {
        Self {
            auth,
            retry_base: Duration::from_millis(500),
        }
    }

    /// One page of the browse tree.
    pub async fn browse(
        &self,
        listing: &Listing,
        page_token: Option<&str>,
    ) -> Result<BrowsePage, DriveError> {
        if *listing == Listing::SharedDrives {
            // drives.list takes neither supportsAllDrives nor a `q` here.
            let mut params = vec![
                ("pageSize", PAGE_SIZE.to_owned()),
                ("fields", "nextPageToken,drives(id,name)".to_owned()),
            ];
            if let Some(t) = page_token {
                params.push(("pageToken", t.to_owned()));
            }
            let list: DriveList = self.get_json("drives", &params).await?;
            return Ok(BrowsePage {
                items: list.drives.into_iter().map(Into::into).collect(),
                next_page_token: list.next_page_token,
            });
        }
        let list: FileList = self
            .get_json("files", &file_list_params(listing, page_token))
            .await?;
        Ok(BrowsePage {
            items: list
                .files
                .into_iter()
                .filter(|f| !f.trashed)
                .map(Into::into)
                .collect(),
            next_page_token: list.next_page_token,
        })
    }

    /// GET `path` under the Drive endpoint, as JSON.
    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        params: &[(&str, String)],
    ) -> Result<T, DriveError> {
        let url = format!("{}/{path}", self.auth.endpoints().drive);
        self.get_url_json(&url, params).await
    }

    async fn get_url_json<T: DeserializeOwned>(
        &self,
        url: &str,
        params: &[(&str, String)],
    ) -> Result<T, DriveError> {
        self.send(url, params)
            .await?
            .json()
            .await
            .map_err(|e| DriveError::Network(e.without_url().to_string()))
    }

    /// GET `path` under the Drive endpoint, reading at most `cap` bytes.
    async fn get_capped(
        &self,
        path: &str,
        params: &[(&str, String)],
        cap: usize,
    ) -> Result<Capped, DriveError> {
        let url = format!("{}/{path}", self.auth.endpoints().drive);
        let mut resp = self.send(&url, params).await?;
        let mut bytes = Vec::new();
        let net = |e: reqwest::Error| DriveError::Network(e.without_url().to_string());
        while let Some(chunk) = resp.chunk().await.map_err(net)? {
            let room = cap - bytes.len();
            if chunk.len() > room {
                bytes.extend_from_slice(&chunk[..room]);
                return Ok(Capped {
                    bytes,
                    truncated: true,
                });
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(Capped {
            bytes,
            truncated: false,
        })
    }

    /// GET with the access token.
    async fn send(
        &self,
        url: &str,
        params: &[(&str, String)],
    ) -> Result<reqwest::Response, DriveError> {
        self.request(reqwest::Method::GET, url, params, &Body::None)
            .await
    }

    /// A write, as JSON in and out.
    pub(crate) async fn write_json<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        url: &str,
        params: &[(&str, String)],
        body: Body,
    ) -> Result<T, DriveError> {
        self.request(method, url, params, &body)
            .await?
            .json()
            .await
            .map_err(|e| DriveError::Network(e.without_url().to_string()))
    }

    /// A call with the access token. A 401 refreshes the token once.
    /// Reads retry 429 and 5xx with jittered backoff, three attempts in all
    /// (spec 5.1). Writes retry only what Google can't have acted on (a
    /// 429, or no connection), so a change is never made twice.
    async fn request(
        &self,
        method: reqwest::Method,
        url: &str,
        params: &[(&str, String)],
        body: &Body,
    ) -> Result<reqwest::Response, DriveError> {
        let write = method != reqwest::Method::GET;
        let mut refreshed = false;
        let mut attempt = 0;
        loop {
            attempt += 1;
            let token = self.auth.access_token().await?;
            let mut req = self
                .auth
                .http()
                .request(method.clone(), url)
                .query(params)
                .bearer_auth(token.expose());
            req = match body {
                Body::None => req,
                Body::Json(v) => req.json(v),
                Body::Raw {
                    content_type,
                    bytes,
                } => req
                    .header(reqwest::header::CONTENT_TYPE, content_type)
                    .body(bytes.clone()),
            };
            let resp = match req.send().await {
                Ok(r) => r,
                Err(e)
                    if attempt < MAX_ATTEMPTS && (e.is_connect() || (!write && e.is_timeout())) =>
                {
                    self.backoff(attempt).await;
                    continue;
                }
                Err(e) => return Err(DriveError::Network(e.without_url().to_string())),
            };
            let status = resp.status().as_u16();
            match status {
                200..=299 => return Ok(resp),
                401 if !refreshed => {
                    refreshed = true;
                    self.auth.invalidate_access_token().await;
                }
                404 => return Err(DriveError::NotFound),
                429 if attempt < MAX_ATTEMPTS => {
                    tracing::info!(status, attempt, "Drive call failed; retrying");
                    self.backoff(attempt).await;
                }
                500..=599 if !write && attempt < MAX_ATTEMPTS => {
                    tracing::info!(status, attempt, "Drive call failed; retrying");
                    self.backoff(attempt).await;
                }
                400 | 403 | 409 | 412 if write => {
                    tracing::info!(status, "Drive write refused");
                    return Err(DriveError::Rejected(google_message(resp).await));
                }
                _ => {
                    tracing::info!(status, "Drive call failed");
                    return Err(DriveError::Http(status));
                }
            }
        }
    }

    /// `base * 2^(attempt-1)` plus up to `base` of jitter.
    async fn backoff(&self, attempt: u32) {
        let mut b = [0u8; 2];
        let _ = getrandom::fill(&mut b);
        let jitter = self
            .retry_base
            .mul_f64(f64::from(u16::from_le_bytes(b)) / 65535.0);
        tokio::time::sleep(self.retry_base * 2u32.pow(attempt - 1) + jitter).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{OAuthClient, Secret};
    use crate::secrets::{MemoryStore, SecretStore};
    use crate::testutil::FakeGoogle;
    use crate::{Core, GoogleStatus};

    #[test]
    fn escape_q_backslash_first_then_quote() {
        assert_eq!(escape_q("plain"), "plain");
        assert_eq!(escape_q("it's"), "it\\'s");
        assert_eq!(escape_q("a\\b"), "a\\\\b");
        assert_eq!(escape_q("\\'"), "\\\\\\'");
    }

    #[test]
    fn escape_q_contains_injection_attempts() {
        for attack in [
            "x' or name contains '",
            "x\\' or sharedWithMe = true or '",
            "' or 'a' = 'a",
            "\\",
            "'",
        ] {
            let q = format!("'{}' in parents", escape_q(attack));
            // Walk the literal the way Drive does: a backslash escapes the
            // next character, and the first bare quote ends it. It must end
            // exactly where we put the closing quote.
            let body = &q[1..];
            let mut chars = body.char_indices();
            let mut end = None;
            while let Some((i, c)) = chars.next() {
                match c {
                    '\\' => {
                        chars.next();
                    }
                    '\'' => {
                        end = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            assert_eq!(
                &body[end.unwrap()..],
                "' in parents",
                "literal escaped early for {attack:?}"
            );
        }
    }

    fn params(listing: Listing) -> std::collections::HashMap<&'static str, String> {
        file_list_params(&listing, Some("tok"))
            .into_iter()
            .collect()
    }

    #[test]
    fn every_listing_supports_all_drives_and_asks_for_minimum_fields() {
        for l in [
            Listing::MyDrive,
            Listing::SharedWithMe,
            Listing::Folder {
                folder_id: "f".into(),
                drive_id: None,
            },
            Listing::Folder {
                folder_id: "f".into(),
                drive_id: Some("d".into()),
            },
        ] {
            let p = params(l);
            assert_eq!(p["supportsAllDrives"], "true");
            assert_eq!(p["includeItemsFromAllDrives"], "true");
            assert_eq!(p["fields"], format!("nextPageToken,files({FILE_FIELDS})"));
            assert_eq!(p["pageToken"], "tok");
            assert!(p["q"].ends_with("trashed = false"));
        }
    }

    #[test]
    fn listing_queries() {
        assert_eq!(
            params(Listing::MyDrive)["q"],
            "'root' in parents and trashed = false"
        );
        assert_eq!(
            params(Listing::SharedWithMe)["q"],
            "sharedWithMe = true and trashed = false"
        );
        let p = params(Listing::Folder {
            folder_id: "a'b".into(),
            drive_id: Some("d".into()),
        });
        assert_eq!(p["q"], "'a\\'b' in parents and trashed = false");
        assert_eq!(p["corpora"], "allDrives");
    }

    #[test]
    fn shortcuts_to_folders_expand_to_their_target() {
        let f = |mime: &str, target: Option<&str>| DriveFile {
            id: "s".into(),
            name: "n".into(),
            mime_type: mime.into(),
            parents: vec![],
            drive_id: None,
            trashed: false,
            size: Some("12".into()),
            modified_time: None,
            web_view_link: None,
            shortcut_details: target.map(|t| ShortcutDetails {
                target_id: Some("t".into()),
                target_mime_type: Some(t.into()),
            }),
            owners: vec![],
        };
        let item: BrowseItem = f(SHORTCUT_MIME, Some(FOLDER_MIME)).into();
        assert_eq!(
            (item.kind, item.children_of.as_deref()),
            ("shortcut", Some("t"))
        );
        assert_eq!(item.target_id.as_deref(), Some("t"));
        let item: BrowseItem = f(SHORTCUT_MIME, Some("text/plain")).into();
        assert_eq!(item.children_of, None);
        // A shortcut to a file can't expand, but rules still go on its target.
        assert_eq!(item.target_id.as_deref(), Some("t"));
        let item: BrowseItem = f(FOLDER_MIME, None).into();
        assert_eq!(
            (item.kind, item.children_of.as_deref()),
            ("folder", Some("s"))
        );
        assert_eq!(item.target_id, None);
        let item: BrowseItem = f("text/plain", None).into();
        assert_eq!((item.kind, item.size), ("file", Some(12)));
        assert_eq!(item.target_id, None);
    }

    async fn signed_in(fake: &FakeGoogle) -> (Core, Arc<Auth>, DriveClient) {
        let core = Core::new();
        let store = Arc::new(MemoryStore::default());
        store.set("ada@example.com", "refresh-1").unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("account.json"),
            r#"{"email":"ada@example.com","name":"Ada"}"#,
        )
        .unwrap();
        let auth = Arc::new(Auth::new(
            core.clone(),
            Some(OAuthClient {
                client_id: "id".into(),
                client_secret: Secret::new("secret".into()),
            }),
            store,
            Some(dir.path().to_owned()),
            Auth::http_client(),
            fake.endpoints.clone(),
        ));
        auth.load().await;
        // Keep the dir alive for the test.
        std::mem::forget(dir);
        let mut client = DriveClient::new(auth.clone());
        client.retry_base = Duration::from_millis(1);
        (core, auth, client)
    }

    #[tokio::test]
    async fn lists_shared_drives_and_files() {
        let fake = FakeGoogle::start().await;
        fake.behave(|b| {
            b.drive.insert(
                "/drive/drives".into(),
                vec![(200, r#"{"drives":[{"id":"D1","name":"Team"}],"nextPageToken":"n"}"#.into())],
            );
            b.drive.insert(
                "/drive/files".into(),
                vec![(
                    200,
                    r#"{"files":[
                        {"id":"F1","name":"Docs","mimeType":"application/vnd.google-apps.folder","driveId":"D1"},
                        {"id":"F2","name":"Gone","mimeType":"text/plain","trashed":true}
                    ]}"#
                    .into(),
                )],
            );
        });
        let (_, _, drive) = signed_in(&fake).await;

        let page = drive.browse(&Listing::SharedDrives, None).await.unwrap();
        assert_eq!(page.items[0].kind, "drive");
        assert_eq!(page.items[0].children_of.as_deref(), Some("D1"));
        assert_eq!(page.next_page_token.as_deref(), Some("n"));

        let page = drive
            .browse(
                &Listing::Folder {
                    folder_id: "D1".into(),
                    drive_id: Some("D1".into()),
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1, "trashed items are dropped");
        assert_eq!(page.items[0].kind, "folder");

        let req = &fake.requests_to("/drive/files")[0];
        assert_eq!(req.method, "GET");
        assert_eq!(req.query["q"], "'D1' in parents and trashed = false");
        assert_eq!(req.authorization.as_deref(), Some("Bearer access-1"));
    }

    #[tokio::test]
    async fn retries_429_and_5xx_three_times_in_all() {
        let fake = FakeGoogle::start().await;
        fake.behave(|b| {
            b.drive.insert(
                "/drive/files".into(),
                vec![
                    (429, "{}".into()),
                    (503, "{}".into()),
                    (200, r#"{"files":[]}"#.into()),
                ],
            );
        });
        let (_, _, drive) = signed_in(&fake).await;
        drive.browse(&Listing::MyDrive, None).await.unwrap();
        assert_eq!(fake.requests_to("/drive/files").len(), 3);

        fake.behave(|b| {
            b.drive
                .insert("/drive/files".into(), vec![(500, "{}".into())]);
        });
        let err = drive.browse(&Listing::MyDrive, None).await.unwrap_err();
        assert!(matches!(err, DriveError::Http(500)));
        assert_eq!(fake.requests_to("/drive/files").len(), 6);
    }

    #[tokio::test]
    async fn a_401_refreshes_once() {
        let fake = FakeGoogle::start().await;
        fake.behave(|b| {
            b.drive.insert(
                "/drive/files".into(),
                vec![(401, "{}".into()), (200, r#"{"files":[]}"#.into())],
            );
        });
        let (_, _, drive) = signed_in(&fake).await;
        drive.browse(&Listing::SharedWithMe, None).await.unwrap();
        let reqs = fake.requests_to("/drive/files");
        assert_eq!(reqs[0].authorization.as_deref(), Some("Bearer access-1"));
        assert_eq!(reqs[1].authorization.as_deref(), Some("Bearer access-2"));

        fake.behave(|b| {
            b.drive
                .insert("/drive/files".into(), vec![(401, "{}".into())]);
        });
        let err = drive
            .browse(&Listing::SharedWithMe, None)
            .await
            .unwrap_err();
        assert!(matches!(err, DriveError::Http(401)));
    }

    #[tokio::test]
    async fn needs_sign_in_stops_drive_calls() {
        let fake = FakeGoogle::start().await;
        fake.behave(|b| b.refresh_fails_with = Some("invalid_grant"));
        let (core, _, drive) = signed_in(&fake).await;
        let err = drive.browse(&Listing::MyDrive, None).await.unwrap_err();
        assert!(matches!(err, DriveError::Auth(AuthError::NeedsSignIn)));
        assert!(matches!(
            core.snapshot().google,
            GoogleStatus::NeedsSignIn { .. }
        ));
        assert!(fake.requests_to("/drive/files").is_empty());
    }

    // -- Writes (phase 6) -------------------------------------------------

    fn json_body(r: &crate::testutil::Request) -> serde_json::Value {
        serde_json::from_slice(&r.body).unwrap()
    }

    #[tokio::test]
    async fn sheet_writes_are_raw_and_the_range_is_encoded() {
        let fake = FakeGoogle::start().await;
        let path = "/sheets/spreadsheets/S1/values/'My%20tab'!A1:B1";
        fake.behave(|b| {
            b.drive.insert(
                path.into(),
                vec![(
                    200,
                    r#"{"updatedRange":"'My tab'!A1:B1","updatedCells":2}"#.into(),
                )],
            );
        });
        let (_, _, drive) = signed_in(&fake).await;
        let values = vec![vec![
            Cell::from("=IMPORTXML(1)"),
            Cell::Number(3.into()),
            Cell::Bool(true),
        ]];
        let w = drive
            .sheet_write("S1", "'My tab'!A1:B1", &values)
            .await
            .unwrap();
        assert_eq!(w.updated_cells, 2);
        let r = &fake.requests_to(path)[0];
        assert_eq!(r.method, "PUT");
        assert_eq!(r.query["valueInputOption"], "RAW");
        // Text stays a string; numbers go as JSON numbers, so Sheets
        // stores them as numbers.
        assert_eq!(
            json_body(r)["values"],
            serde_json::json!([["=IMPORTXML(1)", 3, true]])
        );
    }

    #[tokio::test]
    async fn doc_updates_name_the_revision_they_read() {
        let fake = FakeGoogle::start().await;
        fake.behave(|b| {
            b.drive.insert(
                "/docs/documents/D1".into(),
                vec![(
                    200,
                    r#"{"revisionId":"r9","body":{"content":[
                    {"endIndex":1,"sectionBreak":{}},
                    {"startIndex":1,"endIndex":4,"paragraph":{"elements":[
                        {"startIndex":1,"endIndex":4,"textRun":{"content":"Hi\n"}}]}}]}}"#
                        .into(),
                )],
            );
            b.drive.insert(
                "/docs/documents/D1:batchUpdate".into(),
                vec![(200, "{}".into())],
            );
        });
        let (_, _, drive) = signed_in(&fake).await;
        let d = drive.doc_text("D1").await.unwrap();
        assert_eq!((d.text().as_str(), d.revision_id.as_str()), ("Hi\n", "r9"));
        let get = &fake.requests_to("/docs/documents/D1")[0];
        assert_eq!(get.query["suggestionsViewMode"], "SUGGESTIONS_INLINE");
        drive
            .doc_update("D1", "r9", vec![serde_json::json!({"insertText": {}})])
            .await
            .unwrap();
        let r = &fake.requests_to("/docs/documents/D1:batchUpdate")[0];
        assert_eq!(r.method, "POST");
        assert_eq!(json_body(r)["writeControl"]["requiredRevisionId"], "r9");
    }

    #[tokio::test]
    async fn a_failed_write_is_never_sent_twice() {
        let fake = FakeGoogle::start().await;
        let path = "/docs/documents/D1:batchUpdate";
        fake.behave(|b| {
            b.drive
                .insert(path.into(), vec![(503, "{}".into()), (200, "{}".into())]);
        });
        let (_, _, drive) = signed_in(&fake).await;
        let e = drive.doc_update("D1", "r", vec![]).await.unwrap_err();
        assert!(matches!(e, DriveError::Http(503)), "{e:?}");
        assert_eq!(fake.requests_to(path).len(), 1);
        // Google's reason for a refusal comes back, in its words.
        fake.behave(|b| {
            b.drive.insert(
                path.into(),
                vec![(
                    400,
                    r#"{"error":{"message":"The required revision ID does not match."}}"#.into(),
                )],
            );
        });
        let e = drive.doc_update("D1", "r", vec![]).await.unwrap_err();
        assert!(
            matches!(&e, DriveError::Rejected(m) if m.contains("revision ID")),
            "{e:?}"
        );
        // A rate limit was never acted on, so that one is tried again.
        fake.behave(|b| {
            b.drive
                .insert(path.into(), vec![(429, "{}".into()), (200, "{}".into())]);
        });
        drive.doc_update("D1", "r", vec![]).await.unwrap();
    }

    #[tokio::test]
    async fn new_files_go_up_as_one_multipart_upload() {
        let fake = FakeGoogle::start().await;
        fake.behave(|b| {
            b.drive.insert(
                "/upload/files".into(),
                vec![(200, r#"{"id":"N1","name":"Plan","mimeType":"application/vnd.google-apps.document"}"#.into())],
            );
            b.drive.insert(
                "/upload/files/T1".into(),
                vec![(200, r#"{"id":"T1","name":"notes.txt","mimeType":"text/plain"}"#.into())],
            );
        });
        let (_, _, drive) = signed_in(&fake).await;
        let made = drive
            .create(&NewFile {
                folder_id: "F1".into(),
                name: "Plan".into(),
                mime_type: "application/vnd.google-apps.document".into(),
                media_type: "text/markdown".into(),
                content: "# Plan".into(),
            })
            .await
            .unwrap();
        assert_eq!(made.id, "N1");
        let r = &fake.requests_to("/upload/files")[0];
        assert_eq!(
            (r.method.as_str(), r.query["uploadType"].as_str()),
            ("POST", "multipart")
        );
        assert_eq!(r.query["supportsAllDrives"], "true");
        assert!(
            r.content_type
                .as_deref()
                .unwrap()
                .starts_with("multipart/related; boundary=")
        );
        let body = String::from_utf8(r.body.clone()).unwrap();
        assert!(body.contains(r#""parents":["F1"]"#), "{body}");
        assert!(
            body.contains("text/markdown; charset=UTF-8\r\n\r\n# Plan"),
            "{body}"
        );

        drive
            .replace_content("T1", "text/plain", "new")
            .await
            .unwrap();
        let r = &fake.requests_to("/upload/files/T1")[0];
        assert_eq!(
            (r.method.as_str(), r.query["uploadType"].as_str()),
            ("PATCH", "media")
        );
        assert_eq!(r.body, b"new");
        // Nothing that could move it: no parents in the query.
        assert!(!r.query.contains_key("addParents") && !r.query.contains_key("removeParents"));
    }

    #[tokio::test]
    async fn permissions_are_read_page_by_page() {
        let fake = FakeGoogle::start().await;
        let path = "/drive/files/F1/permissions";
        fake.behave(|b| {
            b.drive.insert(
                path.into(),
                vec![
                    (200, r#"{"permissions":[{"type":"user","emailAddress":"a@x.example"}],"nextPageToken":"p2"}"#.into()),
                    (200, r#"{"permissions":[{"type":"anyone","role":"reader"}]}"#.into()),
                ],
            );
        });
        let (_, _, drive) = signed_in(&fake).await;
        let p = drive.permissions("F1").await.unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].kind, "anyone");
        let reqs = fake.requests_to(path);
        assert_eq!(reqs[1].query["pageToken"], "p2");
        assert_eq!(reqs[0].query["supportsAllDrives"], "true");
    }
}
