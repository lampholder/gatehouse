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
        let drive = Arc::new(DriveClient::new(auth.clone()));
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
            .with_jira(jira.clone()),
        );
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
            .set(Settings { audit_dir: to })
            .await
            .map_err(|e| {
                format!("The log moved, but Gatehouse couldn't remember the choice ({e}).")
            })?;
        Ok(self.audit_folder())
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
    }

    /// Saves a profile. If that made a new version, logs it and applies it
    /// to the live session, which uses it from Claude's next call.
    pub async fn save_profile(
        &self,
        edit: crate::profiles::ProfileEdit,
    ) -> Result<crate::profiles::Profile, crate::profiles::ProfileError> {
        let before = self.profiles.get(&edit.id).await.map(|p| p.version);
        let saved = self.profiles.save(edit).await?;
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
