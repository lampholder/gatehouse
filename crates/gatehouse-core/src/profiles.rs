//! Profiles and `profiles.json` (spec 10).
//!
//! The store is the only writer. Every save is validated and its rules
//! tidied ([`policy::normalise`]) here, whatever the UI sent. If the file
//! can't be read, the store refuses to write rather than replace it, and
//! says why.
//!
//! **Versions.** Every profile has a version number, 1 when it's made. A
//! save that changes anything makes the next one; a save that changes
//! nothing doesn't. Every version is appended to `profile-history.jsonl`
//! (one profile per line, mode 0600), which is never rewritten, so old
//! versions stay after later saves. Restoring an old version saves its
//! content as a new version. `profiles.json` is written first; a version
//! that couldn't be appended is appended at the next save or start.
//!
//! **Archiving.** Profiles are never deleted, so every version the audit
//! log names can still be opened. Archiving is a new version with
//! `archived` set: the profile can't be started, saved or restored until
//! it's unarchived (another new version). A profile in the history but not
//! in `profiles.json` (deleted by a Gatehouse from before archiving) comes
//! back at start-up, archived, as a new version of its newest one.

use std::collections::HashSet;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::policy::{self, Rule};

pub const FILE_NAME: &str = "profiles.json";
pub const HISTORY_FILE_NAME: &str = "profile-history.jsonl";
/// `profiles.json`'s format. Version 1 had Drive's rules and edit
/// settings at the top of each profile; version 2 has them under
/// `services.drive`. A version 1 file is read, backed up as
/// [`V1_BACKUP_NAME`] and rewritten. History lines aren't rewritten: they're
/// read in either shape.
const VERSION: u32 = 2;
pub const V1_BACKUP_NAME: &str = "profiles.v1.json";
pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_RULES: usize = 500;

/// Default session length (spec 9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionLength {
    #[serde(rename = "30m")]
    HalfHour,
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "4h")]
    FourHours,
    /// Until 18:00 local time.
    #[serde(rename = "until_18")]
    UntilSix,
}

/// A profile is a task, not a service: one session, clock and audit trail,
/// whichever services it includes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ProfileIn")]
pub struct Profile {
    pub id: String,
    /// 1 for a new profile; one more for each save that changed it.
    pub version: u32,
    pub name: String,
    pub default_length: SessionLength,
    pub services: Services,
    pub created_at: String,
    pub updated_at: String,
    /// Kept, with its history, but can't be started or changed until it's
    /// unarchived. Left out of the file while false, so older versions'
    /// lines read the same.
    #[serde(default, skip_serializing_if = "is_false")]
    pub archived: bool,
}

/// What a profile gives Claude in each service.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Services {
    #[serde(default)]
    pub drive: DriveScope,
    /// Absent until the profile includes a Jira project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jira: Option<JiraScope>,
}

impl Services {
    /// Drive only, with these rules and edit settings.
    pub fn drive_only(rules: Vec<Rule>, edits: bool, ask_before_edits: bool) -> Self {
        Self {
            drive: DriveScope {
                rules,
                access: DriveAccess {
                    edits,
                    ask_before_edits,
                },
            },
            jira: None,
        }
    }
}

/// Jira (Jira handoff 2.2): the projects are the boundary, on one site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "JiraScopeIn")]
pub struct JiraScope {
    pub site: JiraSiteRef,
    /// The projects Claude may read, each with what it may write there
    /// (Jira write handoff 1.1: writing needs reading, so a project only
    /// has write ticks if it's in this list). By id, which never changes;
    /// the key is for display and may be out of date.
    pub projects: Vec<JiraProjectRef>,
    /// Optional JQL applied inside the projects. It can only narrow.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub narrow_jql: String,
    #[serde(default)]
    pub linked: LinkedIssues,
    /// How writing works, wherever a project allows it.
    #[serde(default)]
    pub access: JiraAccess,
}

impl JiraScope {
    /// Whether Claude may write anything anywhere in it.
    pub fn writes(&self) -> bool {
        self.projects.iter().any(JiraProjectRef::writes)
    }

    pub fn project(&self, id: &str) -> Option<&JiraProjectRef> {
        self.projects.iter().find(|p| p.id == id)
    }
}

/// How writing works (Jira write handoff 1.2). Which projects allow what is
/// on each [`JiraProjectRef`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JiraAccess {
    /// The labels Claude may add where a project allows labels. Never
    /// removes or replaces one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default)]
    pub create: CreateRules,
    /// Each new issue, comment and reassignment waits for the user's
    /// approval in the menu bar. Labels don't wait.
    #[serde(default = "yes")]
    pub ask: bool,
    /// What Claude may also do, only with approval. Kept while `ask` is off,
    /// when they all count as off.
    #[serde(default)]
    pub with_approval: WithApproval,
}

impl Default for JiraAccess {
    fn default() -> Self {
        Self {
            labels: Vec::new(),
            create: CreateRules::default(),
            ask: true,
            with_approval: WithApproval::default(),
        }
    }
}

impl JiraAccess {
    /// The approval-only options in force: none while asking is off.
    pub fn approved(&self) -> WithApproval {
        if self.ask {
            self.with_approval
        } else {
            WithApproval::default()
        }
    }
}

/// New issues (Jira write handoff 1.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateRules {
    /// Issue type names Claude may create, such as "Task". Only ones the
    /// target project has can be used.
    #[serde(default = "default_issue_types")]
    pub types: Vec<String>,
    /// New issues per session, at most.
    #[serde(default = "default_max_per_session")]
    pub max_per_session: u32,
}

impl Default for CreateRules {
    fn default() -> Self {
        Self {
            types: default_issue_types(),
            max_per_session: default_max_per_session(),
        }
    }
}

fn default_issue_types() -> Vec<String> {
    vec!["Task".to_owned(), "Bug".to_owned()]
}

fn default_max_per_session() -> u32 {
    5
}

pub const MAX_ISSUES_PER_SESSION: u32 = 50;
pub const MAX_ISSUE_TYPES: usize = 20;

/// What Claude may also do, only with the user's approval of each one
/// (Jira write handoff 1.2). All off unless the user turns them on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WithApproval {
    /// Assign a new issue, to a colleague.
    pub assign_new: bool,
    /// Reassign an existing issue, to a colleague, where Claude can comment.
    /// Never in a service desk.
    pub reassign: bool,
    /// @mention colleagues in new issues and comments.
    pub mention: bool,
    /// Link a new issue to issues Claude can read.
    pub link: bool,
    /// Put a new issue under a parent in a project Claude can create in.
    pub parent: bool,
    /// Priority, components, fix versions and due date, on new issues.
    pub fields: bool,
}

/// A Jira scope as stored: today's per-project permissions, or before them
/// (profiles from Gatehouse 0.8 and older) profile-wide "comments" and
/// "set_labels" switches, which become ticks on every project.
#[derive(Deserialize)]
struct JiraScopeIn {
    site: JiraSiteRef,
    projects: Vec<JiraProjectRef>,
    #[serde(default)]
    narrow_jql: String,
    #[serde(default)]
    linked: LinkedIssues,
    #[serde(default)]
    access: JiraAccessIn,
}

#[derive(Default, Deserialize)]
struct JiraAccessIn {
    #[serde(default)]
    comments: bool,
    #[serde(default)]
    set_labels: bool,
    #[serde(flatten)]
    rest: JiraAccess,
}

impl From<JiraScopeIn> for JiraScope {
    fn from(j: JiraScopeIn) -> Self {
        let mut projects = j.projects;
        for p in &mut projects {
            p.comment |= j.access.comments;
            p.labels |= j.access.set_labels;
        }
        Self {
            site: j.site,
            projects,
            narrow_jql: j.narrow_jql,
            linked: j.linked,
            access: j.access.rest,
        }
    }
}

/// At most this many labels in a profile's allow-list.
pub const MAX_LABELS: usize = 50;

/// A label Jira would accept: no spaces, at most 255 characters.
pub fn valid_label(l: &str) -> bool {
    !l.is_empty()
        && l.chars().count() <= 255
        && !l.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JiraSiteRef {
    pub cloud_id: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JiraProjectRef {
    pub id: String,
    pub key: String,
    /// Claude may comment here (internal notes only in a service desk),
    /// and reassign issues with the Reassign option.
    #[serde(default, skip_serializing_if = "is_false")]
    pub comment: bool,
    /// Claude may add labels from the profile's list here.
    #[serde(default, skip_serializing_if = "is_false")]
    pub labels: bool,
    /// Claude may create issues here. Never in a service desk.
    #[serde(default, skip_serializing_if = "is_false")]
    pub create: bool,
}

impl JiraProjectRef {
    /// Read only: no write ticks.
    pub fn read(id: &str, key: &str) -> Self {
        Self {
            id: id.to_owned(),
            key: key.to_owned(),
            comment: false,
            labels: false,
            create: false,
        }
    }

    pub fn writes(&self) -> bool {
        self.comment || self.labels || self.create
    }
}

/// What Claude sees of linked issues, parents and sub-tasks in projects
/// outside the profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkedIssues {
    /// The key, and nothing else.
    #[default]
    KeyOnly,
    /// Nothing: the link is removed.
    Hide,
}

/// At most this many Jira projects in one profile.
pub const MAX_JIRA_PROJECTS: usize = 200;

/// Google Drive: the rules, and whether Claude may change files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveScope {
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub access: DriveAccess,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveAccess {
    /// Claude may create and change files in scope (phase 6). Never share,
    /// move, trash or delete them.
    #[serde(default)]
    pub edits: bool,
    /// With edits on, each change waits for the user's Allow in Gatehouse.
    #[serde(default = "yes")]
    pub ask_before_edits: bool,
}

impl Default for DriveAccess {
    fn default() -> Self {
        Self {
            edits: false,
            ask_before_edits: true,
        }
    }
}

/// A profile as stored: version 2's `services`, or version 1's Drive
/// fields at the top (`profiles.json` before the move, and old history
/// lines).
#[derive(Deserialize)]
struct ProfileIn {
    id: String,
    #[serde(default = "first_version")]
    version: u32,
    name: String,
    default_length: SessionLength,
    #[serde(default)]
    services: Option<Services>,
    #[serde(default)]
    rules: Vec<Rule>,
    #[serde(default)]
    allow_edits: bool,
    #[serde(default = "yes")]
    ask_before_edits: bool,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    archived: bool,
}

impl From<ProfileIn> for Profile {
    fn from(p: ProfileIn) -> Self {
        let services = p
            .services
            .unwrap_or_else(|| Services::drive_only(p.rules, p.allow_edits, p.ask_before_edits));
        Self {
            id: p.id,
            version: p.version,
            name: p.name,
            default_length: p.default_length,
            services,
            created_at: p.created_at,
            updated_at: p.updated_at,
            archived: p.archived,
        }
    }
}

/// What the UI sends to save: the parts a person can change.
#[derive(Debug, Clone, Deserialize)]
pub struct ProfileEdit {
    pub id: String,
    pub name: String,
    pub default_length: SessionLength,
    pub services: Services,
}

fn yes() -> bool {
    true
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn first_version() -> u32 {
    1
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    profiles: Vec<Profile>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProfileError {
    #[error(
        "Gatehouse couldn't read profiles.json ({0}), so it won't change it. Fix or move the file, then restart Gatehouse."
    )]
    Unreadable(String),
    #[error("That profile doesn't exist any more.")]
    NotFound,
    #[error("That version of the profile isn't in its history.")]
    NoSuchVersion,
    #[error("That profile is archived. Unarchive it first.")]
    Archived,
    #[error("{0}")]
    Invalid(String),
    /// The risk rating would be red; says which three parts combine.
    /// Saving would raise a live profile's rating (rework handoff 6.2).
    #[error(
        "This change raises the rating from {0} to {1}, and the profile is live. What Claude already read stays in open chats, so end the session to save this."
    )]
    RaisesLiveRating(String, String),
    #[error(
        "Gatehouse can't save a profile rated red. It would combine {0}. Remove one of the three to save it."
    )]
    Red(String),
    #[error("Couldn't save profiles.json: {0}")]
    Io(String),
}

/// All profiles, plus why the file couldn't be read, if it couldn't.
#[derive(Debug, Clone, Serialize)]
pub struct ProfileList {
    pub profiles: Vec<Profile>,
    pub error: Option<String>,
}

pub struct ProfileStore {
    /// `profile-history.jsonl`, next to `profiles.json`.
    history: Option<PathBuf>,
    /// `None` keeps everything in memory (tests).
    path: Option<PathBuf>,
    state: Mutex<State>,
}

struct State {
    profiles: Vec<Profile>,
    unreadable: Option<String>,
    /// (id, version) of every line in the history file, so a version is
    /// appended once and a number is never used twice.
    recorded: HashSet<(String, u32)>,
    /// Deleted profiles brought back, archived, at start-up: for the audit
    /// log, once.
    revived: Vec<Profile>,
}

impl ProfileStore {
    /// Reads `profiles.json` from `dir`. With no file, starts with no
    /// profiles. A profile from an older Gatehouse that allowed everything
    /// (`"unrestricted": true`) is dropped, and the file rewritten without it.
    /// A version 1 file is copied to [`V1_BACKUP_NAME`] (unless that's
    /// there already) and rewritten as version 2.
    pub async fn load(dir: Option<PathBuf>) -> Self {
        let path = dir.map(|d| d.join(FILE_NAME));
        let (profiles, unreadable, dropped, v1) = match &path {
            None => (Vec::new(), None, false, None),
            Some(p) => match tokio::fs::read(p).await {
                Ok(bytes) => match parse(&bytes) {
                    Ok(f) => (f.profiles, None, f.dropped, f.v1.then_some(bytes)),
                    Err(e) => {
                        tracing::warn!("profiles.json is unreadable; not touching it");
                        (Vec::new(), Some(e), false, None)
                    }
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    (Vec::new(), None, false, None)
                }
                Err(e) => (Vec::new(), Some(e.to_string()), false, None),
            },
        };
        let mut rewrite = dropped;
        if let (Some(bytes), Some(p)) = (&v1, &path) {
            let backup = p.with_file_name(V1_BACKUP_NAME);
            if backup.exists() {
                rewrite = true;
            } else {
                match crate::fsutil::write_atomic(&backup, bytes).await {
                    Ok(()) => rewrite = true,
                    // Without a backup, leave the old file as it is; it's
                    // read the same either way.
                    Err(e) => tracing::warn!(error = %e, "couldn't back up profiles.json"),
                }
            }
        }
        let history = path.as_ref().map(|p| p.with_file_name(HISTORY_FILE_NAME));
        let past = history.as_deref().map(read_history).unwrap_or_default();
        let recorded = past.iter().map(|p| (p.id.clone(), p.version)).collect();
        let store = Self {
            path,
            history,
            state: Mutex::new(State {
                profiles,
                unreadable,
                recorded,
                revived: Vec::new(),
            }),
        };
        {
            // Profiles from before versions, or a version whose append failed.
            let mut s = store.state.lock().await;
            let current = s.profiles.clone();
            store.record(&mut s, &current);
        }
        store.revive_deleted(past).await;
        if dropped {
            tracing::info!("dropped an unrestricted profile from profiles.json");
        }
        if v1.is_some() && rewrite {
            tracing::info!("moving profiles.json to version 2");
        }
        if rewrite {
            let s = store.state.lock().await;
            if let Err(e) = store.write(&s.profiles).await {
                tracing::warn!(error = %e, "couldn't rewrite profiles.json");
            }
        }
        store
    }

    /// Brings back, archived, every profile the history has but
    /// `profiles.json` doesn't. Only with a readable file: an unreadable one
    /// is never replaced.
    async fn revive_deleted(&self, past: Vec<Profile>) {
        let mut s = self.state.lock().await;
        if s.unreadable.is_some() || self.path.is_none() {
            return;
        }
        let mut newest: Vec<Profile> = Vec::new();
        for p in past {
            if s.profiles.iter().any(|q| q.id == p.id) {
                continue;
            }
            match newest.iter_mut().find(|q| q.id == p.id) {
                Some(q) if q.version >= p.version => {}
                Some(q) => *q = p,
                None => newest.push(p),
            }
        }
        if newest.is_empty() {
            return;
        }
        newest.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        let revived: Vec<Profile> = newest
            .into_iter()
            .map(|p| Profile {
                version: p.version + 1,
                archived: true,
                updated_at: now(),
                ..p
            })
            .collect();
        let mut next = s.profiles.clone();
        next.extend(revived.iter().cloned());
        if let Err(e) = self.write(&next).await {
            tracing::warn!(error = %e, "couldn't bring back deleted profiles");
            return;
        }
        self.record(&mut s, &next);
        s.profiles = next;
        tracing::info!(
            count = revived.len(),
            "brought back deleted profiles, archived"
        );
        s.revived = revived;
    }

    /// The deleted profiles brought back at start-up, once.
    pub async fn take_revived(&self) -> Vec<Profile> {
        std::mem::take(&mut self.state.lock().await.revived)
    }

    pub async fn list(&self) -> ProfileList {
        let s = self.state.lock().await;
        ProfileList {
            profiles: s.profiles.clone(),
            error: s
                .unreadable
                .as_ref()
                .map(|e| ProfileError::Unreadable(e.clone()).to_string()),
        }
    }

    pub async fn get(&self, id: &str) -> Option<Profile> {
        let s = self.state.lock().await;
        s.profiles.iter().find(|p| p.id == id).cloned()
    }

    /// The profile, unless it's archived: what sessions run on.
    pub async fn get_active(&self, id: &str) -> Option<Profile> {
        self.get(id).await.filter(|p| !p.archived)
    }

    /// A new, empty profile, saved straight away.
    pub async fn create(&self) -> Result<Profile, ProfileError> {
        self.create_with(None).await
    }

    /// A new, empty profile with the name the user gave it ("Name this
    /// profile"). The same checks as renaming: not blank, not too long, not
    /// another live profile's name.
    pub async fn create_named(&self, name: &str) -> Result<Profile, ProfileError> {
        let name = valid_name(name)?;
        self.create_with(Some(name)).await
    }

    async fn create_with(&self, name: Option<String>) -> Result<Profile, ProfileError> {
        self.mutate(|profiles| {
            let name = match name {
                Some(n) if name_taken(profiles, None, &n) => {
                    return Err(ProfileError::Invalid(format!(
                        "There's already a profile called \"{n}\"."
                    )));
                }
                Some(n) => n,
                None => unique_name(profiles, "New profile"),
            };
            let p = Profile {
                id: new_id("p"),
                version: 1,
                name,
                default_length: SessionLength::Hour,
                services: Services::default(),
                created_at: now(),
                updated_at: now(),
                archived: false,
            };
            profiles.push(p.clone());
            Ok(p)
        })
        .await
    }

    /// Saves changes to an existing profile. Returns it as stored, with its
    /// rules tidied.
    pub async fn save(&self, edit: ProfileEdit) -> Result<Profile, ProfileError> {
        let next_version = self.next_version(&edit.id).await;
        self.mutate(|profiles| {
            match profiles.iter().find(|p| p.id == edit.id) {
                None => return Err(ProfileError::NotFound),
                Some(p) if p.archived => return Err(ProfileError::Archived),
                Some(_) => {}
            }
            let name = valid_name(&edit.name)?;
            if name_taken(profiles, Some(&edit.id), &name) {
                return Err(ProfileError::Invalid(format!(
                    "There's already a profile called \"{name}\"."
                )));
            }
            let p = profiles
                .iter_mut()
                .find(|p| p.id == edit.id)
                .ok_or(ProfileError::NotFound)?;
            let services = valid_services(edit.services)?;
            if p.services == services {
                // A rename isn't a new version (rework handoff 5.1): the
                // name lives on the profile. Older versions keep the name
                // they were saved with.
                if p.name != name || p.default_length != edit.default_length {
                    p.name = name;
                    p.default_length = edit.default_length;
                    p.updated_at = now();
                }
                return Ok(p.clone());
            }
            p.name = name;
            p.default_length = edit.default_length;
            p.services = services;
            p.version = next_version;
            p.updated_at = now();
            Ok(p.clone())
        })
        .await
    }

    /// A copy named "<name> (copy)", saved straight away. An archived
    /// profile can be copied; the copy isn't archived.
    pub async fn duplicate(&self, id: &str) -> Result<Profile, ProfileError> {
        self.mutate(|profiles| {
            let src = profiles
                .iter()
                .find(|p| p.id == id)
                .ok_or(ProfileError::NotFound)?;
            let base: String = src.name.chars().take(MAX_NAME_CHARS - 7).collect();
            let p = Profile {
                id: new_id("p"),
                version: 1,
                name: unique_name(profiles, &format!("{base} (copy)")),
                services: Services {
                    drive: DriveScope {
                        rules: src
                            .services
                            .drive
                            .rules
                            .iter()
                            .map(|r| Rule {
                                id: new_id("r"),
                                ..r.clone()
                            })
                            .collect(),
                        ..src.services.drive.clone()
                    },
                    jira: src.services.jira.clone(),
                },
                created_at: now(),
                updated_at: now(),
                archived: false,
                ..src.clone()
            };
            profiles.push(p.clone());
            Ok(p)
        })
        .await
    }

    /// Archives or unarchives the profile, as a new version. Doing what's
    /// already done changes nothing. Unarchiving renames it ("Research 2")
    /// if another profile has its name now.
    pub async fn set_archived(&self, id: &str, archived: bool) -> Result<Profile, ProfileError> {
        let next_version = self.next_version(id).await;
        self.mutate(|profiles| {
            let i = profiles
                .iter()
                .position(|p| p.id == id)
                .ok_or(ProfileError::NotFound)?;
            if profiles[i].archived == archived {
                return Ok(profiles[i].clone());
            }
            if !archived {
                let others: Vec<Profile> =
                    profiles.iter().filter(|p| p.id != id).cloned().collect();
                profiles[i].name = unique_name(&others, &profiles[i].name);
            }
            let p = &mut profiles[i];
            p.archived = archived;
            p.version = next_version;
            p.updated_at = now();
            Ok(p.clone())
        })
        .await
    }

    /// Every saved version of a profile, newest first.
    pub async fn history(&self, id: &str) -> Vec<Profile> {
        let Some(path) = self.history.clone() else {
            return Vec::new();
        };
        let _hold = self.state.lock().await;
        let mut versions: Vec<Profile> = read_history(&path)
            .into_iter()
            .filter(|p| p.id == id)
            .collect();
        versions.sort_by_key(|p| std::cmp::Reverse(p.version));
        versions.dedup_by_key(|p| p.version);
        versions
    }

    /// Saves an old version's content as the profile's next version.
    pub async fn restore(&self, id: &str, version: u32) -> Result<Profile, ProfileError> {
        let old = self
            .history(id)
            .await
            .into_iter()
            .find(|p| p.version == version)
            .ok_or(ProfileError::NoSuchVersion)?;
        self.save(ProfileEdit {
            name: self.get(id).await.map(|p| p.name).unwrap_or(old.name),
            id: old.id,
            default_length: old.default_length,
            services: old.services,
        })
        .await
    }

    /// One more than any version the profile has had.
    async fn next_version(&self, id: &str) -> u32 {
        let s = self.state.lock().await;
        let current = s.profiles.iter().find(|p| p.id == id).map(|p| p.version);
        let recorded = s
            .recorded
            .iter()
            .filter(|(i, _)| i == id)
            .map(|(_, v)| *v)
            .max();
        current.max(recorded).unwrap_or(0) + 1
    }

    /// Appends the versions in `profiles` the history doesn't have yet. A
    /// failure is logged and tried again next time.
    fn record(&self, s: &mut State, profiles: &[Profile]) {
        let Some(path) = &self.history else { return };
        let new: Vec<&Profile> = profiles
            .iter()
            .filter(|p| !s.recorded.contains(&(p.id.clone(), p.version)))
            .collect();
        if new.is_empty() {
            return;
        }
        match append_history(path, &new) {
            Ok(()) => {
                for p in new {
                    s.recorded.insert((p.id.clone(), p.version));
                }
            }
            Err(e) => tracing::warn!(error = %e, "couldn't append to profile-history.jsonl"),
        }
    }

    /// Applies `f` to a copy, writes it, and only then keeps it.
    async fn mutate<T>(
        &self,
        f: impl FnOnce(&mut Vec<Profile>) -> Result<T, ProfileError>,
    ) -> Result<T, ProfileError> {
        let mut s = self.state.lock().await;
        if let Some(e) = &s.unreadable {
            return Err(ProfileError::Unreadable(e.clone()));
        }
        let mut next = s.profiles.clone();
        let out = f(&mut next)?;
        self.write(&next)
            .await
            .map_err(|e| ProfileError::Io(e.to_string()))?;
        self.record(&mut s, &next);
        s.profiles = next;
        Ok(out)
    }

    async fn write(&self, profiles: &[Profile]) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = File {
            version: VERSION,
            profiles: profiles.to_vec(),
        };
        let json = serde_json::to_vec_pretty(&file).expect("profiles serialise");
        crate::fsutil::write_atomic(path, &json).await
    }
}

struct Parsed {
    profiles: Vec<Profile>,
    /// Unrestricted profiles were left out.
    dropped: bool,
    /// The file is version 1.
    v1: bool,
}

fn parse(bytes: &[u8]) -> Result<Parsed, String> {
    #[derive(Deserialize)]
    struct Version {
        version: u32,
    }
    let v: Version = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if v.version != VERSION && v.version != 1 {
        return Err(format!(
            "version {} isn't one this Gatehouse knows",
            v.version
        ));
    }
    let mut raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut dropped = false;
    if let Some(list) = raw.get_mut("profiles").and_then(|p| p.as_array_mut()) {
        let before = list.len();
        list.retain(|p| p.get("unrestricted") != Some(&serde_json::Value::Bool(true)));
        dropped = list.len() != before;
    }
    let file: File = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    Ok(Parsed {
        profiles: file.profiles,
        dropped,
        v1: v.version == 1,
    })
}

/// Every profile version in the history file. Lines that don't parse are
/// skipped: the history is a record, and one bad line shouldn't hide the
/// rest.
fn read_history(path: &Path) -> Vec<Profile> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            serde_json::from_str(l)
                .inspect_err(|e| tracing::warn!(error = %e, "skipping a profile-history line"))
                .ok()
        })
        .collect()
}

fn append_history(path: &Path, profiles: &[&Profile]) -> std::io::Result<()> {
    let mut text = String::new();
    for p in profiles {
        text.push_str(&serde_json::to_string(p).map_err(std::io::Error::other)?);
        text.push('\n');
    }
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_data()
}

fn valid_name(name: &str) -> Result<String, ProfileError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ProfileError::Invalid("Give the profile a name.".into()));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(ProfileError::Invalid(format!(
            "Profile names can be at most {MAX_NAME_CHARS} characters."
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(ProfileError::Invalid(
            "Profile names can't contain line breaks or control characters.".into(),
        ));
    }
    Ok(name.to_owned())
}

fn valid_services(mut services: Services) -> Result<Services, ProfileError> {
    services.drive.rules = valid_rules(std::mem::take(&mut services.drive.rules))?;
    services.jira = match services.jira.take() {
        Some(j) => valid_jira(j)?,
        None => None,
    };
    Ok(services)
}

/// A Jira scope with nothing in it is no scope.
fn valid_jira(mut j: JiraScope) -> Result<Option<JiraScope>, ProfileError> {
    let bad = |m: &str| Err(ProfileError::Invalid(m.to_owned()));
    if j.site.cloud_id.trim().is_empty() {
        return bad("The Jira site is missing.");
    }
    if j.projects.len() > MAX_JIRA_PROJECTS {
        return Err(ProfileError::Invalid(format!(
            "A profile can have at most {MAX_JIRA_PROJECTS} Jira projects."
        )));
    }
    for p in &j.projects {
        if p.id.is_empty() || p.id.len() > 20 || !p.id.bytes().all(|b| b.is_ascii_digit()) {
            return bad("A Jira project's id isn't valid.");
        }
    }
    let mut seen = HashSet::new();
    j.projects.retain(|p| seen.insert(p.id.clone()));
    j.narrow_jql = j.narrow_jql.trim().to_owned();
    if !j.narrow_jql.is_empty() {
        match crate::jira::jql::split(&j.narrow_jql, crate::jira::jql::MAX_NARROW_CHARS) {
            Ok(split) if split.order.is_empty() => {}
            Ok(_) => return bad("The narrowing search can't have ORDER BY."),
            Err(e) => {
                return Err(ProfileError::Invalid(format!("The narrowing search: {e}")));
            }
        }
    }
    let mut seen = HashSet::new();
    j.access.labels = std::mem::take(&mut j.access.labels)
        .into_iter()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty() && seen.insert(l.clone()))
        .collect();
    if j.access.labels.len() > MAX_LABELS {
        return Err(ProfileError::Invalid(format!(
            "Set labels can allow at most {MAX_LABELS} labels."
        )));
    }
    if let Some(l) = j.access.labels.iter().find(|l| !valid_label(l)) {
        return Err(ProfileError::Invalid(format!(
            "\"{l}\" isn't a label Jira accepts: labels have no spaces."
        )));
    }
    if j.projects.iter().any(|p| p.labels) {
        if j.access.labels.is_empty() {
            return bad("Adding labels needs at least one label Claude may add.");
        }
        if crate::jira::jql::mentions_labels(&j.narrow_jql) {
            return bad(
                "Set labels isn't available while the narrowing search uses labels: Claude could label issues into its own reach.",
            );
        }
    }
    let c = &mut j.access.create;
    let mut seen = HashSet::new();
    c.types = std::mem::take(&mut c.types)
        .into_iter()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty() && seen.insert(t.to_lowercase()))
        .collect();
    if c.types.len() > MAX_ISSUE_TYPES {
        return Err(ProfileError::Invalid(format!(
            "New issues can allow at most {MAX_ISSUE_TYPES} issue types."
        )));
    }
    if c.types
        .iter()
        .any(|t| t.chars().count() > 60 || t.chars().any(char::is_control))
    {
        return bad("An issue type's name isn't valid.");
    }
    if !(1..=MAX_ISSUES_PER_SESSION).contains(&c.max_per_session) {
        return Err(ProfileError::Invalid(format!(
            "New issues per session must be between 1 and {MAX_ISSUES_PER_SESSION}."
        )));
    }
    if j.projects.iter().any(|p| p.create) && c.types.is_empty() {
        return bad("Creating issues needs at least one issue type.");
    }
    Ok((!j.projects.is_empty() || !j.narrow_jql.is_empty()).then_some(j))
}

fn valid_rules(rules: Vec<Rule>) -> Result<Vec<Rule>, ProfileError> {
    if rules.len() > MAX_RULES {
        return Err(ProfileError::Invalid(format!(
            "A profile can have at most {MAX_RULES} rules."
        )));
    }
    for r in &rules {
        if r.id.is_empty() || r.target_id.is_empty() {
            return Err(ProfileError::Invalid(
                "A rule is missing its target.".into(),
            ));
        }
        if r.ancestor_ids.iter().any(|a| a == &r.target_id) {
            return Err(ProfileError::Invalid("A rule is inside itself.".into()));
        }
    }
    Ok(policy::normalise(rules))
}

/// `base`, or `base 2`, `base 3`… if a profile that isn't archived has it.
/// Whether a live profile other than `except` is called `name` (case
/// ignored).
fn name_taken(profiles: &[Profile], except: Option<&str>, name: &str) -> bool {
    profiles
        .iter()
        .any(|p| Some(p.id.as_str()) != except && !p.archived && p.name.eq_ignore_ascii_case(name))
}

fn unique_name(profiles: &[Profile], base: &str) -> String {
    let taken = |n: &str| {
        profiles
            .iter()
            .any(|p| !p.archived && p.name.eq_ignore_ascii_case(n))
    };
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|i| format!("{base} {i}"))
        .find(|n| !taken(n))
        .expect("some number is free")
}

/// `p_` or `r_` and 128 random bits in hex.
pub fn new_id(prefix: &str) -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("the OS has random numbers");
    format!("{prefix}_{:032x}", u128::from_le_bytes(b))
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Effect, TargetKind};

    fn rule(target: &str, effect: Effect, ancestors: &[&str]) -> Rule {
        Rule {
            id: new_id("r"),
            target_id: target.into(),
            target_kind: TargetKind::Folder,
            effect,
            display_path: format!("Drive › {target}"),
            drive_id: Some("d".into()),
            ancestor_ids: ancestors.iter().map(|s| s.to_string()).collect(),
            via_shortcut: false,
        }
    }

    fn edit(p: &Profile) -> ProfileEdit {
        ProfileEdit {
            id: p.id.clone(),
            name: p.name.clone(),
            default_length: p.default_length,
            services: p.services.clone(),
        }
    }

    async fn store(dir: &tempfile::TempDir) -> ProfileStore {
        ProfileStore::load(Some(dir.path().to_owned())).await
    }

    #[tokio::test]
    async fn first_run_has_no_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let list = s.list().await;
        assert_eq!(list.error, None);
        assert!(list.profiles.is_empty());
        // Nothing to write yet.
        assert!(!dir.path().join(FILE_NAME).exists());
    }

    #[test]
    fn profile_wide_jira_switches_become_ticks_on_every_project() {
        // A profile saved by Gatehouse 0.8: comments and labels were on for
        // the whole profile.
        let old = serde_json::json!({
            "site": {"cloud_id": "c", "url": "https://example.atlassian.net"},
            "projects": [{"id": "1", "key": "A"}, {"id": "2", "key": "B"}],
            "access": {"comments": true, "set_labels": false, "labels": ["x"]}
        });
        let j: JiraScope = serde_json::from_value(old).unwrap();
        assert!(
            j.projects
                .iter()
                .all(|p| p.comment && !p.labels && !p.create)
        );
        assert_eq!(j.access.labels, ["x"]);
        // Asking is on, and nothing is allowed only with approval.
        assert!(j.access.ask);
        assert_eq!(j.access.with_approval, WithApproval::default());
        assert_eq!(j.access.create, CreateRules::default());
        // Written in today's shape, and read back the same.
        let v = serde_json::to_value(&j).unwrap();
        assert!(v["access"].get("comments").is_none());
        assert_eq!(v["projects"][0]["comment"], true);
        assert_eq!(serde_json::from_value::<JiraScope>(v).unwrap(), j);
        // With asking off, the approval-only options count as off.
        let mut a = j.access.clone();
        a.with_approval.mention = true;
        assert!(a.approved().mention);
        a.ask = false;
        assert!(!a.approved().mention);
    }

    #[tokio::test]
    async fn a_new_profile_takes_the_name_given() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create_named("  Product research ").await.unwrap();
        assert_eq!((p.name.as_str(), p.version), ("Product research", 1));
        assert!(p.services.drive.rules.is_empty());
        // Checked like a rename; nothing is created when it fails.
        for bad in ["", "   ", "product RESEARCH", "a\nb"] {
            assert!(
                matches!(s.create_named(bad).await, Err(ProfileError::Invalid(_))),
                "{bad:?}"
            );
        }
        assert_eq!(s.list().await.profiles.len(), 1);
    }

    #[tokio::test]
    async fn an_old_unrestricted_profile_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let kept = s.create().await.unwrap();
        drop(s);
        // Add an "Everything I can open" profile as an older Gatehouse wrote it.
        let path = dir.path().join(FILE_NAME);
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut old = json["profiles"][0].clone();
        old["id"] = "p_old".into();
        old["name"] = "Everything I can open".into();
        old["unrestricted"] = true.into();
        json["profiles"].as_array_mut().unwrap().push(old);
        json["profiles"][0]["unrestricted"] = false.into();
        std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();

        let s = store(&dir).await;
        let list = s.list().await;
        assert_eq!(list.error, None);
        assert_eq!(list.profiles, vec![kept]);
        // ...and gone from disk too.
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("p_old"));
        assert!(!text.contains("unrestricted"));
    }

    #[tokio::test]
    async fn profiles_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        assert_eq!(p.name, "New profile");
        assert_eq!(p.default_length, SessionLength::Hour);
        let mut e = edit(&p);
        e.name = "  Product research ".into();
        e.default_length = SessionLength::UntilSix;
        e.services.drive.rules = vec![
            rule("d", Effect::Include, &[]),
            rule("f", Effect::Exclude, &["d"]),
        ];
        let saved = s.save(e).await.unwrap();
        assert_eq!(saved.name, "Product research");
        drop(s);

        let s = store(&dir).await;
        let list = s.list().await;
        assert_eq!(list.profiles.len(), 1);
        assert_eq!(s.get(&p.id).await.unwrap(), saved);
        // On disk, private.
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(dir.path().join(FILE_NAME)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join(FILE_NAME)).unwrap()).unwrap();
        assert_eq!(json["version"], 2);
        let p0 = &json["profiles"][0];
        assert_eq!(p0["default_length"], "until_18");
        let drive = &p0["services"]["drive"];
        assert_eq!(drive["rules"][1]["effect"], "exclude");
        assert_eq!(drive["rules"][1]["target_kind"], "folder");
        assert_eq!(drive["access"]["edits"], false);
        assert!(p0.get("rules").is_none() && p0.get("allow_edits").is_none());
    }

    #[tokio::test]
    async fn save_tidies_rules_whatever_the_ui_sent() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let mut e = edit(&p);
        e.services.drive.rules = vec![
            rule("d", Effect::Include, &[]),
            rule("f", Effect::Include, &["d"]), // redundant
            rule("x", Effect::Exclude, &[]),    // excludes nothing
        ];
        let saved = s.save(e).await.unwrap();
        assert_eq!(saved.services.drive.rules.len(), 1);
        assert_eq!(saved.services.drive.rules[0].target_id, "d");
    }

    #[tokio::test]
    async fn bad_saves_are_refused_and_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let other = s.create().await.unwrap();
        assert_eq!(other.name, "New profile 2");

        let try_save = |f: fn(&mut ProfileEdit)| {
            let mut e = edit(&p);
            f(&mut e);
            s.save(e)
        };
        for (f, why) in [
            (
                (|e: &mut ProfileEdit| e.name = "   ".into()) as fn(&mut ProfileEdit),
                "a name",
            ),
            (|e| e.name = "x".repeat(81), "at most 80"),
            (|e| e.name = "a\nb".into(), "line breaks"),
            (|e| e.name = "new profile 2".into(), "already a profile"),
            (
                |e| e.services.drive.rules = vec![rule("", Effect::Include, &[])],
                "missing",
            ),
            (
                |e| e.services.drive.rules = vec![rule("a", Effect::Include, &["a"])],
                "inside itself",
            ),
            (
                |e| {
                    e.services.drive.rules = (0..501)
                        .map(|i| rule(&format!("t{i}"), Effect::Include, &[]))
                        .collect()
                },
                "at most 500",
            ),
            (|e| e.id = "p_nope".into(), "doesn't exist"),
        ] {
            let err = try_save(f).await.unwrap_err().to_string();
            assert!(err.contains(why), "{err} should mention {why}");
        }
        assert_eq!(s.get(&p.id).await.unwrap(), p);
    }

    #[tokio::test]
    async fn duplicate_copies_rules_with_new_ids() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let mut e = edit(&p);
        e.name = "Research".into();
        e.services.drive.rules = vec![rule("d", Effect::Include, &[])];
        let p = s.save(e).await.unwrap();

        let copy = s.duplicate(&p.id).await.unwrap();
        assert_eq!(copy.name, "Research (copy)");
        assert_ne!(copy.id, p.id);
        assert_eq!(copy.services.drive.rules[0].target_id, "d");
        assert_ne!(
            copy.services.drive.rules[0].id,
            p.services.drive.rules[0].id
        );
        assert_eq!(s.duplicate(&p.id).await.unwrap().name, "Research (copy) 2");
    }

    #[tokio::test]
    async fn archiving_is_a_version_and_freezes_the_profile() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let mut e = edit(&p);
        e.name = "Research".into();
        e.services.drive.access.edits = true;
        let v2 = s.save(e).await.unwrap();
        let v3 = s.set_archived(&p.id, true).await.unwrap();
        assert_eq!((v3.version, v3.archived), (3, true));
        // Twice is once.
        assert_eq!(s.set_archived(&p.id, true).await.unwrap(), v3);
        assert_eq!(s.get_active(&p.id).await, None);
        assert_eq!(s.get(&p.id).await, Some(v3.clone()));
        // Frozen: no saves, no restores. Copies are allowed, and aren't archived.
        assert_eq!(s.save(edit(&v2)).await, Err(ProfileError::Archived));
        assert_eq!(s.restore(&p.id, 1).await, Err(ProfileError::Archived));
        let copy = s.duplicate(&p.id).await.unwrap();
        assert_eq!(
            (copy.name.as_str(), copy.archived),
            ("Research (copy)", false)
        );
        // Its name is free while it's archived...
        let other = s.create().await.unwrap();
        let mut e = edit(&other);
        e.name = "research".into();
        s.save(e).await.unwrap();
        // ...so unarchiving renames it.
        let v4 = s.set_archived(&p.id, false).await.unwrap();
        assert_eq!(
            (v4.version, v4.archived, v4.name.as_str()),
            (4, false, "Research 2")
        );
        assert_eq!(s.history(&p.id).await.len(), 4);
        // Survives a restart; the flag isn't written while false.
        drop(s);
        let s = store(&dir).await;
        assert_eq!(s.get(&p.id).await, Some(v4));
        let text = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        assert!(!text.contains("archived"));
        assert!(
            std::fs::read_to_string(dir.path().join(HISTORY_FILE_NAME))
                .unwrap()
                .contains(r#""archived":true"#)
        );
    }

    #[tokio::test]
    async fn a_rename_is_not_a_version_and_restores_keep_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let mut e = edit(&p);
        e.name = "Research".into();
        let renamed = s.save(e.clone()).await.unwrap();
        assert_eq!((renamed.version, renamed.name.as_str()), (1, "Research"));
        e.services.drive.access.edits = true;
        let v2 = s.save(e.clone()).await.unwrap();
        assert_eq!(v2.version, 2);
        e.name = "Research 2".into();
        assert_eq!(s.save(e).await.unwrap().version, 2);
        let v3 = s.restore(&p.id, 1).await.unwrap();
        assert_eq!((v3.version, v3.name.as_str()), (3, "Research 2"));
        assert!(!v3.services.drive.access.edits);
        // Survives a reload.
        drop(s);
        let s = store(&dir).await;
        assert_eq!(s.get(&p.id).await.unwrap().name, "Research 2");
    }

    #[tokio::test]
    async fn deleted_profiles_come_back_archived() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let gone = s.create().await.unwrap();
        let mut e = edit(&gone);
        e.name = "Old research".into();
        e.services.drive.access.edits = true;
        s.save(e).await.unwrap();
        let kept = s.create().await.unwrap();
        drop(s);
        // As an older Gatehouse left it: deleted from profiles.json, still in
        // the history.
        let path = dir.path().join(FILE_NAME);
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        json["profiles"]
            .as_array_mut()
            .unwrap()
            .retain(|p| p["id"] != gone.id.as_str());
        std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();

        let s = store(&dir).await;
        let back = s.get(&gone.id).await.unwrap();
        assert_eq!(
            (back.version, back.archived, back.name.as_str()),
            (3, true, "Old research")
        );
        assert_eq!(s.list().await.profiles.len(), 2);
        assert_eq!(s.get(&kept.id).await.unwrap(), kept);
        assert_eq!(s.take_revived().await, vec![back.clone()]);
        assert!(s.take_revived().await.is_empty());
        // Once only: the next start finds it in profiles.json.
        drop(s);
        let s = store(&dir).await;
        assert_eq!(s.get(&gone.id).await, Some(back));
        assert!(s.take_revived().await.is_empty());
        assert_eq!(s.history(&gone.id).await.len(), 3);
    }

    /// A profile as Gatehouse 0.4 wrote it.
    fn v1_profile(id: &str, version: u32, edits: bool) -> serde_json::Value {
        serde_json::json!({
            "id": id, "version": version, "name": format!("Old {id}"),
            "allow_edits": edits, "ask_before_edits": false,
            "default_length": "4h",
            "rules": [rule("d", Effect::Include, &[])],
            "created_at": "2026-11-01T09:00:00Z", "updated_at": "2026-11-02T09:00:00Z"
        })
    }

    #[tokio::test]
    async fn a_version_1_file_moves_to_version_2_with_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let old = serde_json::to_vec_pretty(&serde_json::json!({
            "version": 1,
            "profiles": [v1_profile("p_a", 3, true)]
        }))
        .unwrap();
        std::fs::write(&path, &old).unwrap();
        // Its history, in the old shape too.
        let history = dir.path().join(HISTORY_FILE_NAME);
        let lines: Vec<String> = [v1_profile("p_a", 2, false), v1_profile("p_a", 3, true)]
            .iter()
            .map(|v| v.to_string())
            .collect();
        std::fs::write(&history, lines.join("\n") + "\n").unwrap();

        let s = store(&dir).await;
        let p = s.get("p_a").await.unwrap();
        // Same version: the format changed, not the profile.
        assert_eq!(p.version, 3);
        assert_eq!(p.default_length, SessionLength::FourHours);
        assert_eq!(p.services.drive.rules.len(), 1);
        assert_eq!(
            p.services.drive.access,
            DriveAccess {
                edits: true,
                ask_before_edits: false
            }
        );
        assert_eq!(std::fs::read(dir.path().join(V1_BACKUP_NAME)).unwrap(), old);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(json["version"], 2);
        assert_eq!(
            json["profiles"][0]["services"]["drive"]["access"]["edits"],
            true
        );
        // Old history lines still read, and nothing was appended for them.
        let h = s.history("p_a").await;
        assert_eq!(h.iter().map(|p| p.version).collect::<Vec<_>>(), [3, 2]);
        assert!(!h[1].services.drive.access.edits);
        assert_eq!(
            std::fs::read_to_string(&history).unwrap().lines().count(),
            2
        );
        // Restoring an old-shape version works, as a new version.
        let r = s.restore("p_a", 2).await.unwrap();
        assert_eq!((r.version, r.services.drive.access.edits), (4, false));

        // The next start leaves the backup alone.
        drop(s);
        std::fs::write(dir.path().join(V1_BACKUP_NAME), b"kept").unwrap();
        let _ = store(&dir).await;
        assert_eq!(
            std::fs::read(dir.path().join(V1_BACKUP_NAME)).unwrap(),
            b"kept"
        );
    }

    fn jira(ids: &[&str]) -> JiraScope {
        JiraScope {
            site: JiraSiteRef {
                cloud_id: "cloud-1".into(),
                url: "https://example.atlassian.net".into(),
            },
            projects: ids
                .iter()
                .map(|id| JiraProjectRef::read(id, &format!("K{id}")))
                .collect(),
            narrow_jql: String::new(),
            linked: LinkedIssues::KeyOnly,
            access: Default::default(),
        }
    }

    #[tokio::test]
    async fn jira_scopes_are_checked_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let mut e = edit(&p);
        e.services.jira = Some(jira(&["10001", "10001", "10002"]));
        let saved = s.save(e.clone()).await.unwrap();
        let j = saved.services.jira.clone().unwrap();
        // Duplicates go.
        assert_eq!(j.projects.len(), 2);
        assert_eq!(saved.version, 2);

        let mut bad = e.clone();
        bad.services.jira.as_mut().unwrap().projects[0].id = "10001 OR 1".into();
        assert!(matches!(s.save(bad).await, Err(ProfileError::Invalid(_))));
        for narrow in ["a) OR (b", "status = Done ORDER BY key", "\"x"] {
            let mut bad = e.clone();
            bad.services.jira.as_mut().unwrap().narrow_jql = narrow.into();
            assert!(
                matches!(s.save(bad).await, Err(ProfileError::Invalid(_))),
                "{narrow}"
            );
        }
        let mut ok = e.clone();
        ok.services.jira.as_mut().unwrap().narrow_jql = "  status != Done ".into();
        let saved = s.save(ok).await.unwrap();
        assert_eq!(saved.services.jira.unwrap().narrow_jql, "status != Done");

        // An empty Jira scope is no Jira scope.
        let mut empty = e.clone();
        empty.services.jira = Some(jira(&[]));
        assert_eq!(s.save(empty).await.unwrap().services.jira, None);

        // On disk, a profile without Jira has no jira key at all.
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join(FILE_NAME)).unwrap()).unwrap();
        assert!(json["profiles"][0]["services"].get("jira").is_none());
    }

    #[tokio::test]
    async fn an_unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        for bad in [&b"{not json"[..], br#"{"version": 3, "profiles": []}"#] {
            std::fs::write(&path, bad).unwrap();
            let s = store(&dir).await;
            let list = s.list().await;
            assert!(list.profiles.is_empty());
            assert!(list.error.unwrap().contains("won't change it"));
            assert!(matches!(s.create().await, Err(ProfileError::Unreadable(_))));
            assert_eq!(std::fs::read(&path).unwrap(), bad);
        }
    }

    #[test]
    fn ids_are_random_and_prefixed() {
        let a = new_id("p");
        assert!(a.starts_with("p_") && a.len() == 34);
        assert_ne!(a, new_id("p"));
    }

    fn history_lines(dir: &tempfile::TempDir) -> Vec<(String, u32)> {
        read_history(&dir.path().join(HISTORY_FILE_NAME))
            .into_iter()
            .map(|p| (p.id, p.version))
            .collect()
    }

    #[tokio::test]
    async fn each_change_is_a_new_version_and_old_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        assert_eq!(p.version, 1);
        // Saving with nothing changed keeps the version.
        let same = s.save(edit(&p)).await.unwrap();
        assert_eq!((same.version, &same.updated_at), (1, &p.updated_at));
        let mut e = edit(&p);
        e.services.drive.rules = vec![rule("f1", Effect::Include, &[])];
        let v2 = s.save(e).await.unwrap();
        assert_eq!(v2.version, 2);
        let mut e = edit(&v2);
        e.services.drive.access.edits = true;
        let v3 = s.save(e).await.unwrap();
        assert_eq!(v3.version, 3);
        let h = s.history(&p.id).await;
        assert_eq!(h.iter().map(|p| p.version).collect::<Vec<_>>(), [3, 2, 1]);
        assert_eq!(h[1], v2);
        assert!(h[2].services.drive.rules.is_empty());
        // The file is private and only ever appended to.
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(dir.path().join(HISTORY_FILE_NAME)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(history_lines(&dir).len(), 3);
        // History outlives a restart.
        drop(s);
        let s = store(&dir).await;
        assert_eq!(s.history(&p.id).await.len(), 3);
    }

    #[tokio::test]
    async fn restoring_saves_the_old_content_as_a_new_version() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let mut e = edit(&p);
        e.services.drive.rules = vec![rule("f1", Effect::Include, &[])];
        e.name = "Research".into();
        let v2 = s.save(e).await.unwrap();
        let mut e = edit(&v2);
        e.services.drive.rules = vec![rule("f2", Effect::Include, &[])];
        s.save(e).await.unwrap();
        let v4 = s.restore(&p.id, 2).await.unwrap();
        assert_eq!(v4.version, 4);
        assert_eq!(
            (v4.services.drive.rules.clone(), v4.name.clone()),
            (v2.services.drive.rules, v2.name)
        );
        assert_eq!(s.get(&p.id).await, Some(v4));
        assert_eq!(s.history(&p.id).await.len(), 4);
        assert_eq!(s.restore(&p.id, 9).await, Err(ProfileError::NoSuchVersion));
    }

    #[tokio::test]
    async fn profiles_from_before_versions_start_at_one() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        drop(s);
        // As an older Gatehouse wrote it: no version, no history file.
        let path = dir.path().join(FILE_NAME);
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        json["profiles"][0]
            .as_object_mut()
            .unwrap()
            .remove("version");
        std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
        std::fs::remove_file(dir.path().join(HISTORY_FILE_NAME)).unwrap();
        let s = store(&dir).await;
        assert_eq!(s.get(&p.id).await.unwrap().version, 1);
        assert_eq!(history_lines(&dir), [(p.id.clone(), 1)]);
    }

    #[tokio::test]
    async fn a_version_that_couldnt_be_recorded_is_recorded_later() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        // The history file can't be written: a folder is in the way.
        let hist = dir.path().join(HISTORY_FILE_NAME);
        std::fs::remove_file(&hist).unwrap();
        std::fs::create_dir(&hist).unwrap();
        let mut e = edit(&p);
        e.services.drive.access.edits = true;
        let v2 = s.save(e).await.unwrap();
        assert_eq!(v2.version, 2);
        std::fs::remove_dir(&hist).unwrap();
        drop(s);
        // Next start appends what's current; nothing reuses a number.
        let s = store(&dir).await;
        assert_eq!(history_lines(&dir), [(p.id.clone(), 2)]);
        let mut e = edit(&v2);
        e.services.drive.access.edits = false;
        assert_eq!(s.save(e).await.unwrap().version, 3);
    }
}
