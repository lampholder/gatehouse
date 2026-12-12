//! An in-memory Jira for the service's tests. It can't run JQL: a search
//! returns whatever the test put in `search_results`, and records the
//! query, so tests check both what was sent and what got through.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Value, json};

use super::{CommentPage, IssuePage, JiraApi, JiraError, JiraFuture, Project, Site};

#[derive(Default)]
pub struct FakeJira {
    pub site: Mutex<Option<Site>>,
    pub projects: Mutex<Vec<Project>>,
    /// Full issues by key, as `GET /issue/{key}?fields=*all&expand=names`.
    pub issues: Mutex<HashMap<String, Value>>,
    pub comments: Mutex<HashMap<String, Vec<Value>>>,
    pub search_results: Mutex<Vec<Value>>,
    pub next_page_token: Mutex<Option<String>>,
    /// Every JQL query sent, in order.
    pub queries: Mutex<Vec<String>>,
    /// The page token sent with each query.
    pub tokens: Mutex<Vec<Option<String>>>,
    /// The search error to return instead, once.
    pub search_error: Mutex<Option<JiraError>>,
    /// Comments posted: (issue key, comment id, text, internal note).
    pub posted: Mutex<Vec<(String, String, String, bool)>>,
    /// What `comment_is_internal` says. Default: true for notes.
    pub internal_says: Mutex<Option<Option<bool>>>,
    /// Comment ids deleted.
    pub deleted: Mutex<Vec<String>>,
    /// Labels added: (issue key, labels).
    pub labelled: Mutex<Vec<(String, Vec<String>)>>,
    /// The write error to return instead, once.
    pub write_error: Mutex<Option<JiraError>>,
}

impl FakeJira {
    pub fn new() -> Self {
        let f = Self::default();
        *f.site.lock().unwrap() = Some(Site {
            cloud_id: "cloud-1".into(),
            url: "https://example.atlassian.net".into(),
            name: "example".into(),
        });
        f
    }

    pub fn project(&self, id: &str, key: &str, type_key: &str) {
        self.projects.lock().unwrap().push(Project {
            id: id.into(),
            key: key.into(),
            name: format!("{key} project"),
            type_key: type_key.into(),
            issue_count: Some(10),
        });
    }

    /// Adds an issue in project `project_id`, with `extra` fields merged in.
    pub fn issue(&self, key: &str, project_id: &str, extra: Value) {
        let project = self
            .projects
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.id == project_id)
            .cloned();
        let mut fields = json!({
            "summary": format!("Summary of {key}"),
            "status": {"name": "To Do"},
            "issuetype": {"name": "Task"},
            "project": {
                "id": project_id,
                "key": project.as_ref().map(|p| p.key.clone()).unwrap_or_default(),
                "name": project.map(|p| p.name).unwrap_or_default()
            },
        });
        if let (Some(f), Some(e)) = (fields.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                f.insert(k.clone(), v.clone());
            }
        }
        let id = format!("{}", 1000 + self.issues.lock().unwrap().len());
        self.issues.lock().unwrap().insert(
            key.into(),
            json!({"id": id, "key": key, "fields": fields, "names": {}}),
        );
    }

    pub fn queries(&self) -> Vec<String> {
        self.queries.lock().unwrap().clone()
    }
}

impl JiraApi for FakeJira {
    fn site(&self) -> Option<Site> {
        self.site.lock().unwrap().clone()
    }

    fn projects(&self) -> JiraFuture<'_, Vec<Project>> {
        let p = self.projects.lock().unwrap().clone();
        Box::pin(async move { Ok(p) })
    }

    fn project<'a>(&'a self, id: &'a str) -> JiraFuture<'a, Project> {
        let p = self
            .projects
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.id == id)
            .cloned();
        Box::pin(async move { p.ok_or(JiraError::NotFound) })
    }

    fn issue<'a>(&'a self, key: &'a str) -> JiraFuture<'a, Value> {
        let i = self.issues.lock().unwrap().get(key).cloned();
        Box::pin(async move { i.ok_or(JiraError::NotFound) })
    }

    fn comments<'a>(
        &'a self,
        key: &'a str,
        start_at: u64,
        max: u64,
    ) -> JiraFuture<'a, CommentPage> {
        let all = self
            .comments
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .unwrap_or_default();
        Box::pin(async move {
            Ok(CommentPage {
                total: all.len() as u64,
                comments: all
                    .into_iter()
                    .skip(start_at as usize)
                    .take(max as usize)
                    .collect(),
                start_at,
            })
        })
    }

    fn search<'a>(
        &'a self,
        jql: &'a str,
        max: u32,
        next_page_token: Option<&'a str>,
        _fields: &'a [&'a str],
    ) -> JiraFuture<'a, IssuePage> {
        self.queries.lock().unwrap().push(jql.to_owned());
        self.tokens
            .lock()
            .unwrap()
            .push(next_page_token.map(str::to_owned));
        let err = self.search_error.lock().unwrap().take();
        let issues: Vec<Value> = self
            .search_results
            .lock()
            .unwrap()
            .iter()
            .take(max as usize)
            .cloned()
            .collect();
        let next = self.next_page_token.lock().unwrap().clone();
        Box::pin(async move {
            if let Some(e) = err {
                return Err(e);
            }
            Ok(IssuePage {
                issues,
                next_page_token: next,
            })
        })
    }

    fn add_comment<'a>(&'a self, key: &'a str, body: Value) -> JiraFuture<'a, String> {
        let r = self.post(key, super::adf::to_text(&body), false);
        Box::pin(async move { r })
    }

    fn add_internal_note<'a>(&'a self, key: &'a str, text: &'a str) -> JiraFuture<'a, String> {
        let r = self.post(key, text.to_owned(), true);
        Box::pin(async move { r })
    }

    fn comment_is_internal<'a>(
        &'a self,
        _key: &'a str,
        id: &'a str,
    ) -> JiraFuture<'a, Option<bool>> {
        let says = *self.internal_says.lock().unwrap();
        let note = self
            .posted
            .lock()
            .unwrap()
            .iter()
            .any(|(_, c, _, internal)| c == id && *internal);
        Box::pin(async move { Ok(says.unwrap_or(Some(note))) })
    }

    fn delete_comment<'a>(&'a self, _key: &'a str, id: &'a str) -> JiraFuture<'a, ()> {
        self.deleted.lock().unwrap().push(id.to_owned());
        Box::pin(async move { Ok(()) })
    }

    fn add_labels<'a>(&'a self, key: &'a str, labels: &'a [String]) -> JiraFuture<'a, ()> {
        let err = self.write_error.lock().unwrap().take();
        if err.is_none() {
            self.labelled
                .lock()
                .unwrap()
                .push((key.to_owned(), labels.to_vec()));
        }
        Box::pin(async move { err.map_or(Ok(()), Err) })
    }
}

impl FakeJira {
    fn post(&self, key: &str, text: String, internal: bool) -> Result<String, JiraError> {
        if let Some(e) = self.write_error.lock().unwrap().take() {
            return Err(e);
        }
        let mut posted = self.posted.lock().unwrap();
        let id = (10_000 + posted.len()).to_string();
        posted.push((key.to_owned(), id.clone(), text, internal));
        Ok(id)
    }
}
