//! Everything the app runs, wired together once, for the Tauri shell and
//! the headless example.

use std::path::PathBuf;
use std::sync::Arc;

use crate::audit::{AuditLog, Entry};
use crate::auth::{Auth, OAuthClient};
use crate::drive::DriveClient;
use crate::gate::Gate;
use crate::profiles::ProfileStore;
use crate::secrets::SecretStore;
use crate::session::Sessions;
use crate::state::{Core, GoogleStatus};

pub struct Services {
    pub core: Core,
    pub auth: Arc<Auth>,
    pub drive: Arc<DriveClient>,
    pub profiles: Arc<ProfileStore>,
    pub sessions: Arc<Sessions>,
    pub gate: Arc<Gate>,
    pub audit: Arc<AuditLog>,
}

impl Services {
    /// `dir` is the app support directory; `None` keeps everything in
    /// memory. Sessions always start empty (spec 7.1).
    pub async fn new(
        client: Option<OAuthClient>,
        store: Arc<dyn SecretStore>,
        dir: Option<PathBuf>,
    ) -> Self {
        let core = Core::new();
        let auth = Arc::new(Auth::new(
            core.clone(),
            client,
            store,
            dir.clone(),
            Auth::http_client(),
            Default::default(),
        ));
        let drive = Arc::new(DriveClient::new(auth.clone()));
        let audit = Arc::new(AuditLog::open(
            core.clone(),
            dir.as_deref(),
            Arc::new(chrono::Utc::now),
        ));
        let profiles = Arc::new(ProfileStore::load(dir).await);
        let sessions = Arc::new(Sessions::new(core.clone()).with_audit(audit.clone()));
        let gate = Arc::new(Gate::new(
            core.clone(),
            sessions.clone(),
            profiles.clone(),
            drive.clone(),
            audit.clone(),
        ));
        Self {
            core,
            auth,
            drive,
            profiles,
            sessions,
            gate,
            audit,
        }
    }

    /// Restores the sign-in and starts the session timer. Call once, inside
    /// the runtime.
    pub async fn start(&self) {
        self.audit.note(Entry::event("app_start"));
        tokio::spawn(self.sessions.clone().run_timer());
        self.auth.load().await;
        tokio::spawn(audit_sign_ins(self.core.clone(), self.audit.clone()));
        tokio::spawn(watch_sessions(self.core.clone(), self.gate.clone()));
    }

    /// Logs `profile_saved` (spec 7.1), also for new and copied profiles.
    pub fn profile_saved(&self, p: &crate::profiles::Profile) {
        self.audit
            .note(Entry::event("profile_saved").profile(&p.id, &p.name));
    }

    pub fn profile_deleted(&self, p: &crate::profiles::Profile) {
        self.audit
            .note(Entry::event("profile_deleted").profile(&p.id, &p.name));
    }

    /// Gatehouse added itself to Claude Desktop's config.
    pub fn claude_config_written(&self) {
        self.audit.note(Entry::event("claude_config_written"));
    }

    pub fn quitting(&self) {
        self.audit.note(Entry::event("app_quit"));
    }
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
