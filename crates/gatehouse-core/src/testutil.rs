//! A fake Google for tests: token, revoke and a few Drive endpoints, served
//! over plain HTTP on 127.0.0.1. Records every request so tests can check
//! what was sent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::auth::google::Endpoints;

#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub form: HashMap<String, String>,
    pub authorization: Option<String>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// What the fake answers. Tests change it between calls.
pub struct Behaviour {
    /// The PKCE challenge from the authorize URL; the token endpoint checks
    /// the verifier against it.
    pub expected_challenge: Option<String>,
    pub granted_scope: String,
    pub refresh_fails_with: Option<&'static str>,
    pub access_ttl: u64,
    /// Status and body for Drive paths (`/drive/...`), by path. Each call
    /// takes the next entry; the last one repeats.
    pub drive: HashMap<String, Vec<(u16, String)>>,
    issued: u64,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            expected_challenge: None,
            granted_scope: crate::auth::google::DRIVE_READONLY.into(),
            refresh_fails_with: None,
            access_ttl: 3600,
            drive: HashMap::new(),
            issued: 0,
        }
    }
}

#[derive(Clone)]
pub struct FakeGoogle {
    pub endpoints: Endpoints,
    pub behaviour: Arc<Mutex<Behaviour>>,
    pub requests: Arc<Mutex<Vec<Request>>>,
}

impl FakeGoogle {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fake = Self {
            endpoints: Endpoints {
                authorize: format!("{base}/authorize"),
                token: format!("{base}/token"),
                // `oauth2` only revokes over https; see `google::Http`.
                revoke: format!("{base}/revoke").replace("http://", "https://"),
                drive: format!("{base}/drive"),
                sheets: format!("{base}/sheets"),
                docs: format!("{base}/docs"),
                upload: format!("{base}/upload"),
            },
            behaviour: Default::default(),
            requests: Default::default(),
        };
        let f = fake.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let f = f.clone();
                tokio::spawn(async move {
                    let Some(req) = read_request(&mut stream).await else {
                        return;
                    };
                    f.requests.lock().unwrap().push(req.clone());
                    let (status, body) = f.answer(&req);
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        fake
    }

    pub fn behave(&self, f: impl FnOnce(&mut Behaviour)) {
        f(&mut self.behaviour.lock().unwrap());
    }

    pub fn requests_to(&self, path: &str) -> Vec<Request> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.path == path)
            .cloned()
            .collect()
    }

    fn answer(&self, req: &Request) -> (u16, String) {
        let mut b = self.behaviour.lock().unwrap();
        match req.path.as_str() {
            "/token" => match req.form.get("grant_type").map(String::as_str) {
                Some("authorization_code") => {
                    if let Some(ch) = &b.expected_challenge {
                        let verifier = req.form.get("code_verifier").cloned().unwrap_or_default();
                        let verifier = oauth2::PkceCodeVerifier::new(verifier);
                        if oauth2::PkceCodeChallenge::from_code_verifier_sha256(&verifier).as_str()
                            != ch
                        {
                            return (400, r#"{"error":"invalid_grant"}"#.into());
                        }
                    }
                    if req.form.get("code").map(String::as_str) != Some("good-code") {
                        return (400, r#"{"error":"invalid_grant"}"#.into());
                    }
                    b.issued += 1;
                    let body = serde_json::json!({
                        "access_token": format!("access-{}", b.issued),
                        "expires_in": b.access_ttl,
                        "refresh_token": "refresh-1",
                        "scope": b.granted_scope,
                        "token_type": "Bearer",
                    });
                    (200, body.to_string())
                }
                Some("refresh_token") => {
                    if let Some(e) = b.refresh_fails_with {
                        return (400, format!(r#"{{"error":"{e}"}}"#));
                    }
                    b.issued += 1;
                    let body = serde_json::json!({
                        "access_token": format!("access-{}", b.issued),
                        "expires_in": b.access_ttl,
                        "scope": b.granted_scope,
                        "token_type": "Bearer",
                    });
                    (200, body.to_string())
                }
                _ => (400, r#"{"error":"unsupported_grant_type"}"#.into()),
            },
            "/revoke" => (200, "{}".into()),
            "/drive/about" => (
                200,
                r#"{"user":{"displayName":"Ada Lovelace","emailAddress":"ada@example.com"}}"#
                    .into(),
            ),
            path => match b.drive.get_mut(path) {
                Some(list) if list.len() > 1 => list.remove(0),
                Some(list) if list.len() == 1 => list[0].clone(),
                _ => (404, r#"{"error":{"code":404}}"#.into()),
            },
        }
    }
}

pub(crate) async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let target = first.next()?.to_owned();
    let mut content_length = 0;
    let mut authorization = None;
    let mut content_type = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => content_length = v.trim().parse().unwrap_or(0),
                "authorization" => authorization = Some(v.trim().to_owned()),
                "content-type" => content_type = Some(v.trim().to_owned()),
                _ => {}
            }
        }
    }
    while buf.len() < head_end + content_length {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let url = url::Url::parse(&format!("http://x{target}")).ok()?;
    let body = buf[head_end..].to_vec();
    let form = url::form_urlencoded::parse(&body).into_owned().collect();
    Some(Request {
        method,
        path: url.path().to_owned(),
        query: url.query_pairs().into_owned().collect(),
        form,
        authorization,
        content_type,
        body,
    })
}

/// What the fake Atlassian answers.
pub struct AtlassianBehaviour {
    /// `scope` in token responses.
    pub scope: String,
    /// The accessible-resources list.
    pub sites: serde_json::Value,
    pub refresh_fails_with: Option<&'static str>,
    pub access_ttl: u64,
    /// The one refresh token that works now; each refresh replaces it.
    pub live_refresh: Option<String>,
    /// Jira API answers by path, as for Drive.
    pub api: HashMap<String, Vec<(u16, String)>>,
    issued: u64,
}

impl Default for AtlassianBehaviour {
    fn default() -> Self {
        Self {
            scope: crate::jira::auth::SCOPES.into(),
            sites: serde_json::json!([{
                "id": "cloud-1",
                "url": "https://example.atlassian.net",
                "name": "example",
                "scopes": ["read:jira-work", "read:jira-user"]
            }]),
            refresh_fails_with: None,
            access_ttl: 3600,
            live_refresh: None,
            api: HashMap::new(),
            issued: 0,
        }
    }
}

/// A fake Atlassian: the token endpoint (JSON bodies, rotating refresh
/// tokens), accessible-resources, `myself`, and canned Jira answers.
#[derive(Clone)]
pub struct FakeAtlassian {
    pub endpoints: crate::jira::Endpoints,
    pub behaviour: Arc<Mutex<AtlassianBehaviour>>,
    pub requests: Arc<Mutex<Vec<Request>>>,
}

impl FakeAtlassian {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fake = Self {
            endpoints: crate::jira::Endpoints {
                authorize: format!("{base}/authorize"),
                token: format!("{base}/oauth/token"),
                api: base,
            },
            behaviour: Default::default(),
            requests: Default::default(),
        };
        let f = fake.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let f = f.clone();
                tokio::spawn(async move {
                    let Some(req) = read_request(&mut stream).await else {
                        return;
                    };
                    f.requests.lock().unwrap().push(req.clone());
                    let (status, body) = f.answer(&req);
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        fake
    }

    pub fn behave(&self, f: impl FnOnce(&mut AtlassianBehaviour)) {
        f(&mut self.behaviour.lock().unwrap());
    }

    pub fn requests_to(&self, path: &str) -> Vec<Request> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.path == path)
            .cloned()
            .collect()
    }

    fn answer(&self, req: &Request) -> (u16, String) {
        let mut b = self.behaviour.lock().unwrap();
        let json: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        match req.path.as_str() {
            "/oauth/token" => {
                if json["client_secret"] != "client-secret" {
                    return (401, r#"{"error":"access_denied"}"#.into());
                }
                match json["grant_type"].as_str() {
                    Some("authorization_code") => {
                        if json["code"] != "good-code" {
                            return (403, r#"{"error":"invalid_grant"}"#.into());
                        }
                    }
                    Some("refresh_token") => {
                        if let Some(e) = b.refresh_fails_with {
                            return (403, format!(r#"{{"error":"{e}"}}"#));
                        }
                        if json["refresh_token"].as_str() != b.live_refresh.as_deref() {
                            return (403, r#"{"error":"invalid_grant"}"#.into());
                        }
                    }
                    _ => return (400, r#"{"error":"unsupported_grant_type"}"#.into()),
                }
                b.issued += 1;
                let refresh = format!("refresh-{}", b.issued);
                b.live_refresh = Some(refresh.clone());
                let body = serde_json::json!({
                    "access_token": format!("access-{}", b.issued),
                    "expires_in": b.access_ttl,
                    "refresh_token": refresh,
                    "scope": b.scope,
                    "token_type": "Bearer",
                });
                (200, body.to_string())
            }
            "/oauth/token/accessible-resources" => (200, b.sites.to_string()),
            path if path.ends_with("/rest/api/3/myself") => (
                200,
                r#"{"accountId":"acc-1","displayName":"Ada Lovelace","accountType":"atlassian"}"#
                    .into(),
            ),
            path => match b.api.get_mut(path) {
                Some(list) if list.len() > 1 => list.remove(0),
                Some(list) if list.len() == 1 => list[0].clone(),
                _ => (404, r#"{"errorMessages":["not found"]}"#.into()),
            },
        }
    }
}
