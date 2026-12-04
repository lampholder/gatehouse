use std::collections::HashMap;

use super::*;
use crate::secrets::MemoryStore;
use crate::testutil::FakeGoogle;

struct Setup {
    core: Core,
    fake: FakeGoogle,
    store: Arc<MemoryStore>,
    dir: tempfile::TempDir,
}

impl Setup {
    async fn new() -> Self {
        Self {
            core: Core::new(),
            fake: FakeGoogle::start().await,
            store: Arc::new(MemoryStore::default()),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    /// A fresh `Auth`, as after an app restart, sharing the store and dir.
    async fn auth(&self) -> Auth {
        let auth = Auth::new(
            self.core.clone(),
            Some(OAuthClient {
                client_id: "client-id".into(),
                client_secret: Secret::new("client-secret".into()),
            }),
            self.store.clone(),
            Some(self.dir.path().to_owned()),
            Auth::http_client(),
            self.fake.endpoints.clone(),
        );
        auth.load().await;
        auth
    }
}

/// Plays the user's browser: approves at "Google" and follows the redirect
/// with `code`.
fn browser(fake: &FakeGoogle, code: &'static str) -> impl FnOnce(&str) -> Result<(), String> {
    let fake = fake.clone();
    move |url: &str| {
        let q: HashMap<String, String> = url::Url::parse(url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        fake.behave(|b| b.expected_challenge = Some(q["code_challenge"].clone()));
        let redirect = format!(
            "{}/?state={}&code={code}",
            q["redirect_uri"],
            url::form_urlencoded::byte_serialize(q["state"].as_bytes()).collect::<String>()
        );
        tokio::spawn(async move {
            reqwest::get(redirect).await.unwrap();
        });
        Ok(())
    }
}

#[tokio::test]
async fn sign_in_stores_the_token_and_survives_a_restart() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    assert_eq!(s.core.snapshot().google, GoogleStatus::SignedOut);

    let account = auth.sign_in(browser(&s.fake, "good-code")).await.unwrap();
    assert_eq!(account.email, "ada@example.com");
    assert_eq!(
        s.core.snapshot().google,
        GoogleStatus::SignedIn {
            email: "ada@example.com".into(),
            name: "Ada Lovelace".into()
        }
    );
    assert_eq!(
        s.store.get("ada@example.com").unwrap().as_deref(),
        Some("refresh-1")
    );
    // account.json holds the account and nothing secret.
    let file = std::fs::read_to_string(s.dir.path().join("account.json")).unwrap();
    assert!(file.contains("ada@example.com"));
    assert!(!file.contains("refresh") && !file.contains("access"));

    // The exchange sent the code, the verifier and the same redirect URI.
    let exchange = &s.fake.requests_to("/token")[0];
    assert_eq!(exchange.form["grant_type"], "authorization_code");
    assert!(exchange.form["redirect_uri"].starts_with("http://127.0.0.1:"));
    assert_eq!(exchange.form["client_secret"], "client-secret");

    // Restart: a new Auth finds the account without any network call.
    let before = s.fake.requests.lock().unwrap().len();
    drop(auth);
    let core2 = Core::new();
    let auth2 = Auth::new(
        core2.clone(),
        Some(OAuthClient {
            client_id: "client-id".into(),
            client_secret: Secret::new("client-secret".into()),
        }),
        s.store.clone(),
        Some(s.dir.path().to_owned()),
        Auth::http_client(),
        s.fake.endpoints.clone(),
    );
    auth2.load().await;
    assert!(matches!(
        core2.snapshot().google,
        GoogleStatus::SignedIn { .. }
    ));
    assert_eq!(s.fake.requests.lock().unwrap().len(), before);
    // ...and refreshes to get an access token.
    assert_eq!(auth2.access_token().await.unwrap().expose(), "access-2");
}

#[tokio::test]
async fn pkce_verifier_must_match() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    let fake = s.fake.clone();
    let wrong_challenge = move |url: &str| {
        let r = browser(&fake, "good-code")(url);
        fake.behave(|b| b.expected_challenge = Some("not-the-challenge".into()));
        r
    };
    let err = auth.sign_in(wrong_challenge).await.unwrap_err();
    assert!(matches!(err, AuthError::InvalidGrant), "{err:?}");
    assert_eq!(s.core.snapshot().google, GoogleStatus::SignedOut);
    assert!(s.core.snapshot().google_error.is_some());
}

#[tokio::test]
async fn unticking_drive_on_the_consent_screen_fails_sign_in() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    s.fake.behave(|b| b.granted_scope = "openid email".into());
    let err = auth
        .sign_in(browser(&s.fake, "good-code"))
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::ScopeNotGranted));
    assert_eq!(s.core.snapshot().google, GoogleStatus::SignedOut);
    assert!(s.store.get("ada@example.com").unwrap().is_none());
    assert_eq!(s.fake.requests_to("/revoke").len(), 1);
}

#[tokio::test]
async fn access_token_is_cached_then_refreshed() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    auth.sign_in(browser(&s.fake, "good-code")).await.unwrap();
    // Issued at sign-in and still fresh.
    assert_eq!(auth.access_token().await.unwrap().expose(), "access-1");
    assert_eq!(s.fake.requests_to("/token").len(), 1);

    auth.invalidate_access_token().await;
    assert_eq!(auth.access_token().await.unwrap().expose(), "access-2");
    let refresh = &s.fake.requests_to("/token")[1];
    assert_eq!(refresh.form["grant_type"], "refresh_token");
    assert_eq!(refresh.form["refresh_token"], "refresh-1");
}

#[tokio::test]
async fn tokens_about_to_expire_are_refreshed() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    s.fake.behave(|b| b.access_ttl = 30); // inside the 60 s margin
    auth.sign_in(browser(&s.fake, "good-code")).await.unwrap();
    assert_eq!(auth.access_token().await.unwrap().expose(), "access-2");
}

#[tokio::test]
async fn invalid_grant_means_sign_in_again() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    auth.sign_in(browser(&s.fake, "good-code")).await.unwrap();
    auth.invalidate_access_token().await;
    s.fake
        .behave(|b| b.refresh_fails_with = Some("invalid_grant"));

    let err = auth.access_token().await.unwrap_err();
    assert!(matches!(err, AuthError::NeedsSignIn));
    assert_eq!(err.to_string(), gatehouse_shared::messages::NEEDS_SIGN_IN);
    assert_eq!(
        s.core.snapshot().google,
        GoogleStatus::NeedsSignIn {
            email: "ada@example.com".into()
        }
    );
    assert!(s.store.get("ada@example.com").unwrap().is_none());
    // No more refresh attempts until the user signs in.
    let calls = s.fake.requests_to("/token").len();
    assert!(matches!(
        auth.access_token().await,
        Err(AuthError::NeedsSignIn)
    ));
    assert_eq!(s.fake.requests_to("/token").len(), calls);

    // After a restart it still says so.
    s.auth().await;
    assert!(matches!(
        s.core.snapshot().google,
        GoogleStatus::NeedsSignIn { .. }
    ));

    // Signing in again fixes it.
    s.fake.behave(|b| b.refresh_fails_with = None);
    auth.sign_in(browser(&s.fake, "good-code")).await.unwrap();
    assert!(matches!(
        s.core.snapshot().google,
        GoogleStatus::SignedIn { .. }
    ));
}

#[tokio::test]
async fn other_refresh_errors_keep_the_token() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    auth.sign_in(browser(&s.fake, "good-code")).await.unwrap();
    auth.invalidate_access_token().await;
    s.fake
        .behave(|b| b.refresh_fails_with = Some("temporarily_unavailable"));
    assert!(matches!(
        auth.access_token().await,
        Err(AuthError::Google(_))
    ));
    assert!(matches!(
        s.core.snapshot().google,
        GoogleStatus::SignedIn { .. }
    ));
    assert!(s.store.get("ada@example.com").unwrap().is_some());
}

#[tokio::test]
async fn sign_out_forgets_everything() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    auth.sign_in(browser(&s.fake, "good-code")).await.unwrap();
    auth.sign_out().await.unwrap();
    assert_eq!(s.core.snapshot().google, GoogleStatus::SignedOut);
    assert!(s.store.get("ada@example.com").unwrap().is_none());
    assert!(!s.dir.path().join("account.json").exists());
    assert!(matches!(
        auth.access_token().await,
        Err(AuthError::SignedOut)
    ));
    // Revoke runs in the background.
    for _ in 0..50 {
        if !s.fake.requests_to("/revoke").is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(s.fake.requests_to("/revoke")[0].form["token"], "refresh-1");
}

#[tokio::test]
async fn cancel_returns_to_the_previous_state() {
    let s = Setup::new().await;
    let auth = Arc::new(s.auth().await);
    let a = auth.clone();
    // A browser that never comes back.
    let task = tokio::spawn(async move { a.sign_in(|_| Ok(())).await });
    while s.core.snapshot().google != GoogleStatus::SigningIn {
        tokio::task::yield_now().await;
    }
    auth.cancel_sign_in();
    assert!(matches!(task.await.unwrap(), Err(AuthError::Cancelled)));
    assert_eq!(s.core.snapshot().google, GoogleStatus::SignedOut);
    assert_eq!(s.core.snapshot().google_error, None);
}

#[tokio::test]
async fn browser_failure_is_reported() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    let err = auth
        .sign_in(|_| Err("no browser".into()))
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::Browser(_)));
    assert!(
        s.core
            .snapshot()
            .google_error
            .unwrap()
            .contains("no browser")
    );
}

#[tokio::test]
async fn no_client_means_not_configured() {
    let s = Setup::new().await;
    let auth = Auth::new(
        s.core.clone(),
        None,
        s.store.clone(),
        None,
        Auth::http_client(),
        s.fake.endpoints.clone(),
    );
    auth.load().await;
    assert_eq!(s.core.snapshot().google, GoogleStatus::NotConfigured);
    assert!(matches!(
        auth.sign_in(|_| Ok(())).await,
        Err(AuthError::NotConfigured)
    ));
    assert!(matches!(
        auth.access_token().await,
        Err(AuthError::NotConfigured)
    ));
}

#[test]
fn secrets_never_print() {
    let s = Secret::new("ya29.real-token".into());
    assert_eq!(format!("{s:?}"), "Secret(…)");
    let c = OAuthClient {
        client_id: "id".into(),
        client_secret: Secret::new("shh".into()),
    };
    assert!(!format!("{c:?}").contains("shh"));
}

#[tokio::test]
async fn edit_access_is_remembered_and_follows_google() {
    use super::google::{DRIVE, DRIVE_READONLY};
    let s = Setup::new().await;
    let auth = s.auth().await;
    s.fake
        .behave(|b| b.granted_scope = format!("{DRIVE_READONLY} {DRIVE}"));
    let fake = s.fake.clone();
    let asked = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let seen = asked.clone();
    let open = move |url: &str| {
        let q: HashMap<String, String> = url::Url::parse(url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        *seen.lock().unwrap() = q["scope"].clone();
        browser(&fake, "good-code")(url)
    };
    let account = auth.sign_in_with(true, open).await.unwrap();
    assert!(account.can_edit);
    assert_eq!(*asked.lock().unwrap(), format!("{DRIVE_READONLY} {DRIVE}"));
    assert!(s.core.snapshot().google_can_edit);

    // A restart remembers it.
    let auth = s.auth().await;
    assert!(s.core.snapshot().google_can_edit);
    // Taken back in the Google account: the next refresh says so.
    s.fake.behave(|b| b.granted_scope = DRIVE_READONLY.into());
    auth.access_token().await.unwrap();
    assert!(!s.core.snapshot().google_can_edit);
    let auth = s.auth().await;
    assert!(!s.core.snapshot().google_can_edit);
    // Signing out forgets it.
    auth.sign_out().await.unwrap();
    assert!(!s.core.snapshot().google_can_edit);
}

#[tokio::test]
async fn a_plain_sign_in_grants_no_edits() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    auth.sign_in(browser(&s.fake, "good-code")).await.unwrap();
    assert!(!s.core.snapshot().google_can_edit);
}
