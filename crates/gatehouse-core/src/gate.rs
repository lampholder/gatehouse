//! The core of every tool call (spec 6): the session check, stamping and
//! the audit log. What a tool does is up to its service: each one plugs in
//! through [`Service`], and the gate sends each call to the service its
//! name starts with. Drive is the only one so far ([`drive`]). Independent
//! of rmcp, so it's tested directly against the fake Drive.
//!
//! Every call is written to the audit log (spec 7.2). The log on disk never
//! holds content, search terms or names; the item's name (when allowed),
//! the search text and the reply are kept in memory for the Activity
//! screen only.

// `Done` is the whole reply; it goes straight back to the caller, so its
// size doesn't matter.
#![allow(clippy::result_large_err)]

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use gatehouse_shared::{messages, tools::names};
use serde_json::Value;

use crate::approvals::Approvals;
use crate::audit::{AuditLog, Entry, Extras};
use crate::auth::AuthError;
use crate::drive::DriveApi;
use crate::policy::{AllowedBy, DenyReason};
use crate::profiles::{Profile, ProfileStore};
use crate::session::{EndReason, Sessions, local_hhmm};
use crate::state::Core;

use drive::{DriveService, REFUSED};
use jira::JiraService;

pub use drive::{BEGIN, END, wrap};

/// What Claude gets back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
    pub is_error: bool,
}

/// Per-connection state: which profile this connection last saw, for the
/// "profile changed" line (spec 6.2).
#[derive(Debug, Default)]
pub struct Conn {
    last_profile: Option<String>,
}

pub struct Gate {
    core: Core,
    sessions: Arc<Sessions>,
    profiles: Arc<ProfileStore>,
    audit: Arc<AuditLog>,
    drive: DriveService,
    jira: JiraService,
}

/// A future a service's call returns.
pub(crate) type CallFuture<'a> = Pin<Box<dyn Future<Output = Done> + Send + 'a>>;

/// One service Gatehouse passes calls to: Drive now, Jira next. Services are
/// compiled in, never loaded at runtime. The core keeps everything that isn't
/// about one service: sessions, stamps, the audit log and the tool list.
pub(crate) trait Service: Send + Sync {
    /// "drive": the prefix of its tools' names.
    fn id(&self) -> &'static str;
    /// "Google Drive", for people.
    fn display_name(&self) -> &'static str;
    /// Its tools' names. The list is static (spec 6.1).
    fn tools(&self) -> &'static [&'static str];
    /// `Err` if it can't take calls now, such as when it isn't signed in.
    fn connected(&self) -> Result<(), Done>;
    /// Runs one of its tools. Only called once the session is checked and
    /// `connected` said yes.
    fn call<'a>(&'a self, ctx: &'a Ctx, tool: &'a str, args: Value) -> CallFuture<'a>;
    /// Whether the profile gives Claude anything in this service.
    fn in_profile(&self, p: &Profile) -> bool;
    /// Whether the profile lets Claude change anything in this service.
    fn writes(&self, p: &Profile) -> bool;
    /// The session started, ended or switched: drop anything cached for it.
    fn session_changed(&self);
    /// Lines for `gatehouse_status`: the account, and anything the user has
    /// to fix. `live` is the active profile, if there's a session.
    fn status_lines(&self, live: Option<&Profile>) -> Vec<String>;
}

/// A call in progress: the session and profile it runs under.
pub(crate) struct Ctx {
    profile: Profile,
    stamp: String,
    /// Which session: the profile and when it started.
    session: String,
}

/// How a call went, before it becomes a reply and a record.
pub(crate) struct Done {
    body: String,
    is_error: bool,
    decision: &'static str,
    reason: Option<&'static str>,
    rule_id: Option<String>,
    file_ids: Vec<String>,
    counts: Option<(u32, u32)>,
    query_len: Option<usize>,
    /// Memory only: an allowed item's name, and the search text.
    name: Option<String>,
    query: Option<String>,
    /// Memory only: what an edit asked to write.
    sent: Option<String>,
    /// More about the decision, for the log: a stable code, or for Jira
    /// labels their names (labels aren't content).
    detail: Option<String>,
    /// Jira: the projects of the issues in `file_ids`.
    project_ids: Vec<String>,
}

impl Done {
    /// An item allowed by a rule.
    fn ok(body: String, by: &AllowedBy, file_ids: Vec<String>) -> Self {
        let AllowedBy::Rule { rule_id } = by;
        Self {
            rule_id: Some(rule_id.clone()),
            ..Self::listing(body, file_ids)
        }
    }

    /// A result that isn't one item: roots, or search hits each decided on
    /// its own.
    fn listing(body: String, file_ids: Vec<String>) -> Self {
        Self {
            body,
            is_error: false,
            decision: "allow",
            reason: Some("rule_include"),
            rule_id: None,
            file_ids,
            counts: None,
            query_len: None,
            name: None,
            query: None,
            sent: None,
            detail: None,
            project_ids: Vec::new(),
        }
    }

    fn error(
        body: impl Into<String>,
        decision: &'static str,
        reason: Option<&'static str>,
    ) -> Self {
        Self {
            body: body.into(),
            is_error: true,
            decision,
            reason,
            rule_id: None,
            file_ids: Vec::new(),
            counts: None,
            query_len: None,
            name: None,
            query: None,
            sent: None,
            detail: None,
            project_ids: Vec::new(),
        }
    }

    fn denied(id: &str, reason: &DenyReason) -> Self {
        Self::refused(id, reason, REFUSED)
    }

    fn refused(id: &str, reason: &DenyReason, why: &str) -> Self {
        let mut d = Self::error(
            format!("[Gatehouse] {id} {why}"),
            "deny",
            Some(reason.code()),
        );
        if let DenyReason::ExcludedBy { rule_id } = reason {
            d.rule_id = Some(rule_id.clone());
        }
        d.file_ids = vec![id.to_owned()];
        d
    }

    fn named(mut self, name: &str) -> Self {
        self.name = Some(name.to_owned());
        self
    }

    fn with_ids(mut self, ids: &[&str]) -> Self {
        self.file_ids = ids.iter().map(|s| s.to_string()).collect();
        self
    }
}

fn audit_down() -> Done {
    Done::error(
        messages::AUDIT_UNAVAILABLE,
        "error",
        Some("audit_unavailable"),
    )
}

/// Sign-in problems stop a call: Claude is told to ask the user.
fn auth_done(e: AuthError) -> Done {
    match e {
        AuthError::NeedsSignIn => Done::error(
            format!("[Gatehouse] {}", messages::NEEDS_SIGN_IN),
            "error",
            Some("needs_sign_in"),
        ),
        other => Done::error(format!("[Gatehouse] {other}"), "error", None),
    }
}

impl Gate {
    pub fn new(
        core: Core,
        sessions: Arc<Sessions>,
        profiles: Arc<ProfileStore>,
        drive: Arc<dyn DriveApi>,
        audit: Arc<AuditLog>,
    ) -> Self {
        Self {
            jira: JiraService::new(core.clone(), None, Arc::new(Approvals::new(core.clone()))),
            drive: DriveService::new(core.clone(), drive),
            core,
            sessions,
            profiles,
            audit,
        }
    }

    /// Replaces the approvals queue (tests use short waits).
    pub fn with_approvals(mut self, approvals: Arc<Approvals>) -> Self {
        self.jira.approvals = approvals.clone();
        self.drive.approvals = approvals;
        self
    }

    /// Connects Jira. Without it, Jira's tools say Jira isn't connected.
    pub fn with_jira(mut self, api: Arc<dyn crate::jira::JiraApi>) -> Self {
        let outsiders = self.jira.outsiders.take();
        self.jira = JiraService::new(self.core.clone(), Some(api), self.drive.approvals.clone());
        self.jira.outsiders = outsiders;
        self
    }

    /// Where Jira projects' outsider flags are, for the approval card.
    pub fn with_outsiders(mut self, o: Arc<crate::jira::outsiders::OutsiderStore>) -> Self {
        self.jira.outsiders = Some(o);
        self
    }

    /// The Jira colleague group, from settings.
    pub fn set_colleagues(&self, g: Option<crate::settings::ColleagueGroup>) {
        self.jira.set_colleagues(g);
    }

    pub fn approvals(&self) -> &Arc<Approvals> {
        &self.drive.approvals
    }

    /// Every service, in the order the UI and status list them.
    fn services(&self) -> [&dyn Service; 2] {
        [&self.drive, &self.jira]
    }

    /// The session started, ended or switched: every service forgets what
    /// it cached, and Drive refuses every change still waiting for an
    /// answer.
    pub fn session_changed(&self) {
        for s in self.services() {
            s.session_changed();
        }
    }

    pub fn core(&self) -> &Core {
        &self.core
    }

    /// Forget cached folders: the session or the live profile changed.
    pub fn clear_cache(&self) {
        self.drive.clear_cache();
    }

    pub fn audit(&self) -> &Arc<AuditLog> {
        &self.audit
    }

    /// Runs `tool`. `None` for a tool that doesn't exist.
    pub async fn call(&self, conn: &Mutex<Conn>, tool: &str, args: Value) -> Option<Reply> {
        // A client still holding the tool list from before 0.5.0: run the
        // call under the new name, and say why.
        if let Some(new) = names::renamed(tool) {
            let mut reply = Box::pin(self.call(conn, new, args)).await?;
            reply.text = format!("{}\n{}", messages::STALE_TOOL_LIST, reply.text);
            return Some(reply);
        }
        self.core.record_call();
        if tool == names::GATEHOUSE_STATUS {
            return Some(Reply {
                text: self.status_text().await,
                is_error: false,
            });
        }
        let service = self
            .services()
            .into_iter()
            .find(|s| names::service_of(tool) == Some(s.id()) && s.tools().contains(&tool))?;

        // No audit log, no access (spec 7.2). Don't even ask the service.
        // Logging this refusal is also the retry: once it's written, the
        // next call goes through.
        if !self.audit.healthy() {
            let done = audit_down();
            let _ = self.record(tool, None, &done, &done.body);
            return Some(Reply {
                text: done.body,
                is_error: true,
            });
        }

        let (done, ctx) = match self.context(conn).await {
            Err(done) => (done, None),
            Ok(ctx) => {
                let done = if !service.in_profile(&ctx.profile) {
                    not_in_profile(service, &ctx.profile)
                } else {
                    match service.connected() {
                        Err(d) => d,
                        Ok(()) => {
                            let flight = self.core.call_started();
                            let done = service.call(&ctx, tool, args).await;
                            let allowed = matches!(done.decision, "allow" | "filtered");
                            flight.finish(allowed, names::is_write(tool));
                            done
                        }
                    }
                };
                (done, Some(ctx))
            }
        };
        let text = match &ctx {
            Some(c) => format!("{}\n{}", c.stamp, done.body),
            None => done.body.clone(),
        };
        // Nothing reaches Claude unless its audit entry is on disk.
        if self.record(tool, ctx.as_ref(), &done, &text).is_err() {
            return Some(Reply {
                text: messages::AUDIT_UNAVAILABLE.to_owned(),
                is_error: true,
            });
        }
        Some(Reply {
            text,
            is_error: done.is_error,
        })
    }

    /// The live session and profile, and the stamp lines (spec 6.2).
    async fn context(&self, conn: &Mutex<Conn>) -> Result<Ctx, Done> {
        let Some(session) = self.sessions.current() else {
            let text = match self.sessions.last_ended() {
                Some(e) if e.reason == EndReason::Expired => format!(
                    "[Gatehouse] The session ended at {}. Ask the user to start a new session in Gatehouse.",
                    local_hhmm(e.at)
                ),
                _ => messages::NO_SESSION.to_owned(),
            };
            return Err(Done::error(text, "refused_no_session", Some("no_session")));
        };
        let Some(profile) = self.profiles.get_active(&session.profile_id).await else {
            self.sessions.profile_archived(&session.profile_id);
            return Err(Done::error(
                messages::NO_SESSION,
                "refused_no_session",
                Some("no_session"),
            ));
        };
        let mut stamp = format!(
            "[Gatehouse] profile: {} · {} · ends {}",
            profile.name,
            self.access(&profile),
            local_hhmm(session.ends_at)
        );
        let mut c = conn.lock().unwrap_or_else(|e| e.into_inner());
        if c.last_profile.as_deref().is_some_and(|p| p != profile.id) {
            stamp.push_str(&format!(
                "\n[Gatehouse] The profile changed to {} at {}. Results from earlier calls may no longer apply.",
                profile.name,
                local_hhmm(session.started_at)
            ));
        }
        c.last_profile = Some(profile.id.clone());
        let session = format!(
            "{}@{}",
            session.profile_id,
            session.started_at.timestamp_millis()
        );
        Ok(Ctx {
            profile,
            stamp,
            session,
        })
    }

    /// Writes the call to the audit log. `Err` if it couldn't be written.
    fn record(&self, tool: &str, ctx: Option<&Ctx>, d: &Done, text: &str) -> Result<(), String> {
        tracing::info!(
            tool,
            decision = d.decision,
            reason = d.reason.unwrap_or(""),
            "tool call"
        );
        let counts = d.counts.map(|(a, b)| {
            let (ka, kb) = match tool {
                names::SEARCH => ("examined", "returned"),
                names::LIST_FOLDER => ("listed", "hidden"),
                _ => ("returned", "hidden"),
            };
            BTreeMap::from([(ka.to_owned(), a as u64), (kb.to_owned(), b as u64)])
        });
        let mut entry = Entry {
            tool: Some(tool.to_owned()),
            decision: Some(d.decision.to_owned()),
            reason: d.reason.map(str::to_owned),
            rule_id: d.rule_id.clone(),
            file_ids: d.file_ids.clone(),
            counts,
            query_len: d.query_len.map(|n| n as u64),
            detail: d.detail.clone(),
            service: names::service_of(tool).map(str::to_owned),
            project_ids: d.project_ids.clone(),
            // Titles, not content (Activity handoff 6). A refused Drive
            // item's name is never known to anyone; a Jira name is the key
            // Claude asked for, or an issue the profile can read.
            target_name: match d.decision {
                "allow" | "filtered" => d.name.clone(),
                _ if names::service_of(tool) == Some("jira") => d.name.clone(),
                _ => None,
            },
            ..Entry::event("tool_call")
        };
        if let Some(c) = ctx {
            entry = entry
                .profile(&c.profile.id, &c.profile.name)
                .version(c.profile.version);
            // The live card's "N items read · N blocked".
            let read = d.decision == "allow" && names::READS.contains(&tool);
            self.sessions.note_call(
                &c.session,
                if read { &d.file_ids } else { &[] },
                d.decision == "deny",
            );
        }
        self.audit
            .append_with(
                entry,
                Extras {
                    query: d.query.clone(),
                    received: Some(text.to_owned()),
                    sent: d.sent.clone(),
                },
            )
            .map(|_| ())
    }

    /// Text for `gatehouse_status` (spec 6.1). Works with no session.
    pub async fn status_text(&self) -> String {
        let live = match self.sessions.current() {
            Some(s) => self
                .profiles
                .get_active(&s.profile_id)
                .await
                .map(|p| (s, p)),
            None => None,
        };
        let mut lines = match &live {
            None => vec![
                "[Gatehouse] No active profile.".to_owned(),
                "Session: none. Ask the user to start a session in Gatehouse.".to_owned(),
                "Access: none".to_owned(),
            ],
            Some((s, p)) => vec![
                format!("[Gatehouse] Active profile: {}", p.name),
                format!("Session: ends {}", local_hhmm(s.ends_at)),
                format!("Access: {}", self.access(p)),
            ],
        };
        for s in self.services() {
            lines.extend(s.status_lines(live.as_ref().map(|(_, p)| p)));
        }
        if !self.audit.healthy() {
            lines.push(
                "Audit log: can't be written, so every call is refused. Ask the user to check Gatehouse."
                    .to_owned(),
            );
        }
        lines.join("\n")
    }

    /// "read-only" or "read and edit", for stamps and status: whether any
    /// service lets Claude change anything.
    fn access(&self, p: &Profile) -> &'static str {
        if self.services().iter().any(|s| s.writes(p)) {
            "read and edit"
        } else {
            "read-only"
        }
    }
}

/// A call to a service the live profile doesn't include. Nothing is looked
/// up.
fn not_in_profile(service: &dyn Service, profile: &Profile) -> Done {
    Done::error(
        format!(
            "[Gatehouse] {} isn't in the active profile ({}), so this call is refused. Call gatehouse_status to see what the profile includes; the user can add {} to it or start another profile in Gatehouse.",
            service.display_name(),
            profile.name,
            service.display_name()
        ),
        "deny",
        Some("service_not_in_profile"),
    )
}

mod drive;
mod jira;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod jira_tests;
