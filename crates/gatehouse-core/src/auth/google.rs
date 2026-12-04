//! Google's OAuth endpoints (spec 4.1), through the `oauth2` crate: the
//! authorize URL with PKCE and `state`, the code exchange, refresh and
//! revoke. Its HTTP goes through Gatehouse's own `reqwest` client (see
//! [`Http`]), which doesn't follow redirects.
//!
//! The account lookup at the end is a Drive call, not OAuth, and stays here
//! because sign-in needs it.

use std::borrow::Cow;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use oauth2::basic::{BasicClient, BasicErrorResponse, BasicErrorResponseType};
use oauth2::{
    AccessToken, AsyncHttpClient, AuthType, AuthUrl, AuthorizationCode, ClientId, ClientSecret,
    CsrfToken, EndpointNotSet, EndpointSet, HttpRequest, HttpResponse, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, RefreshToken, RequestTokenError, RevocationUrl, Scope,
    StandardRevocableToken, TokenResponse, TokenUrl,
};
use serde::Deserialize;

use super::{Account, AuthError, OAuthClient, Secret};

/// The scope every sign-in asks for (spec 4.1). Who is signed in comes from
/// Drive's `about`, so `openid email` isn't needed.
pub const DRIVE_READONLY: &str = "https://www.googleapis.com/auth/drive.readonly";
/// Asked for too only when the user turns edits on (spec 4.1, phase 6), as
/// an incremental grant. The Docs and Sheets APIs accept it for writes.
pub const DRIVE: &str = "https://www.googleapis.com/auth/drive";

/// If Google leaves `expires_in` out, assume its usual hour.
const DEFAULT_EXPIRY: Duration = Duration::from_secs(3600);

/// Where requests go. Tests point these at a local fake.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    pub revoke: String,
    pub drive: String,
    pub sheets: String,
    pub docs: String,
    /// Drive's upload endpoint, for writing file content.
    pub upload: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            authorize: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
            drive: "https://www.googleapis.com/drive/v3".into(),
            sheets: "https://sheets.googleapis.com/v4".into(),
            docs: "https://docs.googleapis.com/v1".into(),
            upload: "https://www.googleapis.com/upload/drive/v3".into(),
        }
    }
}

type Client = BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointSet, EndpointSet>;

fn client(ep: &Endpoints, c: &OAuthClient) -> Result<Client, AuthError> {
    let bad = |e: url::ParseError| AuthError::Local(format!("bad Google endpoint: {e}"));
    Ok(BasicClient::new(ClientId::new(c.client_id.clone()))
        .set_client_secret(ClientSecret::new(c.client_secret.expose().to_owned()))
        // Client ID and secret in the form body, as Google documents for
        // desktop apps.
        .set_auth_type(AuthType::RequestBody)
        .set_auth_uri(AuthUrl::new(ep.authorize.clone()).map_err(bad)?)
        .set_token_uri(TokenUrl::new(ep.token.clone()).map_err(bad)?)
        .set_revocation_url(RevocationUrl::new(ep.revoke.clone()).map_err(bad)?))
}

fn redirect(uri: &str) -> Result<RedirectUrl, AuthError> {
    RedirectUrl::new(uri.to_owned()).map_err(|e| AuthError::Local(format!("bad redirect URI: {e}")))
}

/// What a sign-in needs to remember between opening the browser and the
/// redirect.
pub struct AuthorizeRequest {
    /// The URL to open in the system browser (spec 4.1 step 3).
    pub url: String,
    pub state: Secret,
    pub verifier: PkceCodeVerifier,
}

/// Builds the authorize URL with a fresh PKCE (S256) pair and `state`.
/// With `edit`, asks for [`DRIVE`] as well.
pub fn authorize(
    ep: &Endpoints,
    c: &OAuthClient,
    redirect_uri: &str,
    edit: bool,
) -> Result<AuthorizeRequest, AuthError> {
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let redirect = redirect(redirect_uri)?;
    let oauth = client(ep, c)?;
    let mut url = oauth
        .authorize_url(CsrfToken::new_random)
        .set_redirect_uri(Cow::Owned(redirect))
        .add_scope(Scope::new(DRIVE_READONLY.into()));
    if edit {
        url = url.add_scope(Scope::new(DRIVE.into()));
    }
    let (url, state) = url
        .set_pkce_challenge(challenge)
        .add_extra_param("access_type", "offline")
        .add_extra_param("prompt", "consent")
        .add_extra_param("include_granted_scopes", "true")
        .url();
    Ok(AuthorizeRequest {
        url: url.into(),
        state: Secret::new(state.into_secret()),
        verifier,
    })
}

pub struct Tokens {
    pub access_token: Secret,
    pub expires_in: u64,
    pub refresh_token: Option<Secret>,
    /// `None` when Google didn't say, which means the scopes asked for
    /// (RFC 6749 section 5.1).
    pub scopes: Option<Vec<String>>,
}

impl Tokens {
    /// Google's consent screen lets people untick Drive. Without it there's
    /// nothing for Gatehouse to do.
    pub fn has_drive_readonly(&self) -> bool {
        self.scopes
            .as_ref()
            .is_none_or(|s| s.iter().any(|s| s == DRIVE_READONLY))
    }

    /// Whether edits were granted. `None` if Google didn't say, in which
    /// case the caller knows what it asked for.
    pub fn has_drive(&self) -> Option<bool> {
        self.scopes.as_ref().map(|s| s.iter().any(|s| s == DRIVE))
    }

    fn from_response(r: impl TokenResponse) -> Self {
        Self {
            access_token: Secret::new(r.access_token().secret().clone()),
            expires_in: r.expires_in().unwrap_or(DEFAULT_EXPIRY).as_secs(),
            refresh_token: r.refresh_token().map(|t| Secret::new(t.secret().clone())),
            scopes: r
                .scopes()
                .map(|s| s.iter().map(|s| s.as_str().to_owned()).collect()),
        }
    }
}

/// Spec 4.1 step 5.
pub async fn exchange_code(
    http: &reqwest::Client,
    ep: &Endpoints,
    c: &OAuthClient,
    code: &Secret,
    verifier: PkceCodeVerifier,
    redirect_uri: &str,
) -> Result<Tokens, AuthError> {
    let redirect = redirect(redirect_uri)?;
    let r = client(ep, c)?
        .exchange_code(AuthorizationCode::new(code.expose().to_owned()))
        .set_pkce_verifier(verifier)
        .set_redirect_uri(Cow::Owned(redirect))
        .request_async(&Http(http))
        .await
        .map_err(token_error)?;
    Ok(Tokens::from_response(r))
}

/// Spec 4.1 step 7. `invalid_grant` becomes [`AuthError::InvalidGrant`].
pub async fn refresh(
    http: &reqwest::Client,
    ep: &Endpoints,
    c: &OAuthClient,
    refresh_token: &Secret,
) -> Result<Tokens, AuthError> {
    let token = RefreshToken::new(refresh_token.expose().to_owned());
    let r = client(ep, c)?
        .exchange_refresh_token(&token)
        .request_async(&Http(http))
        .await
        .map_err(token_error)?;
    Ok(Tokens::from_response(r))
}

/// Which kind of token [`revoke`] is given.
pub enum Revocable<'a> {
    Access(&'a Secret),
    Refresh(&'a Secret),
}

/// Best effort; signing out goes ahead locally whatever happens here.
pub async fn revoke(http: &reqwest::Client, ep: &Endpoints, c: &OAuthClient, token: Revocable<'_>) {
    let token = match token {
        Revocable::Access(t) => {
            StandardRevocableToken::AccessToken(AccessToken::new(t.expose().to_owned()))
        }
        Revocable::Refresh(t) => {
            StandardRevocableToken::RefreshToken(RefreshToken::new(t.expose().to_owned()))
        }
    };
    let Ok(oauth) = client(ep, c) else {
        tracing::info!("token revoke not attempted: bad configuration");
        return;
    };
    let request = match oauth.revoke_token(token) {
        Ok(r) => r,
        Err(_) => {
            tracing::info!("token revoke not attempted: bad configuration");
            return;
        }
    };
    if let Err(e) = request.request_async(&Http(http)).await {
        match e {
            RequestTokenError::ServerResponse(r) => {
                tracing::info!(error = %r.error(), "token revoke not accepted")
            }
            _ => tracing::info!("token revoke request failed"),
        }
    }
}

/// Turns the library's error into ours. The response body in a parse error
/// is dropped unread: on a 200 it would hold tokens.
fn token_error(e: RequestTokenError<reqwest::Error, BasicErrorResponse>) -> AuthError {
    match e {
        RequestTokenError::ServerResponse(r) => match r.error() {
            BasicErrorResponseType::InvalidGrant => AuthError::InvalidGrant,
            other => AuthError::Google(other.to_string()),
        },
        RequestTokenError::Request(e) => AuthError::network(e),
        RequestTokenError::Parse(_, _) => {
            AuthError::Google("unexpected reply from the token endpoint".into())
        }
        RequestTokenError::Other(s) => AuthError::Google(s),
    }
}

/// The `oauth2` crate's HTTP hook, over Gatehouse's `reqwest` client. The
/// crate's own `reqwest` support is for an older `reqwest`.
struct Http<'a>(&'a reqwest::Client);

impl<'c> AsyncHttpClient<'c> for Http<'_> {
    type Error = reqwest::Error;
    type Future = Pin<Box<dyn Future<Output = Result<HttpResponse, reqwest::Error>> + Send + 'c>>;

    fn call(&'c self, request: HttpRequest) -> Self::Future {
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let uri = parts.uri.to_string();
            // The fake Google in tests is plain HTTP, but `oauth2` insists on
            // an https revoke URL, so tests give it one and it's
            // downgraded here. Test builds only, and only for 127.0.0.1.
            #[cfg(test)]
            let uri = match uri.strip_prefix("https://127.0.0.1:") {
                Some(rest) => format!("http://127.0.0.1:{rest}"),
                None => uri,
            };
            let resp = self
                .0
                .request(parts.method, uri)
                .headers(parts.headers)
                .body(body)
                .send()
                .await?;
            let status = resp.status();
            let headers = resp.headers().clone();
            let body = resp.bytes().await?.to_vec();
            let mut out = HttpResponse::new(body);
            *out.status_mut() = status;
            *out.headers_mut() = headers;
            Ok(out)
        })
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
        can_edit: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oauth_client() -> OAuthClient {
        OAuthClient {
            client_id: "id.apps.googleusercontent.com".into(),
            client_secret: Secret::new("shh".into()),
        }
    }

    #[test]
    fn authorize_url_has_every_spec_parameter() {
        let req = authorize(
            &Endpoints::default(),
            &oauth_client(),
            "http://127.0.0.1:5555",
            false,
        )
        .unwrap();
        let parsed = url::Url::parse(&req.url).unwrap();
        assert_eq!(parsed.host_str(), Some("accounts.google.com"));
        let q: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], "id.apps.googleusercontent.com");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5555");
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["scope"], DRIVE_READONLY);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(
            q["code_challenge"],
            PkceCodeChallenge::from_code_verifier_sha256(&req.verifier).as_str()
        );
        assert_eq!(q["state"], req.state.expose());
        assert_eq!(q["access_type"], "offline");
        assert_eq!(q["prompt"], "consent");
        assert_eq!(q["include_granted_scopes"], "true");
        assert!(!q.contains_key("client_secret"));
        // 32 random bytes or more, so long enough for RFC 7636.
        assert!(req.verifier.secret().len() >= 43);
        assert!(req.state.expose().len() >= 22);
    }

    #[test]
    fn asking_for_edits_adds_the_drive_scope() {
        let req = authorize(
            &Endpoints::default(),
            &oauth_client(),
            "http://127.0.0.1:1",
            true,
        )
        .unwrap();
        let q: std::collections::HashMap<_, _> = url::Url::parse(&req.url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        assert_eq!(q["scope"], format!("{DRIVE_READONLY} {DRIVE}"));
    }

    #[test]
    fn each_sign_in_gets_a_fresh_state_and_verifier() {
        let a = authorize(
            &Endpoints::default(),
            &oauth_client(),
            "http://127.0.0.1:1",
            false,
        )
        .unwrap();
        let b = authorize(
            &Endpoints::default(),
            &oauth_client(),
            "http://127.0.0.1:1",
            false,
        )
        .unwrap();
        assert_ne!(a.state, b.state);
        assert_ne!(a.verifier.secret(), b.verifier.secret());
    }

    #[test]
    fn drive_scope_check() {
        let t = |scopes: Option<&[&str]>| Tokens {
            access_token: Secret::new("a".into()),
            expires_in: 1,
            refresh_token: None,
            scopes: scopes.map(|s| s.iter().map(|s| s.to_string()).collect()),
        };
        assert!(t(Some(&["openid", DRIVE_READONLY, "email"])).has_drive_readonly());
        assert!(t(None).has_drive_readonly());
        assert!(!t(Some(&["openid", "email"])).has_drive_readonly());
        assert!(
            !t(Some(&[
                "https://www.googleapis.com/auth/drive.readonly.metadata"
            ]))
            .has_drive_readonly()
        );
        assert_eq!(t(Some(&[DRIVE_READONLY])).has_drive(), Some(false));
        assert_eq!(t(Some(&[DRIVE_READONLY, DRIVE])).has_drive(), Some(true));
        assert_eq!(t(None).has_drive(), None);
    }
}
