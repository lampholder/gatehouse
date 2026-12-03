//! Google's OAuth endpoints (spec 4.1). Hand-written over `reqwest`: three
//! small POSTs are easier to audit than a general OAuth library.

use serde::Deserialize;

use super::{Account, AuthError, OAuthClient, Secret};

/// Spec 4.1: Drive read-only, plus `openid email` to show who is signed in.
pub const DRIVE_READONLY: &str = "https://www.googleapis.com/auth/drive.readonly";
pub const SCOPES: &str = "https://www.googleapis.com/auth/drive.readonly openid email";

/// Where requests go. Tests point these at a local fake.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    pub revoke: String,
    pub drive: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            authorize: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
            drive: "https://www.googleapis.com/drive/v3".into(),
        }
    }
}

/// The URL to open in the system browser (spec 4.1 step 3).
pub fn authorize_url(
    ep: &Endpoints,
    client_id: &str,
    redirect_uri: &str,
    challenge: &str,
    state: &str,
) -> String {
    let mut url = url::Url::parse(&ep.authorize).expect("authorize endpoint is a valid URL");
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPES)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("include_granted_scopes", "true");
    url.into()
}

/// A token endpoint reply. Only built from JSON, never printed.
#[derive(Deserialize)]
struct RawTokens {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
    #[serde(default)]
    scope: String,
}

pub struct Tokens {
    pub access_token: Secret,
    pub expires_in: u64,
    pub refresh_token: Option<Secret>,
    pub scope: String,
}

impl Tokens {
    /// Google's consent screen lets people untick Drive. Without it there's
    /// nothing for Gatehouse to do.
    pub fn has_drive_readonly(&self) -> bool {
        self.scope.split(' ').any(|s| s == DRIVE_READONLY)
    }
}

#[derive(Deserialize)]
struct TokenError {
    error: String,
}

/// Spec 4.1 step 5.
pub async fn exchange_code(
    http: &reqwest::Client,
    ep: &Endpoints,
    client: &OAuthClient,
    code: &Secret,
    verifier: &Secret,
    redirect_uri: &str,
) -> Result<Tokens, AuthError> {
    post_token(
        http,
        ep,
        &[
            ("grant_type", "authorization_code"),
            ("code", code.expose()),
            ("code_verifier", verifier.expose()),
            ("redirect_uri", redirect_uri),
            ("client_id", &client.client_id),
            ("client_secret", client.client_secret.expose()),
        ],
    )
    .await
}

/// Spec 4.1 step 7. `invalid_grant` becomes [`AuthError::InvalidGrant`].
pub async fn refresh(
    http: &reqwest::Client,
    ep: &Endpoints,
    client: &OAuthClient,
    refresh_token: &Secret,
) -> Result<Tokens, AuthError> {
    post_token(
        http,
        ep,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.expose()),
            ("client_id", &client.client_id),
            ("client_secret", client.client_secret.expose()),
        ],
    )
    .await
}

async fn post_token(
    http: &reqwest::Client,
    ep: &Endpoints,
    form: &[(&str, &str)],
) -> Result<Tokens, AuthError> {
    let resp = http
        .post(&ep.token)
        .form(form)
        .send()
        .await
        .map_err(AuthError::network)?;
    let status = resp.status();
    if !status.is_success() {
        // Only the error code is kept. `error_description` is free text and
        // not needed.
        let code = resp
            .json::<TokenError>()
            .await
            .map(|e| e.error)
            .unwrap_or_default();
        return Err(match code.as_str() {
            "invalid_grant" => AuthError::InvalidGrant,
            "" => AuthError::Http(status.as_u16()),
            _ => AuthError::Google(code),
        });
    }
    let raw: RawTokens = resp.json().await.map_err(AuthError::network)?;
    Ok(Tokens {
        access_token: Secret::new(raw.access_token),
        expires_in: raw.expires_in,
        refresh_token: raw.refresh_token.map(Secret::new),
        scope: raw.scope,
    })
}

/// Best effort; signing out goes ahead locally whatever happens here.
pub async fn revoke(http: &reqwest::Client, ep: &Endpoints, token: &Secret) {
    let result = http
        .post(&ep.revoke)
        .form(&[("token", token.expose())])
        .send()
        .await;
    match result {
        Ok(r) if r.status().is_success() => {}
        Ok(r) => tracing::info!(status = r.status().as_u16(), "token revoke not accepted"),
        Err(_) => tracing::info!("token revoke request failed"),
    }
}

#[derive(Deserialize)]
struct About {
    user: AboutUser,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AboutUser {
    email_address: String,
    #[serde(default)]
    display_name: String,
}

/// Who signed in, from Drive's `about` (needs only `drive.readonly`).
pub async fn fetch_account(
    http: &reqwest::Client,
    ep: &Endpoints,
    access_token: &Secret,
) -> Result<Account, AuthError> {
    let resp = http
        .get(format!("{}/about", ep.drive))
        .query(&[("fields", "user(displayName,emailAddress)")])
        .bearer_auth(access_token.expose())
        .send()
        .await
        .map_err(AuthError::network)?;
    if !resp.status().is_success() {
        return Err(AuthError::Http(resp.status().as_u16()));
    }
    let about: About = resp.json().await.map_err(AuthError::network)?;
    Ok(Account {
        email: about.user.email_address,
        name: about.user.display_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_has_every_spec_parameter() {
        let url = authorize_url(
            &Endpoints::default(),
            "id.apps.googleusercontent.com",
            "http://127.0.0.1:5555",
            "chal",
            "st",
        );
        let parsed = url::Url::parse(&url).unwrap();
        assert_eq!(parsed.host_str(), Some("accounts.google.com"));
        let q: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], "id.apps.googleusercontent.com");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5555");
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["scope"], SCOPES);
        assert_eq!(q["code_challenge"], "chal");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["state"], "st");
        assert_eq!(q["access_type"], "offline");
        assert_eq!(q["prompt"], "consent");
        assert_eq!(q["include_granted_scopes"], "true");
        assert!(!q.contains_key("client_secret"));
    }

    #[test]
    fn drive_scope_check() {
        let t = |scope: &str| Tokens {
            access_token: Secret::new("a".into()),
            expires_in: 1,
            refresh_token: None,
            scope: scope.into(),
        };
        assert!(
            t("openid https://www.googleapis.com/auth/drive.readonly email").has_drive_readonly()
        );
        assert!(!t("openid email").has_drive_readonly());
        assert!(!t("https://www.googleapis.com/auth/drive.readonly.metadata").has_drive_readonly());
    }
}
