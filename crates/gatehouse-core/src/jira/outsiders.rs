//! Whether outsiders write in a Jira project (Jira handoff 5). A fact about
//! the project, not about any profile, so it's kept once per project in
//! `jira-projects.json`, keyed by site and project id.
//!
//! A project counts as "outsiders write here" if any of these hold:
//!
//! - **Detected:** it's a Jira Service Management project. Can't be undone.
//! - **Sampled:** among the reporters and creators of its 50 most recently
//!   updated issues, and the comment authors on the 20 newest of those, at
//!   least one is a customer or an integration. Sampled at most once a day,
//!   and sticky: a later clean sample never clears it, so a rating never
//!   drops by itself. Guests and partners with ordinary Atlassian accounts
//!   look like colleagues here; that's what the manual mark is for.
//! - **Marked:** the user said so. Only the user can undo it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{JiraApi, JiraError};

pub const FILE_NAME: &str = "jira-projects.json";
/// Issues looked at per sample.
pub const SAMPLE_ISSUES: u32 = 50;
/// Of those, the newest whose comments are looked at too.
pub const SAMPLE_COMMENTED: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectFlags {
    /// A Jira Service Management project.
    #[serde(default)]
    pub service_desk: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<Sample>,
    /// Marked by the user.
    #[serde(default)]
    pub marked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    pub outsiders: bool,
    /// "Integrations wrote 9 of the last 50 issues".
    pub reason: String,
    pub at: DateTime<Utc>,
}

impl ProjectFlags {
    pub fn outsiders(&self) -> bool {
        self.service_desk || self.marked || self.sample.as_ref().is_some_and(|s| s.outsiders)
    }

    /// Why, in words, for the edit screen. `None` for colleagues only.
    pub fn reasons(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.service_desk {
            out.push("Service desk: customers raise issues here".to_owned());
        }
        if let Some(s) = self.sample.as_ref().filter(|s| s.outsiders) {
            out.push(s.reason.clone());
        }
        if self.marked {
            out.push("Marked by you".to_owned());
        }
        out
    }
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    sites: BTreeMap<String, BTreeMap<String, ProjectFlags>>,
}

pub struct OutsiderStore {
    path: Option<PathBuf>,
    file: Mutex<File>,
}

impl OutsiderStore {
    /// Reads the file in `dir`; missing or unreadable means nothing known
    /// yet (every project is sampled again).
    pub fn load(dir: Option<&Path>) -> Self {
        let path = dir.map(|d| d.join(FILE_NAME));
        let file = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| {
                serde_json::from_slice(&b)
                    .inspect_err(|e| tracing::warn!(error = %e, "{FILE_NAME} unreadable"))
                    .ok()
            })
            .unwrap_or_default();
        Self {
            path,
            file: Mutex::new(file),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, File> {
        self.file.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self, cloud_id: &str, project_id: &str) -> Option<ProjectFlags> {
        self.lock()
            .sites
            .get(cloud_id)
            .and_then(|s| s.get(project_id))
            .cloned()
    }

    /// Changes one project's flags and saves. Returns the new flags.
    pub async fn update(
        &self,
        cloud_id: &str,
        project_id: &str,
        f: impl FnOnce(&mut ProjectFlags),
    ) -> std::io::Result<ProjectFlags> {
        let (flags, json) = {
            let mut file = self.lock();
            let flags = file
                .sites
                .entry(cloud_id.to_owned())
                .or_default()
                .entry(project_id.to_owned())
                .or_default();
            f(flags);
            let flags = flags.clone();
            (
                flags,
                serde_json::to_vec_pretty(&*file).map_err(std::io::Error::other)?,
            )
        };
        if let Some(p) = &self.path {
            crate::fsutil::write_atomic(p, &json).await?;
        }
        Ok(flags)
    }
}

/// Who wrote it: `customer`, `app` or anyone else.
fn kind(user: &Value) -> Option<&str> {
    user["accountType"].as_str()
}

/// Looks at a project's recent authors.
pub async fn sample(
    api: &dyn JiraApi,
    project_id: &str,
    now: DateTime<Utc>,
) -> Result<Sample, JiraError> {
    if project_id.is_empty() || !project_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(JiraError::NotFound);
    }
    let jql = format!("project = {project_id} ORDER BY updated DESC");
    let page = api
        .search(
            &jql,
            SAMPLE_ISSUES,
            None,
            &["reporter", "creator", "comment"],
        )
        .await?;
    let n = page.issues.len();
    let (mut customers, mut apps) = (0usize, 0usize);
    for (i, issue) in page.issues.iter().enumerate() {
        let f = &issue["fields"];
        let mut kinds: Vec<&str> = [kind(&f["reporter"]), kind(&f["creator"])]
            .into_iter()
            .flatten()
            .collect();
        if i < SAMPLE_COMMENTED
            && let Some(cs) = f["comment"]["comments"].as_array()
        {
            kinds.extend(cs.iter().filter_map(|c| kind(&c["author"])));
        }
        // Count each issue once per kind.
        if kinds.contains(&"customer") {
            customers += 1;
        }
        if kinds.contains(&"app") {
            apps += 1;
        }
    }
    let reason = match (customers, apps) {
        (0, 0) if n == 0 => "No issues yet".to_owned(),
        (0, 0) => format!("No customer or integration authors in the last {n} issues"),
        (c, 0) => format!("Customers wrote in {c} of the last {n} issues"),
        (0, a) => format!("Integrations wrote in {a} of the last {n} issues"),
        (c, a) => format!("Customers wrote in {c} and integrations in {a} of the last {n} issues"),
    };
    Ok(Sample {
        outsiders: customers + apps > 0,
        reason,
        at: now,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::jira::fake::FakeJira;

    fn issue(reporter: &str, creator: &str, commenters: &[&str]) -> Value {
        let who = |k: &str| json!({"accountType": k, "displayName": "x"});
        json!({"id": "1", "key": "P-1", "fields": {
            "reporter": who(reporter),
            "creator": who(creator),
            "comment": {"comments": commenters.iter().map(|k| json!({"author": who(k)})).collect::<Vec<_>>()}
        }})
    }

    #[tokio::test]
    async fn samples_count_customers_and_integrations() {
        let jira = FakeJira::new();
        let now = Utc::now();
        *jira.search_results.lock().unwrap() =
            vec![issue("atlassian", "atlassian", &["atlassian"]); 10];
        let s = sample(&jira, "10001", now).await.unwrap();
        assert!(!s.outsiders);
        assert_eq!(
            s.reason,
            "No customer or integration authors in the last 10 issues"
        );
        assert_eq!(jira.queries(), ["project = 10001 ORDER BY updated DESC"]);

        let mut issues = vec![issue("atlassian", "atlassian", &[]); 30];
        issues[3] = issue("atlassian", "app", &[]);
        issues[4] = issue("customer", "customer", &["app"]);
        *jira.search_results.lock().unwrap() = issues;
        let s = sample(&jira, "10001", now).await.unwrap();
        assert!(s.outsiders);
        assert_eq!(
            s.reason,
            "Customers wrote in 1 and integrations in 2 of the last 30 issues"
        );

        // Comments count only on the 20 newest issues.
        let mut issues = vec![issue("atlassian", "atlassian", &[]); 30];
        issues[25] = issue("atlassian", "atlassian", &["customer"]);
        *jira.search_results.lock().unwrap() = issues;
        assert!(!sample(&jira, "10001", now).await.unwrap().outsiders);

        assert!(sample(&jira, "1 OR 1", now).await.is_err());
    }

    #[tokio::test]
    async fn flags_are_kept_per_site_and_project() {
        let dir = tempfile::tempdir().unwrap();
        let store = OutsiderStore::load(Some(dir.path()));
        assert_eq!(store.get("c", "1"), None);
        store.update("c", "1", |f| f.marked = true).await.unwrap();
        let again = OutsiderStore::load(Some(dir.path()));
        let f = again.get("c", "1").unwrap();
        assert!(f.outsiders());
        assert_eq!(f.reasons(), ["Marked by you"]);
        assert_eq!(again.get("other", "1"), None);
        // Detected can't be outweighed by a clean sample.
        let f = again
            .update("c", "2", |f| {
                f.service_desk = true;
                f.sample = Some(Sample {
                    outsiders: false,
                    reason: "clean".into(),
                    at: Utc::now(),
                });
            })
            .await
            .unwrap();
        assert!(f.outsiders());
    }
}
