//! Atlassian sign-in (Jira handoff 3): OAuth 2.0 (3LO) with the system
//! browser and a redirect to a fixed localhost callback.
//!
//! Atlassian's flow differs from Google's in three ways that matter here:
//!
//! - **No PKCE.** The code exchange sends the client secret, which ships in
//!   the binary. What stops another program on the Mac using a code it
//!   caught on the fixed port is `state`: random, used once, checked
//!   exactly (in [`crate::auth::loopback`]).
//! - **One fixed callback URL**, `http://localhost:51735/callback`, which
//!   must match the app's setting in the developer console. If the port is
//!   taken, sign-in says so.
//! - **Rotating refresh tokens.** Each refresh returns a new refresh token
//!   and ends the old one, and using an old one later counts as a breach.
//!   So refreshes happen one at a time (the tokens lock is held across
//!   one), and the new token is saved to the Keychain before the access
//!   token is used.
//!
//! The app should be set to resource-level (site-restricted) grants, so a
//! token only works for the site chosen on the consent screen. Gatehouse
//! uses exactly one site either way.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{Endpoints, Site};
use crate::auth::loopback::{Loopback, SIGN_IN_TIMEOUT};
use crate::auth::{AuthError, OAuthClient, Secret};
use crate::secrets::SecretStore;
use crate::state::{Core, JiraStatus};

/// The callback port and path. The developer console's callback URL must be
/// exactly `http://localhost:51735/callback`.
pub const CALLBACK_PORT: u16 = 51735;
pub const CALLBACK_PATH: &str = "/callback";
/// Read-only Jira, who wrote what, and a refresh token.
pub const SCOPES: &str = "read:jira-work read:jira-user offline_access";
/// Added, by signing in again, the first time a profile turns on comments
/// or Set labels: Atlassian has no incremental consent.
pub const WRITE_SCOPES: &str = "write:jira-work";
/// For comments in service desk projects, which Gatehouse posts only as
/// internal notes. Asked for with [`WRITE_SCOPES`] only by builds made with
/// `GATEHOUSE_JIRA_SERVICE_DESK=1`, whose Atlassian app has the scope:
/// asking for a scope the app lacks makes the whole sign-in fail. Without
/// it, comments in service desks fail and everything else works.
pub const SERVICE_DESK_SCOPE: &str = "write:servicedesk-request";

/// Whether this build asks for [`SERVICE_DESK_SCOPE`].
pub fn service_desk_build() -> bool {
    option_env!("GATEHOUSE_JIRA_SERVICE_DESK") == Some("1")
}
/// Without this there's nothing to read.
const NEEDED_SCOPE: &str = "read:jira-work";
const ACCOUNT_FILE: &str = "jira-account.json";
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum JiraAuthError {
    #[error("This build of Gatehouse has no Atlassian client set up.")]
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
        "Port {CALLBACK_PORT} is in use, so Gatehouse can't receive the sign-in. Close whatever is using it and try again."
    )]
    PortTaken,
    #[error("Atlassian didn't grant read access to Jira. Sign in again and allow it.")]
    ScopeNotGranted,
    #[error("Atlassian didn't return a long-lived token. Sign in again.")]
    NoRefreshToken,
    #[error(
        "The sign-in doesn't give access to any Jira site. Sign in again and choose your site."
    )]
    NoSite,
    #[error(
        "The sign-in gives access to more than one Jira site, and Gatehouse works with one. Sign in again and choose one site."
    )]
    SeveralSites,
    #[error("Gatehouse needs you to sign in to Jira again.")]
    NeedsSignIn,
    #[error("Not signed in to Jira.")]
    SignedOut,
    #[error("Atlassian refused the token (invalid_grant).")]
    InvalidGrant,
    #[error("Atlassian returned an error: {0}")]
    Atlassian(String),
    #[error("Atlassian returned HTTP {0}.")]
    Http(u16),
    #[error("Couldn't reach Atlassian: {0}")]
    Network(String),
    #[error("Couldn't open the browser: {0}")]
    Browser(String),
    #[error("{0}")]
    Local(String),
}

impl JiraAuthError {
    fn network(e: reqwest::Error) -> Self {
        Self::Network(e.without_url().to_string())
    }

    /// The loopback listener's errors, in Atlassian's words.
    fn from_loopback(e: AuthError) -> Self {
        match e {
            AuthError::Cancelled => Self::Cancelled,
            AuthError::TimedOut => Self::TimedOut,
            AuthError::Denied => Self::Denied,
            AuthError::StateMismatch => Self::StateMismatch,
            AuthError::Google(m) => Self::Atlassian(m),
            other => Self::Local(other.to_string()),
        }
    }
}

/// Who is signed in, and to which site. Kept in `jira-account.json` so the
/// Keychain entry can be found after a restart. Not secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JiraAccount {
    pub account_id: String,
    pub name: String,
    pub site: Site,
    /// Atlassian granted the write scopes: comments and labels can work.
    #[serde(default)]
    pub can_write: bool,
    /// Atlassian granted [`SERVICE_DESK_SCOPE`]: internal notes can work.
    #[serde(default)]
    pub can_note: bool,
}

impl JiraAccount {
    /// The Keychain account name for the refresh token.
    fn keychain(&self) -> String {
        format!("jira:{}", self.account_id)
    }
}

#[derive(Default)]
struct Tokens {
    account: Option<JiraAccount>,
    refresh: Option<Secret>,
    access: Option<(Secret, Instant)>,
}

impl Tokens {
    fn status(&self, configured: bool) -> JiraStatus {
        match (&self.account, &self.refresh) {
            _ if !configured => JiraStatus::NotConfigured,
            (Some(a), Some(_)) => JiraStatus::SignedIn {
                name: a.name.clone(),
                site_url: a.site.url.clone(),
                site_name: a.site.name.clone(),
                can_write: a.can_write,
                can_note: a.can_note,
            },
            (Some(a), None) => JiraStatus::NeedsSignIn {
                name: a.name.clone(),
                site_url: a.site.url.clone(),
            },
            (None, _) => JiraStatus::SignedOut,
        }
    }
}

/// What Atlassian's token endpoint returns.
#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default = "an_hour")]
    expires_in: u64,
    #[serde(default)]
    scope: String,
    refresh_token: Option<String>,
}

fn an_hour() -> u64 {
    3600
}

pub struct JiraAuth {
    core: Core,
    client: Option<OAuthClient>,
    store: Arc<dyn SecretStore>,
    dir: Option<PathBuf>,
    http: reqwest::Client,
    endpoints: Endpoints,
    port: u16,
    /// Whether write sign-ins ask for [`SERVICE_DESK_SCOPE`] too.
    service_desk: bool,
    tokens: tokio::sync::Mutex<Tokens>,
    /// The signed-in site, readable without the async lock.
    site: Mutex<Option<Site>>,
    sign_in: Mutex<Option<(u64, CancellationToken)>>,
    next_attempt: std::sync::atomic::AtomicU64,
}

impl JiraAuth {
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
            port: CALLBACK_PORT,
            service_desk: service_desk_build(),
            tokens: Default::default(),
            site: Mutex::new(None),
            sign_in: Mutex::new(None),
            next_attempt: Default::default(),
        }
    }

    /// Ask for [`SERVICE_DESK_SCOPE`] with the write scopes, or don't,
    /// whatever this build says.
    pub fn with_service_desk(mut self, ask: bool) -> Self {
        self.service_desk = ask;
        self
    }

    /// Listen on another port (tests use 0: any free one).
    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    pub fn endpoints(&self) -> &Endpoints {
        &self.endpoints
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub fn configured(&self) -> bool {
        self.client.is_some()
    }

    /// Whether the signed-in account has the write scopes.
    pub async fn can_write(&self) -> bool {
        self.tokens
            .lock()
            .await
            .account
            .as_ref()
            .is_some_and(|a| a.can_write)
    }

    /// The signed-in site, if any.
    pub fn site(&self) -> Option<Site> {
        self.site.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set_site(&self, site: Option<Site>) {
        *self.site.lock().unwrap_or_else(|e| e.into_inner()) = site;
    }

    /// Restores the sign-in from the last run. No network.
    pub async fn load(&self) {
        let account = self.read_account_file().await;
        let refresh = match &account {
            Some(a) => match self.store_call(a.keychain(), |s, k| s.get(&k)).await {
                Ok(t) => t.map(Secret::new),
                Err(e) => {
                    tracing::warn!(error = %e, "couldn't read the Jira refresh token");
                    None
                }
            },
            None => None,
        };
        let mut t = self.tokens.lock().await;
        self.set_site(account.as_ref().map(|a| a.site.clone()));
        t.account = account;
        t.refresh = refresh;
        t.access = None;
        let status = t.status(self.configured());
        drop(t);
        self.core.update(|s| s.jira = status);
    }

    /// The whole sign-in, read-only. A second call cancels the first.
    pub async fn sign_in(
        &self,
        open_browser: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<JiraAccount, JiraAuthError> {
        self.sign_in_for(false, open_browser).await
    }

    /// The whole sign-in, asking for the write scopes too if `write`, or
    /// if they were granted before (so signing in again never loses them).
    pub async fn sign_in_for(
        &self,
        write: bool,
        open_browser: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<JiraAccount, JiraAuthError> {
        let write = write || self.can_write().await;
        let Some(client) = self.client.clone() else {
            return Err(JiraAuthError::NotConfigured);
        };
        let id = self
            .next_attempt
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let cancel = CancellationToken::new();
        if let Some((_, old)) = self.lock_sign_in().replace((id, cancel.clone())) {
            old.cancel();
        }
        self.core.update(|s| {
            s.jira = JiraStatus::SigningIn;
            s.jira_error = None;
        });
        let result = self.run_sign_in(&client, write, cancel, open_browser).await;
        {
            let mut slot = self.lock_sign_in();
            if slot.as_ref().is_some_and(|(n, _)| *n == id) {
                *slot = None;
            } else {
                return result;
            }
        }
        let status = self.tokens.lock().await.status(true);
        let error = match &result {
            Ok(_) | Err(JiraAuthError::Cancelled) => None,
            Err(e) => Some(e.to_string()),
        };
        if let Err(e) = &result {
            tracing::info!(error = %e, "Jira sign-in did not complete");
        }
        self.core.update(|s| {
            s.jira = status;
            s.jira_error = error;
        });
        result
    }

    async fn run_sign_in(
        &self,
        client: &OAuthClient,
        write: bool,
        cancel: CancellationToken,
        open_browser: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<JiraAccount, JiraAuthError> {
        let listener = Loopback::bind_fixed(self.port, CALLBACK_PATH)
            .await
            .map_err(|_| JiraAuthError::PortTaken)?;
        let redirect_uri = listener.redirect_uri();
        let state = random_state();
        let url = authorize_url(
            &self.endpoints,
            client,
            &redirect_uri,
            &state,
            write,
            write && self.service_desk,
        )?;
        open_browser(&url).map_err(JiraAuthError::Browser)?;
        let code = listener
            .wait_for_code(&state, SIGN_IN_TIMEOUT, cancel.clone())
            .await
            .map_err(JiraAuthError::from_loopback)?;

        let tokens = tokio::select! {
            r = self.token_call(client, json!({
                "grant_type": "authorization_code",
                "code": code.expose(),
                "redirect_uri": redirect_uri,
            })) => r?,
            _ = cancel.cancelled() => return Err(JiraAuthError::Cancelled),
        };
        if !tokens.scope.split_whitespace().any(|s| s == NEEDED_SCOPE) {
            return Err(JiraAuthError::ScopeNotGranted);
        }
        let refresh = tokens
            .refresh_token
            .map(Secret::new)
            .ok_or(JiraAuthError::NoRefreshToken)?;
        let access = Secret::new(tokens.access_token);
        let site = self.only_site(&access).await?;
        let (account_id, name) = self.myself(&access, &site).await?;
        if cancel.is_cancelled() {
            return Err(JiraAuthError::Cancelled);
        }
        let granted: Vec<&str> = tokens.scope.split_whitespace().collect();
        let account = JiraAccount {
            account_id,
            name,
            site,
            can_write: WRITE_SCOPES
                .split_whitespace()
                .all(|w| granted.contains(&w)),
            can_note: granted.contains(&SERVICE_DESK_SCOPE),
        };

        let mut t = self.tokens.lock().await;
        if let Some(old) = &t.account
            && old.keychain() != account.keychain()
        {
            let _ = self.store_call(old.keychain(), |s, k| s.delete(&k)).await;
        }
        let secret = refresh.expose().to_owned();
        self.store_call(account.keychain(), move |s, k| s.set(&k, &secret))
            .await
            .map_err(|e| JiraAuthError::Local(format!("couldn't save to the Keychain: {e}")))?;
        self.write_account_file(&account).await?;
        self.set_site(Some(account.site.clone()));
        t.account = Some(account.clone());
        t.refresh = Some(refresh);
        t.access = Some((
            access,
            Instant::now() + Duration::from_secs(tokens.expires_in),
        ));
        tracing::info!("signed in to Jira");
        Ok(account)
    }

    /// The one Jira site the token works with.
    async fn only_site(&self, access: &Secret) -> Result<Site, JiraAuthError> {
        let url = format!("{}/oauth/token/accessible-resources", self.endpoints.api);
        let v = self.get(&url, access).await?;
        let sites: Vec<Site> = v
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|r| {
                        r["scopes"]
                            .as_array()
                            .is_some_and(|s| s.iter().any(|x| x.as_str() == Some(NEEDED_SCOPE)))
                    })
                    .filter_map(|r| {
                        Some(Site {
                            cloud_id: r["id"].as_str()?.to_owned(),
                            url: r["url"].as_str()?.to_owned(),
                            name: r["name"].as_str().unwrap_or_default().to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        match sites.len() {
            0 => Err(JiraAuthError::NoSite),
            1 => Ok(sites.into_iter().next().expect("one")),
            _ => Err(JiraAuthError::SeveralSites),
        }
    }

    async fn myself(
        &self,
        access: &Secret,
        site: &Site,
    ) -> Result<(String, String), JiraAuthError> {
        let url = format!(
            "{}/ex/jira/{}/rest/api/3/myself",
            self.endpoints.api, site.cloud_id
        );
        let v = self.get(&url, access).await?;
        let id = v["accountId"]
            .as_str()
            .ok_or_else(|| JiraAuthError::Atlassian("no account id".into()))?;
        let name = v["displayName"].as_str().unwrap_or(id);
        Ok((id.to_owned(), name.to_owned()))
    }

    async fn get(&self, url: &str, access: &Secret) -> Result<Value, JiraAuthError> {
        let resp = self
            .http
            .get(url)
            .bearer_auth(access.expose())
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(JiraAuthError::network)?;
        if !resp.status().is_success() {
            return Err(JiraAuthError::Http(resp.status().as_u16()));
        }
        resp.json().await.map_err(JiraAuthError::network)
    }

    /// A call to the token endpoint, with the client's id and secret added.
    async fn token_call(
        &self,
        client: &OAuthClient,
        mut body: Value,
    ) -> Result<TokenResponse, JiraAuthError> {
        body["client_id"] = json!(client.client_id);
        body["client_secret"] = json!(client.client_secret.expose());
        let resp = self
            .http
            .post(&self.endpoints.token)
            .json(&body)
            .send()
            .await
            .map_err(JiraAuthError::network)?;
        let status = resp.status();
        if status.is_success() {
            return resp.json().await.map_err(JiraAuthError::network);
        }
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        match v["error"].as_str() {
            Some("invalid_grant") => Err(JiraAuthError::InvalidGrant),
            Some(e) => Err(JiraAuthError::Atlassian(e.to_owned())),
            None => Err(JiraAuthError::Http(status.as_u16())),
        }
    }

    pub fn cancel_sign_in(&self) {
        if let Some((_, cancel)) = self.lock_sign_in().as_ref() {
            cancel.cancel();
        }
    }

    /// Forgets the sign-in: the Keychain entry and `jira-account.json`.
    /// Atlassian has no revoke call for these tokens; the grant can be
    /// removed in the Atlassian account's Connected apps.
    pub async fn sign_out(&self) -> Result<(), JiraAuthError> {
        self.cancel_sign_in();
        let mut t = self.tokens.lock().await;
        t.refresh = None;
        t.access = None;
        if let Some(account) = t.account.take() {
            self.store_call(account.keychain(), |s, k| s.delete(&k))
                .await
                .map_err(|e| {
                    JiraAuthError::Local(format!("couldn't remove from the Keychain: {e}"))
                })?;
        }
        self.remove_account_file().await;
        self.set_site(None);
        let status = t.status(self.configured());
        drop(t);
        self.core.update(|s| {
            s.jira = status;
            s.jira_error = None;
        });
        tracing::info!("signed out of Jira");
        Ok(())
    }

    /// A current access token. Refreshing holds the lock, so two callers
    /// never refresh at once, and the new refresh token is in the Keychain
    /// before the access token is returned.
    pub async fn access_token(&self) -> Result<Secret, JiraAuthError> {
        let Some(client) = &self.client else {
            return Err(JiraAuthError::NotConfigured);
        };
        let mut t = self.tokens.lock().await;
        if let Some((token, expires)) = &t.access
            && *expires > Instant::now() + EXPIRY_MARGIN
        {
            return Ok(token.clone());
        }
        let Some(refresh) = t.refresh.clone() else {
            return Err(if t.account.is_some() {
                JiraAuthError::NeedsSignIn
            } else {
                JiraAuthError::SignedOut
            });
        };
        let result = self
            .token_call(
                client,
                json!({
                    "grant_type": "refresh_token",
                    "refresh_token": refresh.expose(),
                }),
            )
            .await;
        match result {
            Ok(tokens) => {
                if let Some(new) = tokens.refresh_token.map(Secret::new)
                    && new != refresh
                {
                    // The old token is spent: keep the new one in memory
                    // whatever happens, and on disk if the Keychain lets us.
                    if let Some(a) = &t.account {
                        let secret = new.expose().to_owned();
                        if let Err(e) = self
                            .store_call(a.keychain(), move |s, k| s.set(&k, &secret))
                            .await
                        {
                            tracing::warn!(error = %e, "couldn't save the new Jira refresh token");
                        }
                    }
                    t.refresh = Some(new);
                }
                let token = Secret::new(tokens.access_token);
                t.access = Some((
                    token.clone(),
                    Instant::now() + Duration::from_secs(tokens.expires_in),
                ));
                Ok(token)
            }
            Err(JiraAuthError::InvalidGrant) => {
                tracing::warn!("Jira refresh token rejected; the user needs to sign in again");
                t.refresh = None;
                t.access = None;
                if let Some(a) = &t.account {
                    let _ = self.store_call(a.keychain(), |s, k| s.delete(&k)).await;
                }
                let status = t.status(true);
                drop(t);
                self.core.update(|s| s.jira = status);
                Err(JiraAuthError::NeedsSignIn)
            }
            Err(e) => Err(e),
        }
    }

    pub async fn invalidate_access_token(&self) {
        self.tokens.lock().await.access = None;
    }

    fn lock_sign_in(&self) -> std::sync::MutexGuard<'_, Option<(u64, CancellationToken)>> {
        self.sign_in.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn store_call<T: Send + 'static>(
        &self,
        key: String,
        f: impl FnOnce(&dyn SecretStore, String) -> Result<T, crate::secrets::StoreError>
        + Send
        + 'static,
    ) -> Result<T, crate::secrets::StoreError> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || f(&*store, key))
            .await
            .map_err(|e| crate::secrets::StoreError(e.to_string()))?
    }

    fn account_path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(ACCOUNT_FILE))
    }

    async fn read_account_file(&self) -> Option<JiraAccount> {
        let bytes = tokio::fs::read(self.account_path()?).await.ok()?;
        serde_json::from_slice(&bytes)
            .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable jira-account.json"))
            .ok()
    }

    async fn write_account_file(&self, account: &JiraAccount) -> Result<(), JiraAuthError> {
        let Some(path) = self.account_path() else {
            return Ok(());
        };
        let json = serde_json::to_vec_pretty(account).expect("account serialises");
        crate::fsutil::write_atomic(&path, &json)
            .await
            .map_err(|e| JiraAuthError::Local(format!("couldn't save jira-account.json: {e}")))
    }

    async fn remove_account_file(&self) {
        if let Some(path) = self.account_path() {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
}

fn random_state() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("the OS has random numbers");
    URL_SAFE_NO_PAD.encode(b)
}

/// The consent page's URL.
pub fn authorize_url(
    ep: &Endpoints,
    client: &OAuthClient,
    redirect_uri: &str,
    state: &str,
    write: bool,
    service_desk: bool,
) -> Result<String, JiraAuthError> {
    let mut scopes = SCOPES.to_owned();
    if write {
        scopes = format!("{scopes} {WRITE_SCOPES}");
    }
    if service_desk {
        scopes = format!("{scopes} {SERVICE_DESK_SCOPE}");
    }
    let mut url =
        url::Url::parse(&ep.authorize).map_err(|e| JiraAuthError::Local(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("audience", "api.atlassian.com")
        .append_pair("client_id", &client.client_id)
        .append_pair("scope", &scopes)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("state", state)
        .append_pair("response_type", "code")
        .append_pair("prompt", "consent");
    Ok(url.to_string())
}

#[cfg(test)]
mod tests;
