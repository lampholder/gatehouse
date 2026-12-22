//! Jira writes that can reach people: comments, new issues and
//! reassigning (Jira write handoff 3 and 4).
//!
//! Each one goes the same way:
//! 1. Check the profile allows it in that project, and every approval-only
//!    part of it (assignee, mentions, links, parent, fields) has its
//!    option on. The options count only while the profile asks first.
//! 2. Build exactly what Jira will get, from Claude's plain text (see
//!    [`crate::jira::compose`]); nothing Claude sends is passed through.
//! 3. While the profile asks, show it in the menu bar and wait. The
//!    approval is tied to that exact body.
//! 4. Send it once, then read it back. If what Jira stored isn't what was
//!    approved, nothing is deleted, but Jira writes are blocked for the
//!    rest of the session and the menu bar shows an alert.
//!
//! The log gets keys, account IDs, counts and an approval id, never the
//! text (that stays in memory for Activity).

use std::collections::HashSet;
use std::sync::Arc;

use gatehouse_shared::tools::limits;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    CREATED_LABEL, Ctx, Done, JiraService, Members, adf, force_not_internal, jira_done, project_key,
};
use crate::approvals::{self, CardRow, ChangeView, JiraCard, Verdict};
use crate::jira::compose::{self, Mention};
use crate::jira::{IssueType, JiraError, Person};
use crate::profiles::JiraScope;

/// How long colleague group members are kept (Jira write handoff 4.5).
const MEMBERS_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateArgs {
    project: String,
    #[serde(rename = "type")]
    issue_type: String,
    summary: String,
    #[serde(default)]
    description: String,
    assignee: Option<String>,
    #[serde(default)]
    links: Vec<LinkArg>,
    parent: Option<String>,
    priority: Option<String>,
    #[serde(default)]
    components: Vec<String>,
    #[serde(default)]
    fix_versions: Vec<String>,
    due_date: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkArg {
    #[serde(rename = "type")]
    kind: String,
    issue: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReassignArgs {
    pub key: String,
    pub assignee: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FindArgs {
    pub query: String,
}

fn deny(msg: impl std::fmt::Display, reason: &'static str) -> Done {
    Done::error(format!("[Gatehouse] {msg}"), "deny", Some(reason))
}

fn bad(msg: impl std::fmt::Display) -> Done {
    Done::error(format!("[Gatehouse] {msg}"), "error", Some("bad_request"))
}

/// Refused because an approval-only option is off, or asking is.
fn needs_option(what: &str, scope: &JiraScope) -> Done {
    let why = if scope.access.ask {
        format!("The active profile doesn't allow {what}.")
    } else {
        format!(
            "The active profile doesn't allow {what}: it's only ever allowed with the user's approval, and this profile doesn't ask."
        )
    };
    deny(
        format!("{why} Leave it out, or ask the user to change the profile in Gatehouse."),
        "needs_approval_option",
    )
}

/// A short, stable id for an approval, for the log.
fn approval_id(key: &[u8; 32]) -> String {
    key[..6].iter().map(|b| format!("{b:02x}")).collect()
}

/// Escapes text for the service desk API, which reads wiki markup: no
/// mentions, links, images or macros can come of it.
fn wiki_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        if "\\[]{}!|~*_^+?#-".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// What was approved, as it should read back.
struct Expect {
    doc: Value,
    mentions: HashSet<String>,
}

impl Expect {
    /// What didn't match in `stored`, if anything.
    fn check(&self, stored: &Value) -> Option<String> {
        if let Err(e) = compose::check_doc(stored, &self.mentions) {
            return Some(format!("it contains {e}"));
        }
        if adf::to_text(stored).trim() != adf::to_text(&self.doc).trim() {
            return Some("the text differs from what was approved".into());
        }
        None
    }
}

impl JiraService {
    /// The colleague group's members, fetched at most daily.
    async fn colleagues(&self, scope: &JiraScope, what: &str) -> Result<Arc<Vec<Person>>, Done> {
        let group = self
            .colleagues
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .filter(|g| g.cloud_id == scope.site.cloud_id);
        let Some(group) = group else {
            return Err(deny(
                format!(
                    "{what} needs a colleague group, and none is set for this Jira site. Ask the user to choose one in Gatehouse (Connection)."
                ),
                "no_colleague_group",
            ));
        };
        {
            let m = self.members.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((id, at, people)) = &*m
                && *id == group.group_id
                && at.elapsed() < MEMBERS_MAX_AGE
            {
                return Ok(people.clone());
            }
        }
        let people = Arc::new(
            self.api()?
                .group_members(&group.group_id)
                .await
                .map_err(jira_done)?,
        );
        let m: Members = (group.group_id, std::time::Instant::now(), people.clone());
        *self.members.lock().unwrap_or_else(|e| e.into_inner()) = Some(m);
        Ok(people)
    }

    /// One colleague, by account ID, or refused.
    async fn colleague(
        &self,
        scope: &JiraScope,
        account_id: &str,
        what: &str,
    ) -> Result<Person, Done> {
        let people = self.colleagues(scope, what).await?;
        people
            .iter()
            .find(|p| p.account_id == account_id)
            .cloned()
            .ok_or_else(|| {
                deny(
                    format!(
                        "{account_id} isn't in the colleague group, so Gatehouse won't assign or mention them. Use jira_find_colleague."
                    ),
                    "not_a_colleague",
                )
            })
    }

    /// The mentions in `text` and `extra`, checked: the option must be on
    /// and each one a colleague. Returns the text with any `extra` not in
    /// it added at the end.
    async fn mentions(
        &self,
        scope: &JiraScope,
        text: &str,
        extra: &[String],
    ) -> Result<(String, Vec<Mention>), Done> {
        let mut ids = compose::mention_ids(text);
        let mut text = text.to_owned();
        let missing: Vec<&String> = extra.iter().filter(|i| !ids.contains(i)).collect();
        if !missing.is_empty() {
            text.push_str("\n\ncc");
            for m in &missing {
                text.push_str(&format!(" {{@{m}}}"));
                ids.push((*m).clone());
            }
        }
        if ids.is_empty() {
            return Ok((text, Vec::new()));
        }
        if !scope.access.approved().mention {
            return Err(needs_option("@mentions", scope));
        }
        let mut out = Vec::new();
        for id in &ids {
            let p = self.colleague(scope, id, "Mentioning someone").await?;
            out.push(Mention {
                account_id: p.account_id,
                name: p.name,
            });
        }
        Ok((text, out))
    }

    /// Keys of projects flagged for outsiders that this session has read.
    fn tainted_by(&self, ctx: &Ctx, scope: &JiraScope) -> Vec<String> {
        let Some(store) = &self.outsiders else {
            return Vec::new();
        };
        let read: Vec<String> = self.session(ctx).read_from.iter().cloned().collect();
        let mut keys: Vec<String> = read
            .iter()
            .filter(|id| {
                store
                    .get(&scope.site.cloud_id, id)
                    .is_some_and(|f| f.outsiders())
            })
            .filter_map(|id| scope.project(id).map(|p| p.key.clone()))
            .collect();
        keys.sort();
        keys
    }

    /// Waits for the user's approval of exactly `body`, if the profile
    /// asks. Returns the approval's id, for the log.
    async fn approve(
        &self,
        ctx: &Ctx,
        scope: &JiraScope,
        tool: &str,
        body: &Value,
        mut view: ChangeView,
        ids: &[&str],
    ) -> Result<Option<String>, Done> {
        if !scope.access.ask {
            return Ok(None);
        }
        let key = approvals::key_of_body(&ctx.profile.id, tool, body);
        if let Some(card) = view.jira.as_mut() {
            card.tainted_by = self.tainted_by(ctx, scope);
        }
        let id = approval_id(&key);
        let done = |mut d: Done| {
            d.detail = Some(format!("approval {id}"));
            d.with_ids(ids)
        };
        match self.approvals.ask_with_deadline(key, view).await {
            Verdict::Allowed => Ok(Some(id)),
            Verdict::Denied => Err(done(deny(
                "The user declined this. Nothing was posted.",
                "denied_by_user",
            ))),
            Verdict::TimedOut => Err(done(deny(
                "Not approved in time. Nothing was posted. Ask the user before trying again.",
                "not_approved_in_time",
            ))),
            Verdict::StillWaiting => Err(done(Done::error(
                format!(
                    "[Gatehouse] This is waiting for the user to approve it in Gatehouse. Nothing has been posted yet. Tell the user, then call {tool} again with exactly the same arguments to carry on."
                ),
                "pending",
                Some("awaiting_approval"),
            ))),
        }
    }

    /// A check after writing failed: block Jira writes for the session and
    /// tell the user, in the menu bar.
    fn post_check_failed(&self, ctx: &Ctx, key: &str, what: &str) -> Done {
        let why = format!(
            "Gatehouse read back what Claude wrote to {key} and it didn't match what was approved ({what})."
        );
        self.session(ctx).blocked = Some(why.clone());
        tracing::warn!(
            what,
            "a Jira post check failed; writes blocked for the session"
        );
        let alert = format!(
            "{why} Gatehouse has blocked Jira writes for the rest of this session. Check {key} in Jira."
        );
        self.core.update(|s| s.jira_alert = Some(alert));
        let mut d = deny(
            format!(
                "{why} Nothing was deleted. Jira writes are blocked for the rest of this session. Tell the user straight away."
            ),
            "post_check_failed",
        );
        d.detail = Some(what.to_owned());
        d.named(key)
    }

    /// The project's type now: whether it's a service desk.
    async fn is_service_desk(&self, scope: &JiraScope, project_id: &str) -> Result<bool, Done> {
        let current = self.current_projects(scope).await?;
        match current.get(project_id) {
            Some(p) => Ok(p.type_key == "service_desk"),
            None => Err(deny(
                "Gatehouse couldn't look up that project in Jira.",
                "lookup_failed",
            )),
        }
    }

    pub(super) async fn add_comment(
        &self,
        ctx: &Ctx,
        scope: &JiraScope,
        key: &str,
        body: &str,
        extra: &[String],
    ) -> Done {
        let len = body.chars().count();
        let with_len = |mut d: Done| {
            d.query_len = Some(len);
            d
        };
        if !scope.projects.iter().any(|p| p.comment) {
            return with_len(deny(
                "The active profile doesn't allow Jira comments.",
                "comments_off",
            ));
        }
        if body.trim().is_empty() || len as u64 > limits::JIRA_COMMENT_MAX_CHARS {
            return with_len(Done::error(
                format!(
                    "[Gatehouse] A comment needs some text, and at most {} characters.",
                    limits::JIRA_COMMENT_MAX_CHARS
                ),
                "error",
                Some("bad_comment"),
            ));
        }
        if let Err(d) = self.can_write() {
            return with_len(d);
        }
        let issue = match self.check(scope, key).await {
            Ok(i) => i,
            Err(d) => return with_len(d),
        };
        let id = issue["id"].as_str().unwrap_or_default().to_owned();
        let key = issue["key"].as_str().unwrap_or(key).to_owned();
        let ids = [id.as_str()];
        let project = issue["fields"]["project"]["id"]
            .as_str()
            .unwrap_or_default();
        // Per project (Jira write handoff 1.1).
        if !scope.project(project).is_some_and(|p| p.comment) {
            return with_len(
                deny(
                    format!(
                        "The active profile doesn't allow comments in {}.",
                        project_key(&key)
                    ),
                    "comments_off",
                )
                .with_ids(&ids),
            );
        }
        // The project's type now, not as it was when the profile was saved.
        let service_desk = match self.is_service_desk(scope, project).await {
            Ok(s) => s,
            Err(d) => return with_len(d.with_ids(&ids)),
        };
        if service_desk && !self.can_note() {
            return with_len(
                Done::error(
                    format!(
                        "[Gatehouse] {key} is in a service desk project, where Gatehouse posts \
                         comments only as internal notes, and Atlassian hasn't given it \
                         permission to post those. Nothing was posted. Tell the user."
                    ),
                    "error",
                    Some("needs_service_desk_access"),
                )
                .with_ids(&ids),
            );
        }
        let (text, mentions) = match self.mentions(scope, body.trim_end(), extra).await {
            Ok(m) => m,
            Err(d) => return with_len(d.with_ids(&ids)),
        };
        if service_desk && !mentions.is_empty() {
            return with_len(
                deny(
                    "Mentions aren't available in service desk notes. Leave them out.",
                    "needs_approval_option",
                )
                .with_ids(&ids),
            );
        }
        let text = format!("{text}\n\n{}", self.attribution());
        // Exactly what's sent, and what the user sees.
        let (doc, used) = compose::doc(&text, &mentions);
        let note = wiki_escape(&compose::defang(&text));
        let shown = if service_desk {
            compose::defang(&text)
        } else {
            adf::to_text(&doc)
        };
        let summary = issue["fields"]["summary"].as_str().unwrap_or_default();
        let named = format!("{key} {summary}");
        let mut view = ChangeView::new(
            &ctx.profile.name,
            super::names::JIRA_ADD_COMMENT,
            if service_desk {
                "Add an internal note"
            } else {
                "Comment"
            },
            &key,
        );
        let mut rows: Vec<CardRow> = mentions
            .iter()
            .map(|m| CardRow {
                label: "Mentions".into(),
                value: format!("@{}", m.name),
                note: Some("Gets notified".into()),
            })
            .collect();
        if service_desk {
            rows.push(CardRow {
                label: "Visibility".into(),
                value: "Internal note".into(),
                note: Some("Agents only; customers don't see it".into()),
            });
        }
        view.jira = Some(JiraCard {
            kind: "comment".into(),
            head: key.clone(),
            summary: summary.to_owned(),
            body: Some(shown.clone()),
            rows,
            ..JiraCard::default()
        });
        let sent_body = if service_desk {
            json!({ "issue": key, "note": note })
        } else {
            json!({ "issue": key, "body": doc })
        };
        let approval = match self
            .approve(
                ctx,
                scope,
                super::names::JIRA_ADD_COMMENT,
                &sent_body,
                view,
                &ids,
            )
            .await
        {
            Ok(a) => a,
            Err(mut d) => {
                d.sent = Some(shown);
                return with_len(d).named(&named);
            }
        };
        let api = match self.api() {
            Ok(a) => a,
            Err(d) => return with_len(d),
        };
        let posted = if service_desk {
            api.add_internal_note(&key, &note).await
        } else {
            api.add_comment(&key, doc.clone()).await
        };
        let comment = match posted {
            Ok(c) => c,
            Err(e) => {
                let mut d = with_len(jira_done(e).with_ids(&ids));
                d.sent = Some(shown);
                return d;
            }
        };
        let log = |what: &str| {
            let mut parts = vec![what.to_owned()];
            if !used.is_empty() {
                parts.push(format!("mentions {}", used.join(",")));
            }
            if let Some(a) = &approval {
                parts.push(format!("approval {a}"));
            }
            parts.join(" · ")
        };
        if service_desk {
            // Customers must never see it: confirm, or take it back. (This
            // predates the write handoff's "never delete"; a public note
            // reaching customers is worse.)
            let internal = api.comment_is_internal(&key, &comment).await;
            if !matches!(internal, Ok(Some(true))) || force_not_internal() {
                let removed = api.delete_comment(&key, &comment).await.is_ok();
                tracing::warn!(removed, "a service desk note didn't come out internal");
                let mut d = self
                    .post_check_failed(ctx, &key, "the note wasn't internal")
                    .with_ids(&ids);
                d.body = if removed {
                    format!(
                        "[Gatehouse] Jira didn't confirm the comment on {key} was an internal note, so Gatehouse deleted it. Nothing was posted. Jira writes are blocked for the rest of this session. Tell the user."
                    )
                } else {
                    format!(
                        "[Gatehouse] Jira didn't confirm the comment on {key} was an internal note, and Gatehouse couldn't delete it. Customers may be able to see it. Tell the user straight away so they can remove it in Jira."
                    )
                };
                d.reason = Some("comment_not_internal");
                d.detail = Some(if removed { "deleted" } else { "delete_failed" }.to_owned());
                d.sent = Some(shown);
                return with_len(d).named(&named);
            }
        }
        // Read it back (Jira write handoff 4.3).
        let expect = Expect {
            // A note is escaped, so Jira should store it as plain text.
            doc: if service_desk {
                adf::from_text(&compose::defang(&text))
            } else {
                doc.clone()
            },
            mentions: used.iter().cloned().collect(),
        };
        let mismatch = match api.comment(&key, &comment).await {
            Ok(c) => expect.check(&c["body"]),
            Err(_) => Some("Gatehouse couldn't read it back".to_owned()),
        };
        if let Some(what) = mismatch {
            let mut d = self.post_check_failed(ctx, &key, &what).with_ids(&ids);
            d.sent = Some(shown);
            return with_len(d).named(&named);
        }
        let mut d = with_len(Done::listing(
            format!(
                "[Gatehouse] Added {} to {key}.",
                if service_desk {
                    "an internal note (customers can't see it)"
                } else {
                    "a comment"
                }
            ),
            vec![id],
        ));
        d.reason = Some("project_include");
        d.detail = Some(log(if service_desk {
            "internal_note"
        } else {
            "comment"
        }));
        d.sent = Some(shown);
        d.named(&named)
    }

    pub(super) async fn create_issue(&self, ctx: &Ctx, scope: &JiraScope, a: CreateArgs) -> Done {
        let creatable: Vec<&crate::profiles::JiraProjectRef> =
            scope.projects.iter().filter(|p| p.create).collect();
        if creatable.is_empty() {
            return deny(
                "The active profile doesn't allow creating Jira issues.",
                "create_off",
            );
        }
        let rules = &scope.access.create;
        let opts = scope.access.approved();
        // Every approval-only part needs its option (acceptance test 9).
        if a.assignee.is_some() && !opts.assign_new {
            return needs_option("assigning new issues", scope);
        }
        if !a.links.is_empty() && !opts.link {
            return needs_option("links", scope);
        }
        if a.parent.is_some() && !opts.parent {
            return needs_option("a parent", scope);
        }
        let fields_used: Vec<&str> = [
            ("priority", a.priority.is_some()),
            ("components", !a.components.is_empty()),
            ("fix_versions", !a.fix_versions.is_empty()),
            ("due_date", a.due_date.is_some()),
        ]
        .iter()
        .filter(|(_, used)| *used)
        .map(|(n, _)| *n)
        .collect();
        if !fields_used.is_empty() && !opts.fields {
            return needs_option("priority, components, fix versions or a due date", scope);
        }
        let summary = a.summary.trim();
        if summary.is_empty()
            || summary.chars().count() as u64 > limits::JIRA_SUMMARY_MAX_CHARS
            || summary.contains('\n')
        {
            return bad(format!(
                "A summary needs one line of text, at most {} characters.",
                limits::JIRA_SUMMARY_MAX_CHARS
            ));
        }
        if a.description.chars().count() as u64 > limits::JIRA_DESCRIPTION_MAX_CHARS {
            return bad(format!(
                "A description can be at most {} characters.",
                limits::JIRA_DESCRIPTION_MAX_CHARS
            ));
        }
        for v in a
            .priority
            .iter()
            .chain(&a.components)
            .chain(&a.fix_versions)
        {
            if v.trim().is_empty() || v.chars().count() > 255 || v.chars().any(char::is_control) {
                return bad("A priority, component or version name isn't valid.");
            }
        }
        if let Some(d) = &a.due_date
            && chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_err()
        {
            return bad("The due date must be a date, as YYYY-MM-DD.");
        }
        if let Err(d) = self.can_write() {
            return d;
        }
        // The project, by its current key.
        let current = match self.current_projects(scope).await {
            Ok(c) => c,
            Err(d) => return d,
        };
        let want = a.project.trim().to_uppercase();
        let Some(project) = current
            .values()
            .find(|p| p.key.to_uppercase() == want)
            .cloned()
        else {
            return deny(
                format!("{want} isn't a project in the active profile."),
                "not_in_profile",
            );
        };
        if !scope.project(&project.id).is_some_and(|p| p.create) {
            return deny(
                format!(
                    "The active profile doesn't allow creating issues in {}.",
                    project.key
                ),
                "create_off",
            );
        }
        if project.type_key == "service_desk" {
            return deny(
                format!(
                    "{} is a service desk: new issues there would reach customers, so Gatehouse never creates them.",
                    project.key
                ),
                "create_off",
            );
        }
        // The cap counts only issues created (acceptance test 7).
        let created = self.session(ctx).created;
        if created >= rules.max_per_session {
            return deny(
                format!(
                    "This session has created {created} issues, the most the profile allows. Ask the user to start a new session if more are needed."
                ),
                "create_cap",
            );
        }
        // The type: in the profile's list, and in the project.
        let allowed_type = rules
            .types
            .iter()
            .find(|t| t.eq_ignore_ascii_case(a.issue_type.trim()));
        let Some(allowed_type) = allowed_type else {
            return deny(
                format!(
                    "The active profile doesn't allow creating issues of type \"{}\". Allowed: {}.",
                    a.issue_type.trim(),
                    rules.types.join(", ")
                ),
                "type_not_allowed",
            );
        };
        let api = match self.api() {
            Ok(a) => a,
            Err(d) => return d,
        };
        let types = match api.issue_types(&project.id).await {
            Ok(t) => t,
            Err(e) => return jira_done(e),
        };
        let Some(issue_type): Option<IssueType> = types
            .into_iter()
            .find(|t| t.name.eq_ignore_ascii_case(allowed_type) && !t.subtask)
        else {
            return deny(
                format!("{} has no issue type called {allowed_type}.", project.key),
                "type_not_allowed",
            );
        };
        // Assignee and mentions: colleagues only.
        let assignee = match &a.assignee {
            Some(id) => match self.colleague(scope, id, "Assigning an issue").await {
                Ok(p) => Some(p),
                Err(d) => return d,
            },
            None => None,
        };
        let (description, mentions) =
            match self.mentions(scope, a.description.trim_end(), &[]).await {
                Ok(m) => m,
                Err(d) => return d,
            };
        // Links: to issues within reach, as the site names the types.
        let mut links = Vec::new();
        if !a.links.is_empty() {
            let link_types = match api.link_types().await {
                Ok(t) => t,
                Err(e) => return jira_done(e),
            };
            for l in &a.links {
                let names: &[&str] = match l.kind.as_str() {
                    "relates" => &["relates"],
                    "blocks" => &["blocks"],
                    "duplicates" => &["duplicate", "duplicates"],
                    _ => return bad("A link's type must be relates, blocks or duplicates."),
                };
                let Some(t) = link_types
                    .iter()
                    .find(|t| names.contains(&t.name.to_lowercase().as_str()))
                else {
                    return deny(
                        format!("This Jira site has no \"{}\" link type.", l.kind),
                        "lookup_failed",
                    );
                };
                let target = match self.check(scope, &l.issue).await {
                    Ok(i) => i,
                    Err(d) => return d,
                };
                links.push((t.clone(), target));
            }
        }
        // Parent: an epic or other parent type, where issues may be created.
        let parent = match &a.parent {
            Some(k) => {
                let p = match self.check(scope, k).await {
                    Ok(i) => i,
                    Err(d) => return d,
                };
                let level = p["fields"]["issuetype"]["hierarchyLevel"]
                    .as_i64()
                    .unwrap_or(0);
                let pid = p["fields"]["project"]["id"].as_str().unwrap_or_default();
                if level <= issue_type.hierarchy_level {
                    return deny(
                        format!("{k} can't be a parent of a {}.", issue_type.name),
                        "parent_not_allowed",
                    );
                }
                if !scope.project(pid).is_some_and(|p| p.create) {
                    return deny(
                        format!(
                            "{k} is in a project where the profile doesn't allow creating issues, so it can't be a parent."
                        ),
                        "parent_not_allowed",
                    );
                }
                Some(p)
            }
            None => None,
        };
        // Exactly what's sent: built here, from scratch.
        let summary_out = compose::defang(summary);
        let (doc, used) = compose::doc(&description, &mentions);
        let mut fields = json!({
            "project": { "id": project.id },
            "issuetype": { "id": issue_type.id },
            "summary": summary_out,
            "labels": [CREATED_LABEL],
        });
        if !description.trim().is_empty() {
            fields["description"] = doc.clone();
        }
        if let Some(p) = &assignee {
            fields["assignee"] = json!({ "accountId": p.account_id });
        }
        if let Some(p) = &parent {
            fields["parent"] = json!({ "key": p["key"] });
        }
        if let Some(v) = &a.priority {
            fields["priority"] = json!({ "name": v.trim() });
        }
        if !a.components.is_empty() {
            fields["components"] = a
                .components
                .iter()
                .map(|c| json!({ "name": c.trim() }))
                .collect();
        }
        if !a.fix_versions.is_empty() {
            fields["fixVersions"] = a
                .fix_versions
                .iter()
                .map(|c| json!({ "name": c.trim() }))
                .collect();
        }
        if let Some(d) = &a.due_date {
            fields["duedate"] = json!(d);
        }
        let body = json!({ "fields": fields });
        let shown = adf::to_text(&doc);
        // The card.
        let mut rows = Vec::new();
        if let Some(p) = &assignee {
            rows.push(CardRow {
                label: "Assign".into(),
                value: p.name.clone(),
                note: Some("Gets notified".into()),
            });
        }
        for m in &mentions {
            rows.push(CardRow {
                label: "Mentions".into(),
                value: format!("@{}", m.name),
                note: Some("Gets notified".into()),
            });
        }
        for (t, target) in &links {
            rows.push(CardRow {
                label: "Links".into(),
                value: format!(
                    "{} {}",
                    capitalise(&t.outward),
                    target["key"].as_str().unwrap_or_default()
                ),
                note: target["fields"]["summary"].as_str().map(str::to_owned),
            });
        }
        if let Some(p) = &parent {
            rows.push(CardRow {
                label: "Parent".into(),
                value: p["key"].as_str().unwrap_or_default().to_owned(),
                note: p["fields"]["summary"].as_str().map(str::to_owned),
            });
        }
        let mut values = Vec::new();
        if let Some(v) = &a.priority {
            values.push(v.trim().to_owned());
        }
        values.extend(a.components.iter().map(|c| c.trim().to_owned()));
        values.extend(a.fix_versions.iter().map(|c| c.trim().to_owned()));
        if let Some(d) = &a.due_date {
            values.push(format!("Due {d}"));
        }
        if !values.is_empty() {
            rows.push(CardRow {
                label: "Fields".into(),
                value: values.join(" · "),
                note: None,
            });
        }
        let mut view = ChangeView::new(
            &ctx.profile.name,
            super::names::JIRA_CREATE_ISSUE,
            "Create an issue",
            &project.key,
        );
        view.jira = Some(JiraCard {
            kind: "create".into(),
            head: format!("{} · {}", project.key, issue_type.name),
            summary: summary_out.clone(),
            body: (!shown.trim().is_empty()).then(|| shown.clone()),
            rows,
            count: Some(format!(
                "{} of {} this session",
                created + 1,
                rules.max_per_session
            )),
            tainted_by: Vec::new(),
        });
        // Links are part of what's approved, though they're sent after.
        let link_keys: Vec<(String, String)> = links
            .iter()
            .map(|(t, i)| {
                (
                    t.id.clone(),
                    i["key"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        let approved_body = json!({ "create": body, "links": link_keys });
        let approval = match self
            .approve(
                ctx,
                scope,
                super::names::JIRA_CREATE_ISSUE,
                &approved_body,
                view,
                &[],
            )
            .await
        {
            Ok(a) => a,
            Err(mut d) => {
                d.sent = Some(shown);
                return d.named(&format!("{} {summary_out}", project.key));
            }
        };
        let new = match api.create_issue(&body).await {
            Ok(c) => c,
            Err(JiraError::Rejected(msg)) => {
                return Done::error(
                    format!("[Gatehouse] Jira didn't create the issue: {msg}"),
                    "error",
                    Some("jira_rejected"),
                );
            }
            Err(e) => return jira_done(e),
        };
        self.session(ctx).created += 1;
        self.note_project(&new.id, &project.id);
        let ids = [new.id.as_str()];
        let named = format!("{} {summary_out}", new.key);
        // Read it back (Jira write handoff 4.3).
        let mismatch = match api.issue(&new.key).await {
            Ok(stored) => created_mismatch(&stored, &body, &used),
            Err(_) => Some("Gatehouse couldn't read it back".to_owned()),
        };
        if let Some(what) = mismatch {
            let mut d = self.post_check_failed(ctx, &new.key, &what).with_ids(&ids);
            d.sent = Some(shown);
            return d.named(&named);
        }
        // Then the links. One that fails is reported, and the issue stays.
        let mut failed = Vec::new();
        for (t, target) in &links {
            let to = target["key"].as_str().unwrap_or_default();
            if api.link(&t.id, &new.key, to).await.is_err() {
                failed.push(to.to_owned());
            }
        }
        let mut text = format!(
            "[Gatehouse] Created {} ({}): {summary_out}",
            new.key, issue_type.name
        );
        if !failed.is_empty() {
            text.push_str(&format!(
                "\nJira didn't make the link to {}. The issue was created without it. Tell the user.",
                failed.join(", ")
            ));
        }
        let mut log = vec![format!("create · {}", issue_type.name)];
        if let Some(p) = &assignee {
            log.push(format!("assignee {}", p.account_id));
        }
        if !used.is_empty() {
            log.push(format!("mentions {}", used.join(",")));
        }
        if !link_keys.is_empty() {
            let names: Vec<String> = links
                .iter()
                .map(|(t, i)| format!("{}:{}", t.name, i["key"].as_str().unwrap_or_default()))
                .collect();
            log.push(format!("links {}", names.join(",")));
        }
        if !failed.is_empty() {
            log.push(format!("link_failed {}", failed.join(",")));
        }
        if let Some(p) = &parent {
            log.push(format!("parent {}", p["key"].as_str().unwrap_or_default()));
        }
        if !fields_used.is_empty() {
            log.push(format!("fields {}", fields_used.join(",")));
        }
        if let Some(a) = &approval {
            log.push(format!("approval {a}"));
        }
        let mut d = Done::listing(text, vec![new.id.clone()]);
        d.reason = Some("project_include");
        d.detail = Some(log.join(" · "));
        d.sent = Some(shown);
        d.named(&named)
    }

    pub(super) async fn reassign(
        &self,
        ctx: &Ctx,
        scope: &JiraScope,
        key: &str,
        assignee: &str,
    ) -> Done {
        if !scope.access.approved().reassign {
            return needs_option("reassigning issues", scope);
        }
        if let Err(d) = self.can_write() {
            return d;
        }
        let issue = match self.check(scope, key).await {
            Ok(i) => i,
            Err(d) => return d,
        };
        let id = issue["id"].as_str().unwrap_or_default().to_owned();
        let key = issue["key"].as_str().unwrap_or(key).to_owned();
        let ids = [id.as_str()];
        let f = &issue["fields"];
        let project = f["project"]["id"].as_str().unwrap_or_default();
        if !scope.project(project).is_some_and(|p| p.comment) {
            return deny(
                format!(
                    "Reassigning needs comments allowed in {}, and the active profile doesn't allow them.",
                    project_key(&key)
                ),
                "comments_off",
            )
            .with_ids(&ids);
        }
        match self.is_service_desk(scope, project).await {
            Ok(false) => {}
            Ok(true) => {
                return deny(
                    format!("{key} is in a service desk, where Gatehouse never reassigns issues."),
                    "not_in_service_desks",
                )
                .with_ids(&ids);
            }
            Err(d) => return d.with_ids(&ids),
        }
        let to = match self
            .colleague(scope, assignee, "Reassigning an issue")
            .await
        {
            Ok(p) => p,
            Err(d) => return d.with_ids(&ids),
        };
        let from_id = f["assignee"]["accountId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let from_name = f["assignee"]["displayName"]
            .as_str()
            .unwrap_or("Unassigned");
        let summary = f["summary"].as_str().unwrap_or_default();
        let named = format!("{key} {summary}");
        if from_id == to.account_id {
            let mut d = Done::listing(
                format!("[Gatehouse] {key} is already assigned to {}.", to.name),
                vec![id.clone()],
            );
            d.reason = Some("project_include");
            return d.named(&named);
        }
        let mut view = ChangeView::new(
            &ctx.profile.name,
            super::names::JIRA_REASSIGN_ISSUE,
            "Reassign an issue",
            &key,
        );
        view.jira = Some(JiraCard {
            kind: "reassign".into(),
            head: key.clone(),
            summary: summary.to_owned(),
            rows: vec![CardRow {
                label: "Reassign".into(),
                value: format!("From {from_name} to {}", to.name),
                note: Some(if from_id.is_empty() {
                    "Gets notified".into()
                } else {
                    "Both get notified".into()
                }),
            }],
            ..JiraCard::default()
        });
        let body = json!({ "issue": key, "accountId": to.account_id });
        let approval = match self
            .approve(
                ctx,
                scope,
                super::names::JIRA_REASSIGN_ISSUE,
                &body,
                view,
                &ids,
            )
            .await
        {
            Ok(a) => a,
            Err(d) => return d.named(&named),
        };
        let api = match self.api() {
            Ok(a) => a,
            Err(d) => return d,
        };
        if let Err(e) = api.assign(&key, &to.account_id).await {
            return jira_done(e).with_ids(&ids);
        }
        let mismatch = match api.issue(&key).await {
            Ok(stored) => (stored["fields"]["assignee"]["accountId"].as_str()
                != Some(to.account_id.as_str()))
            .then(|| "the assignee isn't who was approved".to_owned()),
            Err(_) => Some("Gatehouse couldn't read it back".to_owned()),
        };
        if let Some(what) = mismatch {
            return self.post_check_failed(ctx, &key, &what).with_ids(&ids);
        }
        let mut log = vec![
            "reassign".to_owned(),
            format!(
                "from {}",
                if from_id.is_empty() { "none" } else { &from_id }
            ),
            format!("to {}", to.account_id),
        ];
        if let Some(a) = &approval {
            log.push(format!("approval {a}"));
        }
        let mut d = Done::listing(
            format!("[Gatehouse] Assigned {key} to {}.", to.name),
            vec![id],
        );
        d.reason = Some("project_include");
        d.detail = Some(log.join(" · "));
        d.named(&named)
    }

    pub(super) async fn find_colleague(&self, scope: &JiraScope, query: &str) -> Done {
        let o = scope.access.approved();
        if !(o.assign_new || o.reassign || o.mention) {
            return needs_option("assigning, reassigning or mentions", scope);
        }
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return bad("Give part of a name.");
        }
        let people = match self.colleagues(scope, "Finding a colleague").await {
            Ok(p) => p,
            Err(d) => return d,
        };
        let found: Vec<&Person> = people
            .iter()
            .filter(|p| p.name.to_lowercase().contains(&q))
            .take(10)
            .collect();
        let mut d = Done::listing(
            if found.is_empty() {
                "[Gatehouse] No colleague's name matches that.".to_owned()
            } else {
                serde_json::to_string_pretty(&json!({
                    "colleagues": found
                        .iter()
                        .map(|p| json!({ "name": p.name, "account_id": p.account_id }))
                        .collect::<Vec<_>>()
                }))
                .expect("JSON serialises")
            },
            Vec::new(),
        );
        d.reason = Some("project_include");
        d.counts = Some((found.len() as u32, 0));
        d.query_len = Some(query.chars().count());
        d
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// What about a new issue isn't what was sent, if anything.
fn created_mismatch(stored: &Value, sent: &Value, mentions: &[String]) -> Option<String> {
    let s = &stored["fields"];
    let f = &sent["fields"];
    if s["project"]["id"] != f["project"]["id"] {
        return Some("it's in another project".into());
    }
    if s["issuetype"]["id"] != f["issuetype"]["id"] {
        return Some("its type differs".into());
    }
    if s["summary"] != f["summary"] {
        return Some("its summary differs".into());
    }
    if !s["labels"]
        .as_array()
        .is_some_and(|l| l.iter().any(|l| l.as_str() == Some(CREATED_LABEL)))
    {
        return Some(format!("it doesn't have the {CREATED_LABEL} label"));
    }
    match (
        f.get("description"),
        s.get("description").filter(|d| !d.is_null()),
    ) {
        (Some(doc), Some(got)) => {
            let e = Expect {
                doc: doc.clone(),
                mentions: mentions.iter().cloned().collect(),
            };
            if let Some(what) = e.check(got) {
                return Some(format!("the description: {what}"));
            }
        }
        (None, None) => {}
        _ => return Some("the description differs".into()),
    }
    if let Some(a) = f.get("assignee")
        && s["assignee"]["accountId"] != a["accountId"]
    {
        return Some("the assignee isn't who was approved".into());
    }
    if let Some(p) = f.get("parent")
        && s["parent"]["key"] != p["key"]
    {
        return Some("the parent differs".into());
    }
    if let Some(d) = f.get("duedate")
        && s["duedate"] != *d
    {
        return Some("the due date differs".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wiki_markup_is_escaped() {
        assert_eq!(
            wiki_escape("[~accountid:1] !x! {code}"),
            "\\[\\~accountid:1\\] \\!x\\! \\{code\\}"
        );
    }
}
