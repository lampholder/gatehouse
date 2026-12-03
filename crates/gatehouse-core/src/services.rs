//! Everything the app runs, wired together once, for the Tauri shell and
//! the headless example.

use std::path::PathBuf;
use std::sync::Arc;

use crate::auth::{Auth, OAuthClient};
use crate::drive::DriveClient;
use crate::gate::Gate;
use crate::profiles::ProfileStore;
use crate::secrets::SecretStore;
use crate::session::Sessions;
use crate::state::Core;

pub struct Services {
    pub core: Core,
    pub auth: Arc<Auth>,
    pub drive: Arc<DriveClient>,
    pub profiles: Arc<ProfileStore>,
    pub sessions: Arc<Sessions>,
    pub gate: Arc<Gate>,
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
        let profiles = Arc::new(ProfileStore::load(dir).await);
        let sessions = Arc::new(Sessions::new(core.clone()));
        let gate = Arc::new(Gate::new(
            core.clone(),
            sessions.clone(),
            profiles.clone(),
            drive.clone(),
        ));
        Self {
            core,
            auth,
            drive,
            profiles,
            sessions,
            gate,
        }
    }

    /// Restores the sign-in and starts the session timer. Call once, inside
    /// the runtime.
    pub async fn start(&self) {
        tokio::spawn(self.sessions.clone().run_timer());
        self.auth.load().await;
    }
}
