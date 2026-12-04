//! Google sign-in (spec 4): authorisation code + PKCE + loopback redirect,
//! the refresh token in the Keychain, the access token in memory only.
//!
//! Nothing here hands a token to the UI or the sidecar. The only way out for
//! a token is [`Auth::access_token`], which the Drive client in this crate
//! uses to call Google.

pub mod google;
pub mod loopback;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::secrets::SecretStore;
use crate::state::{Core, GoogleStatus};
use google::Endpoints;
use loopback::{Loopback, SIGN_IN_TIMEOUT};

/// A token or other credential. Never printed, never serialised.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: String) -> Self {
        Self(s)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// The OAuth "Desktop app" client. Its secret ships in the binary, which is
/// expected for desktop clients; PKCE protects the exchange (spec 4.1).
#[derive(Clone, Debug)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_secret: Secret,
}

/// Who is signed in. Kept in `account.json` so the Keychain entry (keyed by
/// email) can be found after a restart. Not secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub email: String,
    pub name: String,
    /// Google granted the `drive` scope, so edits can work (phase 6).
    #[serde(default)]
    pub can_edit: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("This build of Gatehouse has no Google client set up.")]
    NotConfigured,
    #[error("Sign-in was cancelled.")]
    Cancelled,
    #[error("Sign-in timed out. Try again, and finish in the browser within 5 minutes.")]
    TimedOut,
    #[error("Sign-in was cancelled in the browser.")]
    Denied,
    #[error(
        "The browser came back with the wrong sign-in request, so Gatehouse ignored it. Try again."
    )]
    StateMismatch,
    #[error(
        "Gatehouse needs read access to your Drive. Sign in again and leave the Drive box ticked."
    )]
    ScopeNotGranted,
    #[error("Google didn't return a long-lived token. Sign in again.")]
    NoRefreshToken,
    #[error("{}", gatehouse_shared::messages::NEEDS_SIGN_IN)]
    NeedsSignIn,
    #[error("Not signed in to Google.")]
    SignedOut,
    #[error("Google refused the token (invalid_grant).")]
    InvalidGrant,
    #[error("Google returned an error: {0}")]
    Google(String),
    #[error("Google returned HTTP {0}.")]
    Http(u16),
    #[error("Couldn't reach Google: {0}")]
    Network(String),
    #[error("Couldn't open the browser: {0}")]
    Browser(String),
    #[error("{0}")]
    Local(String),
}

impl AuthError {
    /// Reqwest errors can include the URL; drop it so ids and queries never
    /// reach logs or the UI through an error message.
    pub(crate) fn network(e: reqwest::Error) -> Self {
        Self::Network(e.without_url().to_string())
    }
}

/// Refresh this long before Google's stated expiry.
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);
const ACCOUNT_FILE: &str = "account.json";

#[derive(Default)]
struct Tokens {
    account: Option<Account>,
    refresh: Option<Secret>,
    access: Option<(Secret, Instant)>,
}

impl Tokens {
    /// The status when no sign-in is in progress.
    fn status(&self, configured: bool) -> GoogleStatus {
        match (&self.account, &self.refresh) {
            _ if !configured => GoogleStatus::NotConfigured,
            (Some(a), Some(_)) => GoogleStatus::SignedIn {
                email: a.email.clone(),
                name: a.name.clone(),
            },
            (Some(a), None) => GoogleStatus::NeedsSignIn {
                email: a.email.clone(),
            },
            (None, _) => GoogleStatus::SignedOut,
        }
    }

    fn can_edit(&self) -> bool {
        self.refresh.is_some() && self.account.as_ref().is_some_and(|a| a.can_edit)
    }
}

/// Google sign-in. One per app; share it in an `Arc`.
pub struct Auth {
    core: Core,
    client: Option<OAuthClient>,
    store: Arc<dyn SecretStore>,
    dir: Option<PathBuf>,
    http: reqwest::Client,
    endpoints: Endpoints,
    /// Held across a refresh, so concurrent callers refresh once.
    tokens: tokio::sync::Mutex<Tokens>,
    /// The sign-in in progress, with a number to tell attempts apart.
    sign_in: Mutex<Option<(u64, CancellationToken)>>,
    next_attempt: std::sync::atomic::AtomicU64,
}

impl Auth {
    /// `dir` is the app support directory, for `account.json`. `None`
    /// (tests) keeps the account in memory only.
    pub fn new(
        core: Core,
        client: Option<OAuthClient>,
        store: Arc<dyn SecretStore>,
        dir: Option<PathBuf>,
        http: reqwest::Client,
        endpoints: Endpoints,
    ) -> Self {
        Self {
            core,
            client,
            store,
            dir,
            http,
            endpoints,
            tokens: Default::default(),
            sign_in: Mutex::new(None),
            next_attempt: Default::default(),
        }
    }

    /// The HTTP client every Google call uses.
    pub fn http_client() -> reqwest::Client {
        reqwest::Client::builder()
            .user_agent(concat!("Gatehouse/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .https_only(!cfg!(test))
            // Google's APIs answer directly. Not following redirects keeps
            // tokens from being sent anywhere else (the `oauth2` crate's
            // advice for its HTTP client).
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("HTTP client settings are valid")
    }

    pub fn endpoints(&self) -> &Endpoints {
        &self.endpoints
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Restores the sign-in from the last run: the account from
    /// `account.json`, the refresh token from the Keychain. No network.
    pub async fn load(&self) {
        let account = self.read_account_file().await;
        let refresh = match &account {
            Some(a) => match self.store_call(a.email.clone(), |s, e| s.get(&e)).await {
                Ok(t) => t.map(Secret::new),
                Err(e) => {
                    tracing::warn!(error = %e, "couldn't read the refresh token");
                    None
                }
            },
            None => None,
        };
        let mut t = self.tokens.lock().await;
        t.account = account;
        t.refresh = refresh;
        t.access = None;
        let status = t.status(self.client.is_some());
        let can_edit = t.can_edit();
        drop(t);
        self.core.update(|s| {
            s.google = status;
            s.google_can_edit = can_edit;
        });
    }

    /// Runs the whole sign-in: opens the browser with `open_browser`, waits
    /// for the redirect, swaps the code for tokens and stores them. A second
    /// call cancels the first.
    pub async fn sign_in(
        &self,
        open_browser: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<Account, AuthError> {
        self.sign_in_with(false, open_browser).await
    }

    /// [`Self::sign_in`], asking for edit access too when `edit` is set.
    /// Earlier grants carry over (`include_granted_scopes`), so a plain
    /// sign-in after this keeps edits.
    pub async fn sign_in_with(
        &self,
        edit: bool,
        open_browser: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<Account, AuthError> {
        let Some(client) = self.client.clone() else {
            return Err(AuthError::NotConfigured);
        };
        let id = self
            .next_attempt
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let cancel = CancellationToken::new();
        if let Some((_, old)) = self.lock_sign_in().replace((id, cancel.clone())) {
            old.cancel();
        }
        self.core.update(|s| {
            s.google = GoogleStatus::SigningIn;
            s.google_error = None;
        });

        let result = self.run_sign_in(&client, edit, cancel, open_browser).await;

        // If a newer attempt replaced this one, it owns the status now.
        {
            let mut slot = self.lock_sign_in();
            if slot.as_ref().is_some_and(|(n, _)| *n == id) {
                *slot = None;
            } else {
                return result;
            }
        }
        let (status, can_edit) = {
            let t = self.tokens.lock().await;
            (t.status(true), t.can_edit())
        };
        let error = match &result {
            Ok(_) | Err(AuthError::Cancelled) => None,
            Err(e) => Some(e.to_string()),
        };
        if let Err(e) = &result {
            tracing::info!(error = %e, "sign-in did not complete");
        }
        self.core.update(|s| {
            s.google = status;
            s.google_can_edit = can_edit;
            s.google_error = error;
        });
        result
    }

    async fn run_sign_in(
        &self,
        client: &OAuthClient,
        edit: bool,
        cancel: CancellationToken,
        open_browser: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<Account, AuthError> {
        let listener = Loopback::bind()
            .await
            .map_err(|e| AuthError::Local(format!("couldn't listen for the redirect: {e}")))?;
        let redirect_uri = listener.redirect_uri();
        let request = google::authorize(&self.endpoints, client, &redirect_uri, edit)?;
        open_browser(&request.url).map_err(AuthError::Browser)?;

        let code = listener
            .wait_for_code(request.state.expose(), SIGN_IN_TIMEOUT, cancel.clone())
            .await?;
        let tokens = tokio::select! {
            r = google::exchange_code(&self.http, &self.endpoints, client, &code, request.verifier, &redirect_uri) => r?,
            _ = cancel.cancelled() => return Err(AuthError::Cancelled),
        };
        if !tokens.has_drive_readonly() {
            google::revoke(
                &self.http,
                &self.endpoints,
                client,
                google::Revocable::Access(&tokens.access_token),
            )
            .await;
            return Err(AuthError::ScopeNotGranted);
        }
        let granted = tokens.has_drive();
        let Some(refresh) = tokens.refresh_token else {
            return Err(AuthError::NoRefreshToken);
        };
        let mut account =
            google::fetch_account(&self.http, &self.endpoints, &tokens.access_token).await?;
        account.can_edit = granted.unwrap_or(edit);
        if cancel.is_cancelled() {
            return Err(AuthError::Cancelled);
        }

        let mut t = self.tokens.lock().await;
        if let Some(old) = &t.account
            && old.email != account.email
        {
            let _ = self
                .store_call(old.email.clone(), |s, e| s.delete(&e))
                .await;
        }
        let secret = refresh.expose().to_owned();
        self.store_call(account.email.clone(), move |s, e| s.set(&e, &secret))
            .await
            .map_err(|e| AuthError::Local(format!("couldn't save to the Keychain: {e}")))?;
        self.write_account_file(&account).await?;
        t.account = Some(account.clone());
        t.refresh = Some(refresh);
        t.access = Some((
            tokens.access_token,
            Instant::now() + Duration::from_secs(tokens.expires_in),
        ));
        tracing::info!("signed in to Google");
        Ok(account)
    }

    /// Stops a sign-in waiting on the browser.
    pub fn cancel_sign_in(&self) {
        if let Some((_, cancel)) = self.lock_sign_in().as_ref() {
            cancel.cancel();
        }
    }

    /// Forgets the account: revokes the token at Google (best effort),
    /// deletes it from the Keychain and removes `account.json`.
    pub async fn sign_out(&self) -> Result<(), AuthError> {
        self.cancel_sign_in();
        let mut t = self.tokens.lock().await;
        if let (Some(refresh), Some(client)) = (t.refresh.take(), self.client.clone()) {
            let http = self.http.clone();
            let ep = self.endpoints.clone();
            // Don't make the user wait on Google to sign out.
            tokio::spawn(async move {
                google::revoke(&http, &ep, &client, google::Revocable::Refresh(&refresh)).await
            });
        }
        t.access = None;
        if let Some(account) = t.account.take() {
            self.core.update(|s| s.google_can_edit = false);
            self.store_call(account.email, |s, e| s.delete(&e))
                .await
                .map_err(|e| AuthError::Local(format!("couldn't remove from the Keychain: {e}")))?;
        }
        self.remove_account_file().await;
        let status = t.status(self.client.is_some());
        drop(t);
        self.core.update(|s| {
            s.google = status;
            s.google_error = None;
        });
        tracing::info!("signed out of Google");
        Ok(())
    }

    /// A current access token, refreshed if needed. On `invalid_grant` the
    /// stored token is deleted and the state becomes `needs_sign_in`
    /// (spec 4.1 step 7).
    pub async fn access_token(&self) -> Result<Secret, AuthError> {
        let Some(client) = &self.client else {
            return Err(AuthError::NotConfigured);
        };
        let mut t = self.tokens.lock().await;
        if let Some((token, expires)) = &t.access
            && *expires > Instant::now() + EXPIRY_MARGIN
        {
            return Ok(token.clone());
        }
        let Some(refresh) = t.refresh.clone() else {
            return Err(if t.account.is_some() {
                AuthError::NeedsSignIn
            } else {
                AuthError::SignedOut
            });
        };
        match google::refresh(&self.http, &self.endpoints, client, &refresh).await {
            Ok(tokens) => {
                let granted = tokens.has_drive();
                if let Some(new) = tokens.refresh_token
                    && new != refresh
                    && let Some(a) = &t.account
                {
                    let secret = new.expose().to_owned();
                    if self
                        .store_call(a.email.clone(), move |s, e| s.set(&e, &secret))
                        .await
                        .is_ok()
                    {
                        t.refresh = Some(new);
                    }
                }
                // A refresh says what's granted now; edits may have been
                // taken back in the Google account's settings.
                if let (Some(granted), Some(a)) = (granted, t.account.as_mut())
                    && granted != a.can_edit
                {
                    a.can_edit = granted;
                    let a = a.clone();
                    if let Err(e) = self.write_account_file(&a).await {
                        tracing::warn!(error = %e, "couldn't update account.json");
                    }
                    self.core.update(|s| s.google_can_edit = granted);
                }
                let token = tokens.access_token;
                t.access = Some((
                    token.clone(),
                    Instant::now() + Duration::from_secs(tokens.expires_in),
                ));
                Ok(token)
            }
            Err(AuthError::InvalidGrant) => {
                tracing::warn!("refresh token rejected; the user needs to sign in again");
                t.refresh = None;
                t.access = None;
                if let Some(a) = &t.account {
                    let _ = self.store_call(a.email.clone(), |s, e| s.delete(&e)).await;
                }
                let status = t.status(true);
                drop(t);
                self.core.update(|s| s.google = status);
                Err(AuthError::NeedsSignIn)
            }
            Err(e) => Err(e),
        }
    }

    /// Drops the cached access token, after Google rejected it with a 401.
    pub async fn invalidate_access_token(&self) {
        self.tokens.lock().await.access = None;
    }

    fn lock_sign_in(&self) -> std::sync::MutexGuard<'_, Option<(u64, CancellationToken)>> {
        self.sign_in.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs a Keychain call off the async threads; it can block on a prompt.
    async fn store_call<T: Send + 'static>(
        &self,
        account: String,
        f: impl FnOnce(&dyn SecretStore, String) -> Result<T, crate::secrets::StoreError>
        + Send
        + 'static,
    ) -> Result<T, crate::secrets::StoreError> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || f(&*store, account))
            .await
            .map_err(|e| crate::secrets::StoreError(e.to_string()))?
    }

    fn account_path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(ACCOUNT_FILE))
    }

    async fn read_account_file(&self) -> Option<Account> {
        let path = self.account_path()?;
        let bytes = tokio::fs::read(&path).await.ok()?;
        match serde_json::from_slice(&bytes) {
            Ok(a) => Some(a),
            Err(e) => {
                tracing::warn!(error = %e, "ignoring unreadable account.json");
                None
            }
        }
    }

    async fn write_account_file(&self, account: &Account) -> Result<(), AuthError> {
        let Some(path) = self.account_path() else {
            return Ok(());
        };
        let json = serde_json::to_vec_pretty(account).expect("account serialises");
        crate::fsutil::write_atomic(&path, &json)
            .await
            .map_err(|e| AuthError::Local(format!("couldn't save account.json: {e}")))
    }

    async fn remove_account_file(&self) {
        if let Some(path) = self.account_path() {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
}

#[cfg(test)]
mod tests;
