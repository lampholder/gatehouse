//! Everything the app runs, wired together once, for the Tauri shell and
//! the headless example.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::audit::{AuditLog, Entry};
use crate::auth::{Auth, OAuthClient};
use crate::drive::DriveClient;
use crate::gate::Gate;
use crate::jira::JiraClient;
use crate::jira::auth::JiraAuth;
use crate::profiles::ProfileStore;
use crate::risk::{Level, Rater, Rating};
use crate::secrets::SecretStore;
use crate::session::Sessions;
use crate::settings::{Settings, SettingsStore};
use crate::state::{Core, GoogleStatus};

pub struct Services {
    pub core: Core,
    pub auth: Arc<Auth>,
    pub drive: Arc<DriveClient>,
    pub jira_auth: Arc<JiraAuth>,
    pub jira: Arc<JiraClient>,
    pub profiles: Arc<ProfileStore>,
    pub sessions: Arc<Sessions>,
    pub gate: Arc<Gate>,
    pub audit: Arc<AuditLog>,
    pub settings: Arc<SettingsStore>,
    pub rater: Arc<Rater>,
    /// Where the audit log goes unless the user chose a folder.
    default_audit_dir: Option<PathBuf>,
}

/// Where the audit log is, for the Settings page.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AuditFolder {
    pub path: Option<String>,
    pub default_path: Option<String>,
    pub is_default: bool,
}

impl Services {
    /// `dir` is the app support directory; `None` keeps everything in
    /// memory. `default_audit_dir` is where the audit log goes unless the
    /// user picked a folder in Settings. Sessions always start empty (spec
    /// 7.1).
    pub async fn new(
        client: Option<OAuthClient>,
        store: Arc<dyn SecretStore>,
        dir: Option<PathBuf>,
        default_audit_dir: Option<PathBuf>,
    ) -> Self {
        Self::with_clients(client, None, store, dir, default_audit_dir).await
    }

    /// As [`Services::new`], with Atlassian's OAuth client for Jira too.
    pub async fn with_clients(
        client: Option<OAuthClient>,
        atlassian: Option<OAuthClient>,
        store: Arc<dyn SecretStore>,
        dir: Option<PathBuf>,
        default_audit_dir: Option<PathBuf>,
    ) -> Self {
        let core = Core::new();
        let auth = Arc::new(Auth::new(
            core.clone(),
            client,
            store.clone(),
            dir.clone(),
            Auth::http_client(),
            Default::default(),
        ));
        let jira_auth = Arc::new(JiraAuth::new(
            core.clone(),
            atlassian,
            store,
            dir.clone(),
            Auth::http_client(),
            Default::default(),
        ));
        let jira = Arc::new(JiraClient::new(jira_auth.clone()));
        let outsiders = Arc::new(crate::jira::outsiders::OutsiderStore::load(dir.as_deref()));
        let drive = Arc::new(DriveClient::new(auth.clone()));
        let rater = Arc::new(
            Rater::new(
                core.clone(),
                drive.clone(),
                Some(jira.clone()),
                outsiders.clone(),
            )
            .with_owners_in(dir.as_deref()),
        );
        let settings = Arc::new(SettingsStore::load(dir.as_deref()));
        let audit = Arc::new(open_audit(
            core.clone(),
            dir.as_deref(),
            settings.get().audit_dir,
            default_audit_dir.clone(),
        ));
        let profiles = Arc::new(ProfileStore::load(dir).await);
        let sessions = Arc::new(Sessions::new(core.clone()).with_audit(audit.clone()));
        let gate = Arc::new(
            Gate::new(
                core.clone(),
                sessions.clone(),
                profiles.clone(),
                drive.clone(),
                audit.clone(),
            )
            .with_jira(jira.clone())
            .with_outsiders(outsiders.clone()),
        );
        gate.set_colleagues(settings.get().jira_colleagues);
        Self {
            core,
            auth,
            drive,
            jira_auth,
            jira,
            profiles,
            sessions,
            gate,
            audit,
            settings,
            rater,
            default_audit_dir,
        }
    }

    pub fn audit_folder(&self) -> AuditFolder {
        let path = self.audit.dir();
        AuditFolder {
            is_default: self.settings.get().audit_dir.is_none(),
            path: path.map(|p| p.display().to_string()),
            default_path: self
                .default_audit_dir
                .as_ref()
                .map(|p| p.display().to_string()),
        }
    }

    /// Moves the audit log to `to`, or back to the default with `None`,
    /// and remembers the choice.
    pub async fn move_audit(&self, to: Option<PathBuf>) -> Result<AuditFolder, String> {
        let target = to
            .clone()
            .or_else(|| self.default_audit_dir.clone())
            .ok_or("There's no default folder on this computer.")?;
        if !target.is_absolute() {
            return Err("Choose a folder by its full path.".into());
        }
        let audit = self.audit.clone();
        tokio::task::spawn_blocking(move || audit.move_to(&target))
            .await
            .map_err(|e| e.to_string())??;
        self.settings
            .set(Settings {
                audit_dir: to,
                ..self.settings.get()
            })
            .await
            .map_err(|e| {
                format!("The log moved, but Gatehouse couldn't remember the choice ({e}).")
            })?;
        Ok(self.audit_folder())
    }

    /// Sets the Jira colleague group (Jira write handoff 4.5), or clears
    /// it, and remembers the choice.
    pub async fn set_colleague_group(
        &self,
        group: Option<crate::settings::ColleagueGroup>,
    ) -> Result<(), String> {
        self.settings
            .set(Settings {
                jira_colleagues: group.clone(),
                ..self.settings.get()
            })
            .await
            .map_err(|e| format!("Gatehouse couldn't save the choice ({e})."))?;
        self.gate.set_colleagues(group);
        Ok(())
    }

    /// Restores the sign-in and starts the session timer. Call once, inside
    /// the runtime.
    pub async fn start(&self) {
        self.audit.note(Entry::event("app_start"));
        for p in self.profiles.take_revived().await {
            self.audit.note(
                Entry::event("profile_archived")
                    .profile(&p.id, &p.name)
                    .version(p.version)
                    .detail("was_deleted"),
            );
        }
        tokio::spawn(self.sessions.clone().run_timer());
        self.auth.load().await;
        self.jira_auth.load().await;
        tokio::spawn(audit_sign_ins(self.core.clone(), self.audit.clone()));
        tokio::spawn(watch_sessions(self.core.clone(), self.gate.clone()));
        tokio::spawn(watch_ratings(
            self.rater.clone(),
            self.profiles.clone(),
            self.sessions.clone(),
        ));
        tokio::spawn(recheck_audit(self.audit.clone()));
    }

    /// A profile's rating, looking up what isn't known yet.
    pub async fn rate(&self, services: &crate::profiles::Services) -> Rating {
        self.rater.rate(services).await
    }

    /// `rate`, with unsaved outsider marks (project id to marked).
    pub async fn rate_with_marks(
        &self,
        services: &crate::profiles::Services,
        marks: &std::collections::HashMap<String, bool>,
    ) -> Rating {
        self.rater.rate_with_marks(services, marks).await
    }

    /// Every profile's rating, by profile id, for lists: the same rating as
    /// its page, so the two never disagree. What's been looked up before
    /// isn't looked up again.
    pub async fn ratings(&self) -> std::collections::HashMap<String, Rating> {
        let mut out = std::collections::HashMap::new();
        for p in self.profiles.list().await.profiles {
            let r = self.rater.rate(&p.services).await;
            out.insert(p.id, r);
        }
        out
    }

    /// Starts a session on `profile_id`, unless it's archived or rated red.
    pub async fn start_session(
        &self,
        profile_id: &str,
        length: crate::profiles::SessionLength,
    ) -> Result<(), String> {
        let profile = self
            .profiles
            .get_active(profile_id)
            .await
            .ok_or("That profile is archived, or doesn't exist any more.")?;
        let rating = self.rater.rate(&profile.services).await;
        if rating.level == Level::Red {
            return Err(format!(
                "Gatehouse can't start a profile rated red. It combines {}.",
                rating.words()
            ));
        }
        self.sessions
            .start(&profile, length)
            .map_err(|e| e.to_string())?;
        self.gate.session_changed();
        Ok(())
    }

    /// The user marks a Jira project as one where outsiders write, or undoes
    /// it. A live profile that's red because of it ends.
    pub async fn mark_jira_outsiders(
        &self,
        cloud_id: &str,
        project_id: &str,
        marked: bool,
    ) -> Result<crate::jira::outsiders::ProjectFlags, String> {
        let flags = self
            .rater
            .mark(cloud_id, project_id, marked)
            .await
            .map_err(|e| format!("Couldn't save that ({e})."))?;
        end_if_red(&self.rater, &self.profiles, &self.sessions).await;
        Ok(flags)
    }

    /// Refuses a change of `profile_id`'s access to `services` if they'd be
    /// rated red, or if the profile is live and its rating would go up
    /// (rework handoff 6.2): what Claude read under the old version stays in
    /// the chat, so a new part would combine with it.
    async fn check_change(
        &self,
        current: Option<&crate::profiles::Profile>,
        services: &crate::profiles::Services,
    ) -> Result<(), crate::profiles::ProfileError> {
        let rating = self.rater.rate(services).await;
        if rating.level == Level::Red {
            return Err(crate::profiles::ProfileError::Red(rating.words()));
        }
        if let Some(p) = current
            && self
                .sessions
                .current()
                .is_some_and(|live| live.profile_id == p.id)
        {
            let before = self.rater.rate(&p.services).await;
            if rating.level > before.level {
                return Err(crate::profiles::ProfileError::RaisesLiveRating(
                    before.level.word().to_owned(),
                    rating.level.word().to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Saves a profile. If that made a new version, logs it and applies it
    /// to the live session, which uses it from Claude's next call.
    pub async fn save_profile(
        &self,
        edit: crate::profiles::ProfileEdit,
    ) -> Result<crate::profiles::Profile, crate::profiles::ProfileError> {
        let current = self.profiles.get(&edit.id).await;
        let before = current.as_ref().map(|p| p.version);
        // Only a change of access is rated: a rename always saves.
        if current.as_ref().is_none_or(|p| p.services != edit.services) {
            self.check_change(current.as_ref(), &edit.services).await?;
        }
        let saved = self.profiles.save(edit).await?;
        if let Some(c) = &current
            && c.version == saved.version
            && c.name != saved.name
        {
            // A rename: not a version, but the stamps show the name.
            self.audit.note(
                Entry::event("profile_renamed")
                    .profile(&saved.id, &saved.name)
                    .version(saved.version),
            );
            self.sessions.profile_saved(&saved);
        }
        self.apply_saved(before, &saved, None);
        Ok(saved)
    }

    /// Saves an old version's content as a new version, the same way.
    pub async fn restore_profile(
        &self,
        id: &str,
        version: u32,
    ) -> Result<crate::profiles::Profile, crate::profiles::ProfileError> {
        let before = self.profiles.get(id).await.map(|p| p.version);
        let old = self
            .profiles
            .history(id)
            .await
            .into_iter()
            .find(|p| p.version == version)
            .ok_or(crate::profiles::ProfileError::NoSuchVersion)?;
        let current = self.profiles.get(id).await;
        self.check_change(current.as_ref(), &old.services).await?;
        let saved = self.profiles.restore(id, version).await?;
        self.apply_saved(before, &saved, Some(format!("restored_v{version}")));
        Ok(saved)
    }

    fn apply_saved(
        &self,
        before: Option<u32>,
        saved: &crate::profiles::Profile,
        detail: Option<String>,
    ) {
        if before == Some(saved.version) {
            return;
        }
        let mut entry = Entry::event("profile_saved")
            .profile(&saved.id, &saved.name)
            .version(saved.version);
        entry.detail = detail;
        self.audit.note(entry);
        if self
            .sessions
            .current()
            .is_some_and(|live| live.profile_id == saved.id)
        {
            self.sessions.profile_saved(saved);
            self.gate.clear_cache();
        }
    }

    /// Logs `profile_saved` (spec 7.1), also for new and copied profiles.
    pub fn profile_saved(&self, p: &crate::profiles::Profile) {
        self.audit.note(
            Entry::event("profile_saved")
                .profile(&p.id, &p.name)
                .version(p.version),
        );
    }

    /// Archives or unarchives a profile, as a new version, and logs it. If
    /// it's the live one, its session ends first, so the log reads in order.
    pub async fn set_archived(
        &self,
        id: &str,
        archived: bool,
    ) -> Result<crate::profiles::Profile, crate::profiles::ProfileError> {
        let before = self.profiles.get(id).await.map(|p| p.version);
        let p = self.profiles.set_archived(id, archived).await?;
        if before == Some(p.version) {
            return Ok(p);
        }
        if archived {
            self.sessions.profile_archived(id);
        }
        let event = if archived {
            "profile_archived"
        } else {
            "profile_unarchived"
        };
        self.audit.note(
            Entry::event(event)
                .profile(&p.id, &p.name)
                .version(p.version),
        );
        Ok(p)
    }

    /// Gatehouse added itself to Claude Desktop's config.
    pub fn claude_config_written(&self) {
        self.audit.note(Entry::event("claude_config_written"));
    }

    pub fn quitting(&self) {
        self.audit.note(Entry::event("app_quit"));
    }
}

/// Opens the audit log where the settings say. A log still in the old
/// place (`<app dir>/audit`, before the folder could be chosen) is moved
/// to the default folder once; if that fails, it stays and is used there.
fn open_audit(
    core: Core,
    app_dir: Option<&Path>,
    chosen: Option<PathBuf>,
    default: Option<PathBuf>,
) -> AuditLog {
    let clock: crate::audit::Clock = Arc::new(chrono::Utc::now);
    let Some(app_dir) = app_dir else {
        return AuditLog::in_memory(core, clock);
    };
    let legacy = app_dir.join(crate::audit::DIR_NAME);
    let target = chosen.clone().or(default).unwrap_or_else(|| legacy.clone());
    let has_logs = |d: &Path| {
        std::fs::read_dir(d).is_ok_and(|mut r| {
            r.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".jsonl")))
        })
    };
    if chosen.is_none() && target != legacy && has_logs(&legacy) && !has_logs(&target) {
        let log = AuditLog::open_at(core, Some(legacy), clock);
        if let Err(e) = log.move_to(&target) {
            tracing::warn!(error = %e, "audit log left in its old folder");
        }
        return log;
    }
    AuditLog::open_at(core, Some(target), clock)
}

/// Whenever the live session ends, expires or switches profile, changes
/// still waiting for an answer are refused (they were asked for under it).
/// How often Jira projects' outsider flags are checked for staleness.
const RATING_CHECK: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Keeps outsider flags fresh, and ends a live session whose profile turns
/// red (Jira handoff 5).
async fn watch_ratings(rater: Arc<Rater>, profiles: Arc<ProfileStore>, sessions: Arc<Sessions>) {
    // Let sign-in restore first.
    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    loop {
        let scopes: Vec<crate::profiles::Services> = profiles
            .list()
            .await
            .profiles
            .into_iter()
            .filter(|p| !p.archived)
            .map(|p| p.services)
            .collect();
        if rater.refresh(scopes.iter()).await {
            end_if_red(&rater, &profiles, &sessions).await;
        }
        tokio::time::sleep(RATING_CHECK).await;
    }
}

/// Checks the audit chain again after new entries (Activity handoff 7), at
/// most once a second: a burst of calls is checked once, after it.
async fn recheck_audit(audit: Arc<AuditLog>) {
    let appended = audit.appended();
    loop {
        appended.notified().await;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let a = audit.clone();
        let _ = tokio::task::spawn_blocking(move || a.recheck()).await;
    }
}

/// Ends the live session if its profile is rated red now.
async fn end_if_red(rater: &Rater, profiles: &ProfileStore, sessions: &Sessions) {
    let Some(live) = sessions.current() else {
        return;
    };
    let Some(p) = profiles.get(&live.profile_id).await else {
        return;
    };
    if rater.rate(&p.services).await.level == Level::Red {
        tracing::warn!("the live profile is rated red now; ending its session");
        sessions.profile_rated_red(&p.id);
    }
}

async fn watch_sessions(core: Core, gate: Arc<Gate>) {
    let key = |s: &crate::state::Snapshot| {
        s.session
            .as_ref()
            .map(|v| (v.profile_id.clone(), v.started_at_ms))
    };
    let mut rx = core.subscribe();
    let mut last = key(&core.snapshot());
    while rx.changed().await.is_ok() {
        let now = key(&rx.borrow_and_update());
        if now != last {
            gate.session_changed();
            last = now;
        }
    }
}

/// Logs sign-in changes after startup. Restoring the sign-in at launch
/// isn't an event; `app_start` already marks it.
async fn audit_sign_ins(core: Core, audit: Arc<AuditLog>) {
    fn state(g: &GoogleStatus) -> &'static str {
        match g {
            GoogleStatus::NotConfigured => "not_configured",
            GoogleStatus::SignedOut => "signed_out",
            GoogleStatus::SigningIn => "signing_in",
            GoogleStatus::SignedIn { .. } => "signed_in",
            GoogleStatus::NeedsSignIn { .. } => "needs_sign_in",
        }
    }
    let mut rx = core.subscribe();
    let mut last = state(&core.snapshot().google);
    while rx.changed().await.is_ok() {
        let now = state(&rx.borrow_and_update().google);
        if now == last {
            continue;
        }
        let event = match (last, now) {
            (_, "signed_in") => Some("auth_signed_in"),
            (_, "needs_sign_in") => Some("auth_needs_sign_in"),
            ("signed_in" | "needs_sign_in", "signed_out") => Some("auth_signed_out"),
            _ => None,
        };
        if let Some(e) = event {
            audit.note(Entry::event(e));
        }
        last = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;

    async fn services(app: &Path, default: &Path) -> Services {
        Services::new(
            None,
            Arc::new(MemoryStore::default()),
            Some(app.to_owned()),
            Some(default.to_owned()),
        )
        .await
    }

    #[tokio::test]
    async fn an_old_log_moves_to_the_default_folder_once() {
        let tmp = tempfile::tempdir().unwrap();
        let (app, logs) = (tmp.path().join("app"), tmp.path().join("Logs"));
        // A log from before the folder could be chosen.
        let old = services(&tmp.path().join("app"), &app.join("audit")).await;
        old.audit.note(Entry::event("app_start"));
        drop(old);
        let s = services(&app, &logs).await;
        assert_eq!(s.audit.dir(), Some(logs.clone()));
        assert!(!app.join("audit").exists());
        let found = crate::audit::verify_dir(&logs);
        assert_eq!((found.problem, found.entries), (None, 2));
        let f = s.audit_folder();
        assert!(f.is_default);
        assert_eq!(f.path, f.default_path);
    }

    #[tokio::test]
    async fn a_chosen_folder_is_remembered() {
        let tmp = tempfile::tempdir().unwrap();
        let (app, logs) = (tmp.path().join("app"), tmp.path().join("Logs"));
        let s = services(&app, &logs).await;
        s.audit.note(Entry::event("app_start"));
        let chosen = tmp.path().join("shipped");
        let f = s.move_audit(Some(chosen.clone())).await.unwrap();
        assert!(!f.is_default);
        assert_eq!(f.path.as_deref(), Some(chosen.to_str().unwrap()));
        assert!(s.move_audit(Some("relative".into())).await.is_err());
        drop(s);
        // Next start opens it there; back to the default moves it again.
        let s = services(&app, &logs).await;
        assert_eq!(s.audit.dir(), Some(chosen.clone()));
        let f = s.move_audit(None).await.unwrap();
        assert!(f.is_default);
        assert_eq!(s.audit.dir(), Some(logs.clone()));
        assert_eq!(crate::audit::verify_dir(&logs).entries, 3);
    }

    #[tokio::test]
    async fn only_real_changes_are_logged_and_reach_the_live_session() {
        let tmp = tempfile::tempdir().unwrap();
        let s = services(&tmp.path().join("app"), &tmp.path().join("Logs")).await;
        let p = s.profiles.create().await.unwrap();
        s.sessions
            .start(&p, crate::profiles::SessionLength::Hour)
            .unwrap();
        let edit = |p: &crate::profiles::Profile, edits: bool| crate::profiles::ProfileEdit {
            id: p.id.clone(),
            name: p.name.clone(),
            default_length: p.default_length,
            services: crate::profiles::Services::drive_only(
                p.services.drive.rules.clone(),
                edits,
                true,
            ),
        };
        let saves = |s: &Services| {
            s.audit
                .recent()
                .into_iter()
                .filter(|a| a.entry.event == "profile_saved")
                .map(|a| (a.entry.profile_version, a.entry.detail))
                .collect::<Vec<_>>()
        };
        // Nothing changed: no new version, nothing logged.
        s.save_profile(edit(&p, false)).await.unwrap();
        assert!(saves(&s).is_empty());
        let v2 = s.save_profile(edit(&p, true)).await.unwrap();
        assert_eq!(saves(&s), [(Some(2), None)]);
        assert_eq!(s.sessions.current().unwrap().profile_version, 2);
        let v3 = s.restore_profile(&p.id, 1).await.unwrap();
        assert_eq!((v3.version, v3.services.drive.access.edits), (3, false));
        assert_eq!(saves(&s)[0], (Some(3), Some("restored_v1".into())));
        assert_eq!(s.sessions.current().unwrap().profile_version, 3);
        assert!(v2.services.drive.access.edits);
    }

    fn included_folder() -> crate::policy::Rule {
        crate::policy::Rule {
            id: "r-1".into(),
            target_id: "f-1".into(),
            target_kind: crate::policy::TargetKind::Folder,
            effect: crate::policy::Effect::Include,
            display_path: "Folder".into(),
            drive_id: None,
            ancestor_ids: vec![],
            via_shortcut: false,
        }
    }

    #[tokio::test]
    async fn red_profiles_can_t_be_saved_restored_or_started() {
        let tmp = tempfile::tempdir().unwrap();
        let s = services(&tmp.path().join("app"), &tmp.path().join("Logs")).await;
        let p = s.profiles.create().await.unwrap();
        let edit = |edits: bool, name: &str| crate::profiles::ProfileEdit {
            id: p.id.clone(),
            name: name.into(),
            default_length: p.default_length,
            services: crate::profiles::Services::drive_only(vec![included_folder()], edits, true),
        };
        // Signed out of Google, the folder's owner can't be checked, so it
        // counts as untrusted content: read-only is amber, edits make red.
        let amber = s.save_profile(edit(false, "Amber")).await.unwrap();
        assert_eq!(s.rate(&amber.services).await.level, Level::Amber);
        let r = s.save_profile(edit(true, "Amber")).await;
        assert!(
            matches!(&r, Err(crate::profiles::ProfileError::Red(w)) if w.contains("external communication (Drive edits)")),
            "{r:?}"
        );
        assert_eq!(s.profiles.get(&p.id).await.unwrap().version, amber.version);

        // A profile already red (saved before the rating existed, say) can
        // still be renamed, but not started, and its red versions can't be
        // restored.
        let red = s.profiles.save(edit(true, "Amber")).await.unwrap();
        let renamed = s.save_profile(edit(true, "Renamed")).await.unwrap();
        assert_eq!(renamed.name, "Renamed");
        let r = s
            .start_session(&p.id, crate::profiles::SessionLength::Hour)
            .await;
        assert!(r.unwrap_err().contains("can't start a profile rated red"));
        assert!(s.sessions.current().is_none());
        let back = s.save_profile(edit(false, "Renamed")).await.unwrap();
        assert!(matches!(
            s.restore_profile(&p.id, red.version).await,
            Err(crate::profiles::ProfileError::Red(_))
        ));
        s.start_session(&p.id, crate::profiles::SessionLength::Hour)
            .await
            .unwrap();
        assert_eq!(s.sessions.current().unwrap().profile_version, back.version);
        assert_eq!(s.ratings().await[&p.id].level, Level::Amber);
    }

    #[tokio::test]
    async fn a_live_profile_can_narrow_but_not_widen() {
        let tmp = tempfile::tempdir().unwrap();
        let s = services(&tmp.path().join("app"), &tmp.path().join("Logs")).await;
        let p = s.profiles.create().await.unwrap();
        let edit = |rules: Vec<crate::policy::Rule>, name: &str| crate::profiles::ProfileEdit {
            id: p.id.clone(),
            name: name.into(),
            default_length: p.default_length,
            services: crate::profiles::Services::drive_only(rules, false, true),
        };
        s.start_session(&p.id, crate::profiles::SessionLength::Hour)
            .await
            .unwrap();
        // Green (nothing) to amber (a folder whose owner can't be checked):
        // refused while live.
        let r = s.save_profile(edit(vec![included_folder()], "P")).await;
        assert!(
            matches!(&r, Err(crate::profiles::ProfileError::RaisesLiveRating(a, b)) if a == "Green" && b == "Amber"),
            "{r:?}"
        );
        // A rename is fine, and reaches the stamp without a new version.
        let renamed = s.save_profile(edit(vec![], "Renamed")).await.unwrap();
        assert_eq!(renamed.version, p.version);
        let live = s.sessions.current().unwrap();
        assert_eq!(
            (live.profile_name.as_str(), live.profile_version),
            ("Renamed", p.version)
        );
        assert!(
            s.audit
                .recent()
                .iter()
                .any(|a| a.entry.event == "profile_renamed")
        );
        // Not live: it saves.
        s.sessions.end();
        let v2 = s
            .save_profile(edit(vec![included_folder()], "Renamed"))
            .await
            .unwrap();
        assert_eq!(v2.version, p.version + 1);
        // Live again: narrowing restarts in place, keeping the end time.
        s.start_session(&p.id, crate::profiles::SessionLength::Hour)
            .await
            .unwrap();
        let ends = s.sessions.current().unwrap().ends_at;
        let v3 = s.save_profile(edit(vec![], "Renamed")).await.unwrap();
        let live = s.sessions.current().unwrap();
        assert_eq!((live.profile_version, live.ends_at), (v3.version, ends));
        // And starting another profile while this one is live is refused.
        let other = s.profiles.create().await.unwrap();
        let r = s
            .start_session(&other.id, crate::profiles::SessionLength::Hour)
            .await;
        assert!(r.unwrap_err().contains("End its session first"));
    }

    #[tokio::test]
    async fn archiving_the_live_profile_ends_its_session_first() {
        let tmp = tempfile::tempdir().unwrap();
        let s = services(&tmp.path().join("app"), &tmp.path().join("Logs")).await;
        let p = s.profiles.create().await.unwrap();
        s.sessions
            .start(&p, crate::profiles::SessionLength::Hour)
            .unwrap();
        s.set_archived(&p.id, true).await.unwrap();
        // Again: nothing new.
        s.set_archived(&p.id, true).await.unwrap();
        assert!(s.sessions.current().is_none());
        s.set_archived(&p.id, false).await.unwrap();
        // The session watcher logs its end; wait for it.
        for _ in 0..50 {
            if s.audit
                .recent()
                .iter()
                .any(|a| a.entry.event == "session_end")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let events: Vec<_> = s
            .audit
            .recent()
            .into_iter()
            .rev()
            .filter(|a| {
                a.entry.event.starts_with("profile_") || a.entry.event.starts_with("session_")
            })
            .map(|a| (a.entry.event, a.entry.profile_version, a.entry.detail))
            .collect();
        assert_eq!(
            events,
            [
                ("session_start".into(), Some(1), Some("1h".into())),
                (
                    "session_end".into(),
                    Some(1),
                    Some("profile_archived".into())
                ),
                ("profile_archived".into(), Some(2), None),
                ("profile_unarchived".into(), Some(3), None),
            ]
        );
    }
}
