use std::collections::HashMap;

use super::*;
use crate::secrets::MemoryStore;
use crate::testutil::FakeAtlassian;

struct Setup {
    core: Core,
    fake: FakeAtlassian,
    store: Arc<MemoryStore>,
    dir: tempfile::TempDir,
}

impl Setup {
    async fn new() -> Self {
        Self {
            core: Core::new(),
            fake: FakeAtlassian::start().await,
            store: Arc::new(MemoryStore::default()),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    /// A fresh `JiraAuth`, as after a restart, sharing the store and dir.
    async fn auth(&self) -> JiraAuth {
        let auth = JiraAuth::new(
            self.core.clone(),
            Some(OAuthClient {
                client_id: "client-id".into(),
                client_secret: Secret::new("client-secret".into()),
            }),
            self.store.clone(),
            Some(self.dir.path().to_owned()),
            crate::auth::Auth::http_client(),
            self.fake.endpoints.clone(),
        )
        .with_port(0);
        auth.load().await;
        auth
    }
}

/// Plays the browser: checks the consent URL, then follows the redirect
/// with `code` (and the state it was given, unless `state` overrides it).
fn browser(
    code: &'static str,
    state: Option<&'static str>,
) -> impl FnOnce(&str) -> Result<(), String> {
    browser_asking(code, state, SCOPES.to_owned())
}

/// `browser`, expecting the consent page to ask for `scopes`.
fn browser_asking(
    code: &'static str,
    state: Option<&'static str>,
    scopes: String,
) -> impl FnOnce(&str) -> Result<(), String> {
    move |url: &str| {
        let q: HashMap<String, String> = url::Url::parse(url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        assert_eq!(q["audience"], "api.atlassian.com");
        assert_eq!(q["scope"], scopes);
        assert_eq!(q["prompt"], "consent");
        assert!(q["redirect_uri"].ends_with("/callback"));
        assert!(q["state"].len() >= 40);
        let redirect = format!(
            "{}?state={}&code={code}",
            q["redirect_uri"].replace("localhost", "127.0.0.1"),
            state.unwrap_or(&q["state"])
        );
        tokio::spawn(async move {
            reqwest::get(redirect).await.unwrap();
        });
        Ok(())
    }
}

#[tokio::test]
async fn signs_in_finds_the_site_and_survives_a_restart() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    let account = auth.sign_in(browser("good-code", None)).await.unwrap();
    assert_eq!(account.name, "Ada Lovelace");
    assert_eq!(account.site.cloud_id, "cloud-1");
    assert_eq!(
        s.core.snapshot().jira,
        JiraStatus::SignedIn {
            name: "Ada Lovelace".into(),
            site_url: "https://example.atlassian.net".into(),
            site_name: "example".into(),
            can_write: false,
            can_note: false,
        }
    );
    // The secret went to the token endpoint; the refresh token is in the
    // store, not in the account file.
    let token_req = &s.fake.requests_to("/oauth/token")[0];
    let body: Value = serde_json::from_slice(&token_req.body).unwrap();
    assert_eq!(body["client_secret"], "client-secret");
    assert_eq!(
        s.store.get("jira:acc-1").unwrap().as_deref(),
        Some("refresh-1")
    );
    let file = std::fs::read_to_string(s.dir.path().join(ACCOUNT_FILE)).unwrap();
    assert!(!file.contains("refresh"));

    let again = s.auth().await;
    assert_eq!(again.site().unwrap().cloud_id, "cloud-1");
    // A restart has no access token, so the first call refreshes.
    assert_eq!(again.access_token().await.unwrap().expose(), "access-2");
}

#[tokio::test]
async fn a_wrong_state_or_code_fails() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    let r = auth.sign_in(browser("good-code", Some("forged"))).await;
    assert!(matches!(r, Err(JiraAuthError::StateMismatch)), "{r:?}");
    let r = auth.sign_in(browser("bad-code", None)).await;
    assert!(matches!(r, Err(JiraAuthError::InvalidGrant)), "{r:?}");
    assert_eq!(s.core.snapshot().jira, JiraStatus::SignedOut);
    assert!(s.core.snapshot().jira_error.is_some());
}

#[tokio::test]
async fn one_site_exactly() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    s.fake.behave(|b| b.sites = serde_json::json!([]));
    let r = auth.sign_in(browser("good-code", None)).await;
    assert!(matches!(r, Err(JiraAuthError::NoSite)), "{r:?}");

    let site = |id: &str| {
        serde_json::json!({"id": id, "url": format!("https://{id}.atlassian.net"), "name": id,
            "scopes": ["read:jira-work"]})
    };
    s.fake
        .behave(|b| b.sites = serde_json::json!([site("one"), site("two")]));
    let r = auth.sign_in(browser("good-code", None)).await;
    assert!(matches!(r, Err(JiraAuthError::SeveralSites)), "{r:?}");

    // A site without Jira (Confluence only) doesn't count.
    s.fake.behave(|b| {
        b.sites = serde_json::json!([site("one"), {"id": "conf", "url": "https://c.atlassian.net",
            "name": "c", "scopes": ["read:confluence-content.all"]}])
    });
    let a = auth.sign_in(browser("good-code", None)).await.unwrap();
    assert_eq!(a.site.cloud_id, "one");
}

#[tokio::test]
async fn write_access_is_asked_for_only_when_wanted_and_then_kept() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    let all = format!("{SCOPES} {WRITE_SCOPES}");
    s.fake
        .behave(|b| b.scope = format!("{SCOPES} {WRITE_SCOPES}"));
    let a = auth
        .sign_in_for(true, browser_asking("good-code", None, all.clone()))
        .await
        .unwrap();
    assert!(a.can_write);
    assert!(auth.can_write().await);
    assert!(matches!(
        s.core.snapshot().jira,
        JiraStatus::SignedIn {
            can_write: true,
            ..
        }
    ));
    // Signing in again later asks for them again, so they're never lost;
    // and after a restart the account still says so.
    auth.sign_in_for(false, browser_asking("good-code", None, all))
        .await
        .unwrap();
    assert!(s.auth().await.can_write().await);
    // Atlassian may grant less than asked for.
    let s = Setup::new().await;
    let auth = s.auth().await;
    let a = auth
        .sign_in_for(
            true,
            browser_asking("good-code", None, format!("{SCOPES} {WRITE_SCOPES}")),
        )
        .await
        .unwrap();
    assert!(!a.can_write);
}

#[tokio::test]
async fn the_service_desk_scope_is_asked_for_only_by_builds_that_have_it() {
    let s = Setup::new().await;
    let all = format!("{SCOPES} {WRITE_SCOPES} {SERVICE_DESK_SCOPE}");
    s.fake.behave(|b| b.scope = all.clone());
    let auth = s.auth().await.with_service_desk(true);
    let a = auth
        .sign_in_for(true, browser_asking("good-code", None, all.clone()))
        .await
        .unwrap();
    assert!(a.can_write && a.can_note);
    assert!(matches!(
        s.core.snapshot().jira,
        JiraStatus::SignedIn { can_note: true, .. }
    ));
    // A read-only sign-in never asks for it.
    let s = Setup::new().await;
    let auth = s.auth().await.with_service_desk(true);
    let a = auth
        .sign_in(browser_asking("good-code", None, SCOPES.to_owned()))
        .await
        .unwrap();
    assert!(!a.can_note);
}

#[tokio::test]
async fn read_access_must_be_granted() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    s.fake
        .behave(|b| b.scope = "read:jira-user offline_access".into());
    let r = auth.sign_in(browser("good-code", None)).await;
    assert!(matches!(r, Err(JiraAuthError::ScopeNotGranted)), "{r:?}");
}

#[tokio::test]
async fn refresh_tokens_rotate_and_are_saved_first() {
    let s = Setup::new().await;
    s.fake.behave(|b| b.access_ttl = 0);
    let auth = s.auth().await;
    auth.sign_in(browser("good-code", None)).await.unwrap();
    // Every call refreshes (the token is already expired), and each refresh
    // spends the last refresh token.
    assert_eq!(auth.access_token().await.unwrap().expose(), "access-2");
    assert_eq!(
        s.store.get("jira:acc-1").unwrap().as_deref(),
        Some("refresh-2")
    );
    assert_eq!(auth.access_token().await.unwrap().expose(), "access-3");
    assert_eq!(
        s.store.get("jira:acc-1").unwrap().as_deref(),
        Some("refresh-3")
    );
    // Concurrent callers refresh one at a time, never with a spent token.
    let auth = Arc::new(auth);
    let calls: Vec<_> = (0..5)
        .map(|_| {
            let a = auth.clone();
            tokio::spawn(async move { a.access_token().await })
        })
        .collect();
    for c in calls {
        c.await.unwrap().unwrap();
    }
    assert!(s.store.get("jira:acc-1").unwrap().is_some());
    // A restart picks up the newest one.
    let again = s.auth().await;
    again.access_token().await.unwrap();
}

#[tokio::test]
async fn a_rejected_refresh_token_means_signing_in_again() {
    let s = Setup::new().await;
    s.fake.behave(|b| b.access_ttl = 0);
    let auth = s.auth().await;
    auth.sign_in(browser("good-code", None)).await.unwrap();
    s.fake
        .behave(|b| b.refresh_fails_with = Some("invalid_grant"));
    let r = auth.access_token().await;
    assert!(matches!(r, Err(JiraAuthError::NeedsSignIn)), "{r:?}");
    assert!(matches!(
        s.core.snapshot().jira,
        JiraStatus::NeedsSignIn { .. }
    ));
    assert_eq!(s.store.get("jira:acc-1").unwrap(), None);
}

#[tokio::test]
async fn signing_out_forgets_everything() {
    let s = Setup::new().await;
    let auth = s.auth().await;
    auth.sign_in(browser("good-code", None)).await.unwrap();
    auth.sign_out().await.unwrap();
    assert_eq!(s.core.snapshot().jira, JiraStatus::SignedOut);
    assert_eq!(s.store.get("jira:acc-1").unwrap(), None);
    assert!(!s.dir.path().join(ACCOUNT_FILE).exists());
    assert!(auth.site().is_none());
    assert!(matches!(
        auth.access_token().await,
        Err(JiraAuthError::SignedOut)
    ));
}

#[tokio::test]
async fn no_client_means_not_configured() {
    let s = Setup::new().await;
    let auth = JiraAuth::new(
        s.core.clone(),
        None,
        s.store.clone(),
        None,
        crate::auth::Auth::http_client(),
        s.fake.endpoints.clone(),
    );
    auth.load().await;
    assert_eq!(s.core.snapshot().jira, JiraStatus::NotConfigured);
    assert!(matches!(
        auth.sign_in(|_| Ok(())).await,
        Err(JiraAuthError::NotConfigured)
    ));
}
