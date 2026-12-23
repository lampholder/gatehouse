//! An in-memory Jira for the service's tests. It can't run JQL: a search
//! returns whatever the test put in `search_results`, and records the
//! query, so tests check both what was sent and what got through.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Value, json};

use super::{
    CommentPage, Created, IssuePage, IssueType, JiraApi, JiraError, JiraFuture, LinkType, Person,
    Project, Site,
};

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
    /// Comment bodies as posted, by comment id: what `comment` returns.
    pub bodies: Mutex<HashMap<String, Value>>,
    /// Issue types by project id. Default: Task, Bug, Epic and Sub-task.
    pub types: Mutex<HashMap<String, Vec<IssueType>>>,
    /// Bodies sent to `POST /issue`, in order.
    pub created: Mutex<Vec<Value>>,
    /// Links made: (type id, from, to).
    pub links: Mutex<Vec<(String, String, String)>>,
    /// The link error to return instead, once.
    pub link_error: Mutex<Option<JiraError>>,
    /// Assignments: (issue key, account id).
    pub assigned: Mutex<Vec<(String, String)>>,
    /// Members by group id.
    pub groups: Mutex<HashMap<String, Vec<Person>>>,
    /// Calls to `group_members`.
    pub member_lookups: Mutex<u32>,
    /// Rewrites what Jira "stores", to test the check after writing.
    #[allow(clippy::type_complexity)]
    pub tamper: Mutex<Option<Box<dyn Fn(&mut Value) + Send>>>,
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

    /// A colleague group.
    pub fn group(&self, id: &str, people: &[(&str, &str)]) {
        self.groups.lock().unwrap().insert(
            id.into(),
            people
                .iter()
                .map(|(a, n)| Person {
                    account_id: a.to_string(),
                    name: n.to_string(),
                })
                .collect(),
        );
    }

    fn stored(&self, mut v: Value) -> Value {
        if let Some(t) = &*self.tamper.lock().unwrap() {
            t(&mut v);
        }
        v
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
        if let Ok(id) = &r {
            let stored = self.stored(body);
            self.bodies.lock().unwrap().insert(id.clone(), stored);
        }
        Box::pin(async move { r })
    }

    fn add_internal_note<'a>(&'a self, key: &'a str, text: &'a str) -> JiraFuture<'a, String> {
        let r = self.post(key, text.to_owned(), true);
        if let Ok(id) = &r {
            // Jira reads the note as wiki markup: escapes come out.
            let mut plain = String::new();
            let mut escaped = false;
            for c in text.chars() {
                if c == '\\' && !escaped {
                    escaped = true;
                    continue;
                }
                escaped = false;
                plain.push(c);
            }
            let stored = self.stored(super::adf::from_text(&plain));
            self.bodies.lock().unwrap().insert(id.clone(), stored);
        }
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

    fn comment<'a>(&'a self, _key: &'a str, id: &'a str) -> JiraFuture<'a, Value> {
        let b = self.bodies.lock().unwrap().get(id).cloned();
        Box::pin(async move {
            b.map(|body| json!({ "id": id, "body": body }))
                .ok_or(JiraError::NotFound)
        })
    }

    fn issue_types<'a>(&'a self, project_id: &'a str) -> JiraFuture<'a, Vec<IssueType>> {
        let t = self
            .types
            .lock()
            .unwrap()
            .get(project_id)
            .cloned()
            .unwrap_or_else(Self::default_types);
        Box::pin(async move { Ok(t) })
    }

    fn create_issue<'a>(&'a self, body: &'a Value) -> JiraFuture<'a, Created> {
        let err = self.write_error.lock().unwrap().take();
        Box::pin(async move {
            if let Some(e) = err {
                return Err(e);
            }
            self.created.lock().unwrap().push(body.clone());
            let f = &body["fields"];
            let project_id = f["project"]["id"].as_str().unwrap_or_default().to_owned();
            let pkey = self
                .projects
                .lock()
                .unwrap()
                .iter()
                .find(|p| p.id == project_id)
                .map(|p| p.key.clone())
                .unwrap_or_default();
            let n = 900 + self.created.lock().unwrap().len();
            let key = format!("{pkey}-{n}");
            let mut fields = f.clone();
            fields["issuetype"] = json!({ "id": f["issuetype"]["id"], "name": self
                .issue_types_now(&project_id)
                .into_iter()
                .find(|t| Some(t.id.as_str()) == f["issuetype"]["id"].as_str())
                .map(|t| t.name)
                .unwrap_or_default() });
            fields["project"]["key"] = json!(pkey);
            if let Some(a) = f["assignee"]["accountId"].as_str() {
                fields["assignee"] = json!({ "accountId": a });
            }
            fields["status"] = json!({ "name": "To Do" });
            fields["issuelinks"] = json!([]);
            let id = format!("{}", 5000 + n);
            let issue = self.stored(json!({ "id": id, "key": key, "fields": fields, "names": {} }));
            self.issues.lock().unwrap().insert(key.clone(), issue);
            Ok(Created { id, key })
        })
    }

    fn link_types(&self) -> JiraFuture<'_, Vec<LinkType>> {
        let t = [
            ("10000", "Blocks", "is blocked by", "blocks"),
            ("10002", "Duplicate", "is duplicated by", "duplicates"),
            ("10003", "Relates", "relates to", "relates to"),
        ]
        .iter()
        .map(|(id, name, inward, outward)| LinkType {
            id: id.to_string(),
            name: name.to_string(),
            inward: inward.to_string(),
            outward: outward.to_string(),
        })
        .collect();
        Box::pin(async move { Ok(t) })
    }

    fn link<'a>(&'a self, type_id: &'a str, from: &'a str, to: &'a str) -> JiraFuture<'a, ()> {
        let err = self.link_error.lock().unwrap().take();
        if err.is_none() {
            self.links
                .lock()
                .unwrap()
                .push((type_id.into(), from.into(), to.into()));
            if let Some(i) = self.issues.lock().unwrap().get_mut(from)
                && let Some(a) = i["fields"]["issuelinks"].as_array_mut()
            {
                a.push(json!({ "type": { "id": type_id }, "outwardIssue": { "key": to } }));
            }
        }
        Box::pin(async move { err.map_or(Ok(()), Err) })
    }

    fn assign<'a>(&'a self, key: &'a str, account_id: &'a str) -> JiraFuture<'a, ()> {
        let err = self.write_error.lock().unwrap().take();
        if err.is_none() {
            self.assigned
                .lock()
                .unwrap()
                .push((key.into(), account_id.into()));
            let mut issues = self.issues.lock().unwrap();
            if let Some(i) = issues.get_mut(key) {
                i["fields"]["assignee"] = json!({ "accountId": account_id });
                let v = i.clone();
                *i = self.stored(v);
            }
        }
        Box::pin(async move { err.map_or(Ok(()), Err) })
    }

    fn group_members<'a>(&'a self, group_id: &'a str) -> JiraFuture<'a, Vec<Person>> {
        *self.member_lookups.lock().unwrap() += 1;
        let g = self.groups.lock().unwrap().get(group_id).cloned();
        Box::pin(async move { g.ok_or(JiraError::NotFound) })
    }

    fn find_groups<'a>(&'a self, query: &'a str) -> JiraFuture<'a, Vec<(String, String)>> {
        let q = query.to_lowercase();
        let g = self
            .groups
            .lock()
            .unwrap()
            .keys()
            .filter(|k| k.to_lowercase().contains(&q))
            .map(|k| (k.clone(), k.clone()))
            .collect();
        Box::pin(async move { Ok(g) })
    }
}

impl FakeJira {
    fn issue_types_now(&self, project_id: &str) -> Vec<IssueType> {
        self.types
            .lock()
            .unwrap()
            .get(project_id)
            .cloned()
            .unwrap_or_else(Self::default_types)
    }
}

impl FakeJira {
    fn default_types() -> Vec<IssueType> {
        [
            ("1", "Task", 0),
            ("2", "Bug", 0),
            ("3", "Epic", 1),
            ("4", "Sub-task", -1),
        ]
        .iter()
        .map(|(id, name, level)| IssueType {
            id: id.to_string(),
            name: name.to_string(),
            subtask: *level < 0,
            hierarchy_level: *level,
        })
        .collect()
    }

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
