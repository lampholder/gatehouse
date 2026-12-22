//! Jira Cloud as the user (Jira handoff 3 and 4): sign-in, the REST client,
//! and the pieces the Jira service builds on.
//!
//! Every call goes to `https://api.atlassian.com/ex/jira/{cloudId}/rest/api/3/…`
//! for the one site the user signed in to. Nothing here decides what Claude
//! may see; that's `gate::jira`.

pub mod adf;
pub mod auth;
pub mod compose;
pub mod jql;
pub mod outsiders;

#[cfg(test)]
pub mod fake;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use auth::{JiraAuth, JiraAuthError};

pub type JiraFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, JiraError>> + Send + 'a>>;

/// The Atlassian site Gatehouse is signed in to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    pub cloud_id: String,
    /// `https://example.atlassian.net`
    pub url: String,
    pub name: String,
}

/// A Jira project, as the project browser and `jira_list_projects` show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Numeric, and permanent: profiles store this.
    pub id: String,
    /// Can be renamed; for display.
    pub key: String,
    pub name: String,
    /// `software`, `service_desk`, `business`…
    pub type_key: String,
    pub issue_count: Option<u64>,
}

/// One page of search results: raw issues, with the fields asked for.
#[derive(Debug, Clone, Default)]
pub struct IssuePage {
    pub issues: Vec<Value>,
    pub next_page_token: Option<String>,
}

/// One page of an issue's comments, oldest first.
#[derive(Debug, Clone, Default)]
pub struct CommentPage {
    pub comments: Vec<Value>,
    pub start_at: u64,
    pub total: u64,
}

/// An issue type a project can create (`createmeta`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueType {
    pub id: String,
    pub name: String,
    pub subtask: bool,
    /// 1 for epics and other types that can be parents, 0 for standard
    /// types, -1 for sub-tasks.
    pub hierarchy_level: i64,
}

/// A kind of issue link: "Blocks", with "blocks" and "is blocked by".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkType {
    pub id: String,
    pub name: String,
    pub inward: String,
    pub outward: String,
}

/// Someone in Jira: a colleague Claude may assign or mention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub account_id: String,
    pub name: String,
}

/// A new issue's id and key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    pub id: String,
    pub key: String,
}

#[derive(Debug, thiserror::Error)]
pub enum JiraError {
    #[error(transparent)]
    Auth(#[from] JiraAuthError),
    /// 404: it doesn't exist, or the user can't see it.
    #[error("Not found in Jira.")]
    NotFound,
    #[error("Jira returned HTTP {0}.")]
    Http(u16),
    #[error("Couldn't reach Jira: {0}")]
    Network(String),
    /// Jira refused the request and said why (a 400): a bad JQL query.
    #[error("{0}")]
    Rejected(String),
}

impl JiraError {
    fn network(e: reqwest::Error) -> Self {
        Self::Network(e.without_url().to_string())
    }
}

/// What Gatehouse asks Jira. A trait so the service can be tested against a
/// fake Jira.
pub trait JiraApi: Send + Sync {
    /// The site this talks to, if signed in.
    fn site(&self) -> Option<Site>;
    /// Every project the user can browse.
    fn projects(&self) -> JiraFuture<'_, Vec<Project>>;
    /// One project, by id: its current key and type.
    fn project<'a>(&'a self, id: &'a str) -> JiraFuture<'a, Project>;
    /// An issue with every field, and `names` for the custom fields.
    fn issue<'a>(&'a self, key: &'a str) -> JiraFuture<'a, Value>;
    fn comments<'a>(&'a self, key: &'a str, start_at: u64, max: u64)
    -> JiraFuture<'a, CommentPage>;
    /// `POST /search/jql` with an explicit field list.
    fn search<'a>(
        &'a self,
        jql: &'a str,
        max: u32,
        next_page_token: Option<&'a str>,
        fields: &'a [&'a str],
    ) -> JiraFuture<'a, IssuePage>;

    // Writes (Jira handoff 4.4, rework handoff 4.2). Each is sent once:
    // never retried after Jira may have acted on it.

    /// A normal comment, as ADF. Returns the new comment's id.
    fn add_comment<'a>(&'a self, key: &'a str, body: Value) -> JiraFuture<'a, String>;
    /// A service desk internal note (agents only), through the service
    /// desk API with `public: false`. Returns the new comment's id.
    fn add_internal_note<'a>(&'a self, key: &'a str, text: &'a str) -> JiraFuture<'a, String>;
    /// Whether a comment is internal, from its `sd.public.comment`
    /// property. `None` if the property isn't there.
    fn comment_is_internal<'a>(&'a self, key: &'a str, id: &'a str)
    -> JiraFuture<'a, Option<bool>>;
    /// Only ever used to take back a note that came out public.
    fn delete_comment<'a>(&'a self, key: &'a str, id: &'a str) -> JiraFuture<'a, ()>;
    /// Adds labels with the `add` operation: existing labels stay.
    fn add_labels<'a>(&'a self, key: &'a str, labels: &'a [String]) -> JiraFuture<'a, ()>;

    // Jira write handoff 3 and 4.

    /// One comment, as stored: for the check after posting.
    fn comment<'a>(&'a self, key: &'a str, id: &'a str) -> JiraFuture<'a, Value>;
    /// The issue types a project can create.
    fn issue_types<'a>(&'a self, project_id: &'a str) -> JiraFuture<'a, Vec<IssueType>>;
    /// `POST /issue` with exactly `body`.
    fn create_issue<'a>(&'a self, body: &'a Value) -> JiraFuture<'a, Created>;
    fn link_types(&self) -> JiraFuture<'_, Vec<LinkType>>;
    /// Links `from` to `to` so that `from` <outward> `to`, such as "PROD-9
    /// blocks PROD-4".
    fn link<'a>(&'a self, type_id: &'a str, from: &'a str, to: &'a str) -> JiraFuture<'a, ()>;
    /// Sets an issue's assignee: only ever to a colleague.
    fn assign<'a>(&'a self, key: &'a str, account_id: &'a str) -> JiraFuture<'a, ()>;
    /// A group's active members, by group id. At most 1,000.
    fn group_members<'a>(&'a self, group_id: &'a str) -> JiraFuture<'a, Vec<Person>>;
    /// Groups whose name contains `query`: (id, name), for choosing one.
    fn find_groups<'a>(&'a self, query: &'a str) -> JiraFuture<'a, Vec<(String, String)>>;
}

/// Where Atlassian is. Tests point these at a fake.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    /// `https://api.atlassian.com`
    pub api: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            authorize: "https://auth.atlassian.com/authorize".into(),
            token: "https://auth.atlassian.com/oauth/token".into(),
            api: "https://api.atlassian.com".into(),
        }
    }
}

const MAX_ATTEMPTS: u32 = 3;

/// The real Jira, through [`JiraAuth`].
pub struct JiraClient {
    auth: Arc<JiraAuth>,
    retry_base: Duration,
}

impl JiraClient {
    pub fn new(auth: Arc<JiraAuth>) -> Self {
        Self {
            auth,
            retry_base: Duration::from_millis(500),
        }
    }

    fn base(&self) -> Result<String, JiraError> {
        let site = self
            .auth
            .site()
            .ok_or(JiraError::Auth(JiraAuthError::SignedOut))?;
        Ok(format!(
            "{}/ex/jira/{}/rest/api/3",
            self.auth.endpoints().api,
            site.cloud_id
        ))
    }

    /// `base` + path segments, each percent-encoded.
    fn url(&self, segments: &[&str]) -> Result<String, JiraError> {
        let mut url =
            url::Url::parse(&self.base()?).map_err(|e| JiraError::Network(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|_| JiraError::Network("bad base URL".into()))?
            .extend(segments);
        Ok(url.to_string())
    }

    /// The service desk API's base, beside `rest/api/3`.
    fn sd_url(&self, segments: &[&str]) -> Result<String, JiraError> {
        let base = self.base()?.replace("/rest/api/3", "/rest/servicedeskapi");
        let mut url = url::Url::parse(&base).map_err(|e| JiraError::Network(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|_| JiraError::Network("bad base URL".into()))?
            .extend(segments);
        Ok(url.to_string())
    }

    /// A call with the access token. A 401 refreshes the token once; 429
    /// and 5xx are retried with backoff, three attempts in all. Only reads
    /// come through here; writes go through [`Self::write`].
    async fn request(
        &self,
        method: reqwest::Method,
        url: &str,
        params: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<reqwest::Response, JiraError> {
        self.send(method, url, params, body, true).await
    }

    /// A write: retried only when Jira can't have acted on it (a 401
    /// before refreshing the token, or a 429), never after a lost
    /// connection or a server error.
    async fn write(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Option<&Value>,
    ) -> Result<reqwest::Response, JiraError> {
        self.send(method, url, &[], body, false).await
    }

    async fn send(
        &self,
        method: reqwest::Method,
        url: &str,
        params: &[(&str, String)],
        body: Option<&Value>,
        idempotent: bool,
    ) -> Result<reqwest::Response, JiraError> {
        let mut refreshed = false;
        let mut attempt = 0;
        loop {
            attempt += 1;
            let token = self.auth.access_token().await?;
            let mut req = self
                .auth
                .http()
                .request(method.clone(), url)
                .bearer_auth(token.expose())
                .header("Accept", "application/json")
                .query(params);
            if let Some(b) = body {
                req = req.json(b);
            }
            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) if idempotent && attempt < MAX_ATTEMPTS => {
                    tracing::info!(attempt, "Jira call failed to connect; retrying");
                    let _ = e;
                    self.backoff(attempt).await;
                    continue;
                }
                Err(e) => return Err(JiraError::network(e)),
            };
            let status = resp.status().as_u16();
            match status {
                200..=299 => return Ok(resp),
                401 if !refreshed => {
                    refreshed = true;
                    attempt -= 1;
                    self.auth.invalidate_access_token().await;
                }
                404 => return Err(JiraError::NotFound),
                400 => return Err(JiraError::Rejected(jira_message(resp).await)),
                429 if attempt < MAX_ATTEMPTS => {
                    tracing::info!(status, attempt, "Jira call rate-limited; retrying");
                    self.backoff(attempt).await;
                }
                500..=599 if idempotent && attempt < MAX_ATTEMPTS => {
                    tracing::info!(status, attempt, "Jira call failed; retrying");
                    self.backoff(attempt).await;
                }
                _ => {
                    tracing::info!(status, "Jira call failed");
                    return Err(JiraError::Http(status));
                }
            }
        }
    }

    async fn get_json(&self, url: &str, params: &[(&str, String)]) -> Result<Value, JiraError> {
        self.request(reqwest::Method::GET, url, params, None)
            .await?
            .json()
            .await
            .map_err(JiraError::network)
    }

    async fn backoff(&self, attempt: u32) {
        let mut b = [0u8; 2];
        let _ = getrandom::fill(&mut b);
        let jitter = self
            .retry_base
            .mul_f64(f64::from(u16::from_le_bytes(b)) / 65535.0);
        tokio::time::sleep(self.retry_base * 2u32.pow(attempt - 1) + jitter).await;
    }

    async fn projects_impl(&self) -> Result<Vec<Project>, JiraError> {
        let url = self.url(&["project", "search"])?;
        let mut out = Vec::new();
        let mut start = 0u64;
        // At most 20 pages of 50.
        for _ in 0..20 {
            let page = self
                .get_json(
                    &url,
                    &[
                        ("startAt", start.to_string()),
                        ("maxResults", "50".into()),
                        ("expand", "insight".into()),
                        ("orderBy", "name".into()),
                    ],
                )
                .await?;
            let values = page["values"].as_array().cloned().unwrap_or_default();
            out.extend(values.iter().filter_map(project_of));
            if page["isLast"].as_bool().unwrap_or(true) || values.is_empty() {
                break;
            }
            start += values.len() as u64;
        }
        Ok(out)
    }
}

/// A new comment's id, from what Jira returned.
fn comment_id(v: &Value) -> Result<String, JiraError> {
    match &v["id"] {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(JiraError::Network(
            "Jira didn't say which comment it made.".into(),
        )),
    }
}

/// Jira's own words about a 400: `errorMessages` and `errors`.
async fn jira_message(resp: reqwest::Response) -> String {
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    let mut parts: Vec<String> = v["errorMessages"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if let Some(errors) = v["errors"].as_object() {
        parts.extend(
            errors
                .values()
                .filter_map(|m| m.as_str().map(str::to_owned)),
        );
    }
    if parts.is_empty() {
        "Jira refused the request.".to_owned()
    } else {
        parts.join(" ")
    }
}

fn issue_type_of(t: &Value) -> Option<IssueType> {
    Some(IssueType {
        id: t["id"].as_str()?.to_owned(),
        name: t["name"].as_str()?.to_owned(),
        subtask: t["subtask"].as_bool().unwrap_or(false),
        hierarchy_level: t["hierarchyLevel"].as_i64().unwrap_or(0),
    })
}

/// A project from Jira's JSON.
pub fn project_of(v: &Value) -> Option<Project> {
    Some(Project {
        id: v["id"].as_str()?.to_owned(),
        key: v["key"].as_str()?.to_owned(),
        name: v["name"].as_str().unwrap_or_default().to_owned(),
        type_key: v["projectTypeKey"].as_str().unwrap_or_default().to_owned(),
        issue_count: v["insight"]["totalIssueCount"].as_u64(),
    })
}

/// An issue key (`PROD-12`) or numeric id: nothing else goes into a URL.
pub fn valid_key(s: &str) -> bool {
    if !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let Some((project, n)) = s.rsplit_once('-') else {
        return false;
    };
    s.len() <= 60
        && project
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && project
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !n.is_empty()
        && n.len() <= 12
        && n.bytes().all(|b| b.is_ascii_digit())
}

impl JiraApi for JiraClient {
    fn site(&self) -> Option<Site> {
        self.auth.site()
    }

    fn projects(&self) -> JiraFuture<'_, Vec<Project>> {
        Box::pin(self.projects_impl())
    }

    fn project<'a>(&'a self, id: &'a str) -> JiraFuture<'a, Project> {
        Box::pin(async move {
            if !id.bytes().all(|b| b.is_ascii_digit()) || id.is_empty() {
                return Err(JiraError::NotFound);
            }
            let v = self.get_json(&self.url(&["project", id])?, &[]).await?;
            project_of(&v).ok_or(JiraError::NotFound)
        })
    }

    fn issue<'a>(&'a self, key: &'a str) -> JiraFuture<'a, Value> {
        Box::pin(async move {
            if !valid_key(key) {
                return Err(JiraError::NotFound);
            }
            self.get_json(
                &self.url(&["issue", key])?,
                &[("fields", "*all".into()), ("expand", "names".into())],
            )
            .await
        })
    }

    fn comments<'a>(
        &'a self,
        key: &'a str,
        start_at: u64,
        max: u64,
    ) -> JiraFuture<'a, CommentPage> {
        Box::pin(async move {
            if !valid_key(key) {
                return Err(JiraError::NotFound);
            }
            let v = self
                .get_json(
                    &self.url(&["issue", key, "comment"])?,
                    &[
                        ("startAt", start_at.to_string()),
                        ("maxResults", max.to_string()),
                        ("orderBy", "created".into()),
                    ],
                )
                .await?;
            Ok(CommentPage {
                comments: v["comments"].as_array().cloned().unwrap_or_default(),
                start_at: v["startAt"].as_u64().unwrap_or(start_at),
                total: v["total"].as_u64().unwrap_or(0),
            })
        })
    }

    fn search<'a>(
        &'a self,
        jql: &'a str,
        max: u32,
        next_page_token: Option<&'a str>,
        fields: &'a [&'a str],
    ) -> JiraFuture<'a, IssuePage> {
        Box::pin(async move {
            let mut body = json!({
                "jql": jql,
                "maxResults": max,
                "fields": fields,
            });
            if let Some(t) = next_page_token {
                body["nextPageToken"] = json!(t);
            }
            let v: Value = self
                .request(
                    reqwest::Method::POST,
                    &self.url(&["search", "jql"])?,
                    &[],
                    Some(&body),
                )
                .await?
                .json()
                .await
                .map_err(JiraError::network)?;
            Ok(IssuePage {
                issues: v["issues"].as_array().cloned().unwrap_or_default(),
                next_page_token: v["nextPageToken"].as_str().map(str::to_owned),
            })
        })
    }

    fn add_comment<'a>(&'a self, key: &'a str, body: Value) -> JiraFuture<'a, String> {
        Box::pin(async move {
            let url = self.url(&["issue", key, "comment"])?;
            let v: Value = self
                .write(reqwest::Method::POST, &url, Some(&json!({ "body": body })))
                .await?
                .json()
                .await
                .map_err(JiraError::network)?;
            comment_id(&v)
        })
    }

    fn add_internal_note<'a>(&'a self, key: &'a str, text: &'a str) -> JiraFuture<'a, String> {
        Box::pin(async move {
            let url = self.sd_url(&["request", key, "comment"])?;
            let v: Value = self
                .write(
                    reqwest::Method::POST,
                    &url,
                    Some(&json!({ "body": text, "public": false })),
                )
                .await?
                .json()
                .await
                .map_err(JiraError::network)?;
            comment_id(&v)
        })
    }

    fn comment_is_internal<'a>(
        &'a self,
        key: &'a str,
        id: &'a str,
    ) -> JiraFuture<'a, Option<bool>> {
        Box::pin(async move {
            let url = self.url(&[
                "issue",
                key,
                "comment",
                id,
                "properties",
                "sd.public.comment",
            ])?;
            match self.get_json(&url, &[]).await {
                Ok(v) => Ok(v["value"]["internal"].as_bool()),
                Err(JiraError::NotFound) => Ok(None),
                Err(e) => Err(e),
            }
        })
    }

    fn delete_comment<'a>(&'a self, key: &'a str, id: &'a str) -> JiraFuture<'a, ()> {
        Box::pin(async move {
            let url = self.url(&["issue", key, "comment", id])?;
            // Deleting twice is harmless, so this one may retry.
            self.request(reqwest::Method::DELETE, &url, &[], None)
                .await?;
            Ok(())
        })
    }

    fn add_labels<'a>(&'a self, key: &'a str, labels: &'a [String]) -> JiraFuture<'a, ()> {
        Box::pin(async move {
            let url = self.url(&["issue", key])?;
            let ops: Vec<Value> = labels.iter().map(|l| json!({ "add": l })).collect();
            self.write(
                reqwest::Method::PUT,
                &url,
                Some(&json!({ "update": { "labels": ops } })),
            )
            .await?;
            Ok(())
        })
    }

    fn comment<'a>(&'a self, key: &'a str, id: &'a str) -> JiraFuture<'a, Value> {
        Box::pin(async move {
            if !valid_key(key) || id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                return Err(JiraError::NotFound);
            }
            self.get_json(&self.url(&["issue", key, "comment", id])?, &[])
                .await
        })
    }

    fn issue_types<'a>(&'a self, project_id: &'a str) -> JiraFuture<'a, Vec<IssueType>> {
        Box::pin(async move {
            if project_id.is_empty() || !project_id.bytes().all(|b| b.is_ascii_digit()) {
                return Err(JiraError::NotFound);
            }
            let v = self
                .get_json(
                    &self.url(&["issue", "createmeta", project_id, "issuetypes"])?,
                    &[("maxResults", "100".into())],
                )
                .await?;
            // `issueTypes` today; `values` in older answers.
            let list = v["issueTypes"]
                .as_array()
                .or_else(|| v["values"].as_array())
                .cloned()
                .unwrap_or_default();
            Ok(list.iter().filter_map(issue_type_of).collect())
        })
    }

    fn create_issue<'a>(&'a self, body: &'a Value) -> JiraFuture<'a, Created> {
        Box::pin(async move {
            let v: Value = self
                .write(reqwest::Method::POST, &self.url(&["issue"])?, Some(body))
                .await?
                .json()
                .await
                .map_err(JiraError::network)?;
            match (v["id"].as_str(), v["key"].as_str()) {
                (Some(id), Some(key)) => Ok(Created {
                    id: id.to_owned(),
                    key: key.to_owned(),
                }),
                _ => Err(JiraError::Rejected(
                    "Jira didn't say which issue it created.".into(),
                )),
            }
        })
    }

    fn link_types(&self) -> JiraFuture<'_, Vec<LinkType>> {
        Box::pin(async move {
            let v = self.get_json(&self.url(&["issueLinkType"])?, &[]).await?;
            Ok(v["issueLinkTypes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| {
                    Some(LinkType {
                        id: t["id"].as_str()?.to_owned(),
                        name: t["name"].as_str()?.to_owned(),
                        inward: t["inward"].as_str().unwrap_or_default().to_owned(),
                        outward: t["outward"].as_str().unwrap_or_default().to_owned(),
                    })
                })
                .collect())
        })
    }

    fn link<'a>(&'a self, type_id: &'a str, from: &'a str, to: &'a str) -> JiraFuture<'a, ()> {
        Box::pin(async move {
            // Jira's naming runs backwards: the issue that "blocks" is the
            // inward one in this call.
            let body = json!({
                "type": { "id": type_id },
                "inwardIssue": { "key": from },
                "outwardIssue": { "key": to },
            });
            self.write(
                reqwest::Method::POST,
                &self.url(&["issueLink"])?,
                Some(&body),
            )
            .await?;
            Ok(())
        })
    }

    fn assign<'a>(&'a self, key: &'a str, account_id: &'a str) -> JiraFuture<'a, ()> {
        Box::pin(async move {
            if !valid_key(key) {
                return Err(JiraError::NotFound);
            }
            self.write(
                reqwest::Method::PUT,
                &self.url(&["issue", key, "assignee"])?,
                Some(&json!({ "accountId": account_id })),
            )
            .await?;
            Ok(())
        })
    }

    fn group_members<'a>(&'a self, group_id: &'a str) -> JiraFuture<'a, Vec<Person>> {
        Box::pin(async move {
            let mut out = Vec::new();
            let mut start = 0u64;
            loop {
                let v = self
                    .get_json(
                        &self.url(&["group", "member"])?,
                        &[
                            ("groupId", group_id.to_owned()),
                            ("includeInactiveUsers", "false".into()),
                            ("startAt", start.to_string()),
                            ("maxResults", "50".into()),
                        ],
                    )
                    .await?;
                let page = v["values"].as_array().cloned().unwrap_or_default();
                for u in &page {
                    // People only: not apps, and not customers.
                    if u["accountType"].as_str().is_some_and(|t| t != "atlassian") {
                        continue;
                    }
                    if let (Some(id), Some(name)) =
                        (u["accountId"].as_str(), u["displayName"].as_str())
                    {
                        out.push(Person {
                            account_id: id.to_owned(),
                            name: name.to_owned(),
                        });
                    }
                }
                start += page.len() as u64;
                if page.is_empty() || v["isLast"].as_bool() != Some(false) || out.len() >= 1000 {
                    break;
                }
            }
            out.truncate(1000);
            Ok(out)
        })
    }

    fn find_groups<'a>(&'a self, query: &'a str) -> JiraFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            let v = self
                .get_json(
                    &self.url(&["groups", "picker"])?,
                    &[("query", query.to_owned()), ("maxResults", "20".into())],
                )
                .await?;
            Ok(v["groups"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|g| {
                    Some((
                        g["groupId"].as_str()?.to_owned(),
                        g["name"].as_str()?.to_owned(),
                    ))
                })
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_ids_are_checked() {
        for ok in ["PROD-12", "A1_B-1", "10042", "x-1"] {
            assert!(valid_key(ok), "{ok}");
        }
        for bad in [
            "",
            "PROD",
            "PROD-",
            "-1",
            "1A-2",
            "PROD-1/../x",
            "PROD-1?a",
            "PR OD-1",
            "PROD-1x",
        ] {
            assert!(!valid_key(bad), "{bad}");
        }
    }
}
