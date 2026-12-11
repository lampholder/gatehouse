//! The one-shot OAuth redirect listener (spec 4.1 steps 2 and 4).
//!
//! Binds `127.0.0.1` on a random port, never `0.0.0.0`. (Atlassian needs
//! one fixed callback URL, so its sign-in binds a fixed port on
//! `localhost` instead: `127.0.0.1` and, if it can, `::1`, since a browser
//! may try either.) The first request to the callback path decides the
//! outcome: it must carry the `state` we sent, or sign-in
//! fails. Requests for anything else (a browser asking for `/favicon.ico`)
//! get a 404 and are otherwise ignored, and a connection that never sends a
//! request (a browser preconnect) can't hold up the real one.
//!
//! The listener is dropped as soon as there is an outcome or the time limit
//! passes, so it's the only network listener Gatehouse ever has, and only for
//! the minutes a sign-in takes.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{AuthError, Secret};

/// Spec 4.1 step 4.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long one connection gets to send its request line and headers.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REQUEST_BYTES: usize = 16 * 1024;

pub struct Loopback {
    listener: TcpListener,
    /// `::1` too, for a fixed `localhost` port.
    v6: Option<TcpListener>,
    port: u16,
    /// The callback path: `/` for Google.
    path: &'static str,
    /// The host in the redirect URI.
    host: &'static str,
}

/// What the browser was redirected back with.
enum Callback {
    /// A request for something other than `/`.
    Other,
    /// The redirect itself.
    Redirect(Result<Secret, AuthError>),
}

impl Loopback {
    pub async fn bind() -> std::io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).await?;
        let port = listener.local_addr()?.port();
        Ok(Self {
            listener,
            v6: None,
            port,
            path: "/",
            host: "127.0.0.1",
        })
    }

    /// Listens on `localhost:<port>` for a redirect to `path`. Fails if the
    /// port is taken on `127.0.0.1`.
    pub async fn bind_fixed(port: u16, path: &'static str) -> std::io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await?;
        // Port 0 (tests) means whichever port 127.0.0.1 got.
        let port = listener.local_addr()?.port();
        let v6 = TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port)))
            .await
            .ok();
        Ok(Self {
            listener,
            v6,
            port,
            path,
            host: "localhost",
        })
    }

    /// `http://127.0.0.1:<port>` (Google), or `http://localhost:<port><path>`
    /// for a fixed port: exactly as sent to the provider.
    pub fn redirect_uri(&self) -> String {
        if self.path == "/" {
            format!("http://{}:{}", self.host, self.port)
        } else {
            format!("http://{}:{}{}", self.host, self.port, self.path)
        }
    }

    /// Waits for the redirect and returns the authorisation code.
    pub async fn wait_for_code(
        self,
        expected_state: &str,
        timeout: Duration,
        cancel: CancellationToken,
    ) -> Result<Secret, AuthError> {
        let (tx, mut rx) = mpsc::channel::<Callback>(4);
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        let mut handlers = tokio::task::JoinSet::new();
        let path = self.path;
        loop {
            let v6 = async {
                match &self.v6 {
                    Some(l) => l.accept().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = &mut deadline => return Err(AuthError::TimedOut),
                _ = cancel.cancelled() => return Err(AuthError::Cancelled),
                accepted = self.listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let tx = tx.clone();
                    let state = expected_state.to_owned();
                    handlers.spawn(async move {
                        if let Ok(Ok(cb)) =
                            tokio::time::timeout(REQUEST_TIMEOUT, handle(stream, &state, path)).await
                        {
                            let _ = tx.send(cb).await;
                        }
                    });
                }
                accepted = v6 => {
                    let Ok((stream, _)) = accepted else { continue };
                    let tx = tx.clone();
                    let state = expected_state.to_owned();
                    handlers.spawn(async move {
                        if let Ok(Ok(cb)) =
                            tokio::time::timeout(REQUEST_TIMEOUT, handle(stream, &state, path)).await
                        {
                            let _ = tx.send(cb).await;
                        }
                    });
                }
                Some(cb) = rx.recv() => {
                    if let Callback::Redirect(result) = cb {
                        // Dropping `self` closes the listener; dropping the
                        // JoinSet aborts any other connections still open.
                        return result;
                    }
                }
            }
        }
    }
}

/// Reads one request, answers it and works out what it was.
async fn handle(
    mut stream: TcpStream,
    expected_state: &str,
    path: &str,
) -> std::io::Result<Callback> {
    let head = read_head(&mut stream).await?;
    let target = head
        .lines()
        .next()
        .and_then(|line| {
            let mut parts = line.split(' ');
            match (parts.next(), parts.next()) {
                (Some("GET"), Some(target)) => Some(target.to_owned()),
                _ => None,
            }
        })
        .unwrap_or_default();

    let Some(result) = parse_redirect(&target, expected_state, path) else {
        respond(&mut stream, "404 Not Found", "Not found.").await?;
        return Ok(Callback::Other);
    };
    let page = match &result {
        Ok(_) => "You're signed in. You can close this tab and go back to Gatehouse.",
        Err(AuthError::Denied) => {
            "Sign-in was cancelled. You can close this tab and try again from Gatehouse."
        }
        Err(_) => "Sign-in didn't work. Close this tab and try again from Gatehouse.",
    };
    respond(&mut stream, "200 OK", page).await?;
    Ok(Callback::Redirect(result))
}

/// Reads up to the end of the headers. The body (there shouldn't be one) is
/// ignored.
async fn read_head(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_REQUEST_BYTES {
            return Err(std::io::Error::other("request too large"));
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// `None` if the request isn't for `path`. Otherwise the code, or why there
/// isn't one.
fn parse_redirect(
    target: &str,
    expected_state: &str,
    path: &str,
) -> Option<Result<Secret, AuthError>> {
    let url = url::Url::parse("http://127.0.0.1")
        .ok()?
        .join(target)
        .ok()?;
    if url.path() != path {
        return None;
    }
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for (k, v) in url.query_pairs() {
        match &*k {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            _ => {}
        }
    }
    // Check state before anything else, so a forged request can't even
    // report an error.
    if !state
        .as_deref()
        .is_some_and(|s| constant_time_eq(s.as_bytes(), expected_state.as_bytes()))
    {
        return Some(Err(AuthError::StateMismatch));
    }
    Some(match (code, error.as_deref()) {
        (_, Some("access_denied")) => Err(AuthError::Denied),
        (_, Some(e)) => Err(AuthError::Google(e.to_owned())),
        (Some(code), None) if !code.is_empty() => Ok(Secret::new(code)),
        _ => Err(AuthError::Google("no code in redirect".into())),
    })
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn respond(stream: &mut TcpStream, status: &str, message: &str) -> std::io::Result<()> {
    let body = format!(
        "<!doctype html><html lang=\"en-GB\"><meta charset=\"utf-8\">\
         <title>Gatehouse</title>\
         <body style=\"font-family:-apple-system,system-ui,sans-serif;margin:4rem auto;\
         max-width:32rem;padding:0 1rem;line-height:1.5\">\
         <h1 style=\"font-size:1.25rem\">Gatehouse</h1><p>{message}</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         Referrer-Policy: no-referrer\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn get(port: u16, target: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        out
    }

    async fn run(requests: &[&'static str]) -> (Result<Secret, AuthError>, Vec<String>) {
        let lb = Loopback::bind().await.unwrap();
        let port = lb.port;
        assert!(lb.redirect_uri().starts_with("http://127.0.0.1:"));
        let wait = tokio::spawn(lb.wait_for_code(
            "s3cret-state",
            Duration::from_secs(5),
            CancellationToken::new(),
        ));
        let mut pages = Vec::new();
        for r in requests {
            pages.push(get(port, r).await);
        }
        (wait.await.unwrap(), pages)
    }

    #[tokio::test]
    async fn returns_the_code_when_state_matches() {
        let (result, pages) = run(&["/?state=s3cret-state&code=4%2Fabc&scope=x"]).await;
        assert_eq!(result.unwrap().expose(), "4/abc");
        assert!(pages[0].starts_with("HTTP/1.1 200"));
        assert!(pages[0].contains("You're signed in"));
    }

    #[tokio::test]
    async fn wrong_or_missing_state_fails() {
        let (result, _) = run(&["/?state=other&code=abc"]).await;
        assert!(matches!(result, Err(AuthError::StateMismatch)));
        let (result, _) = run(&["/?code=abc"]).await;
        assert!(matches!(result, Err(AuthError::StateMismatch)));
    }

    #[tokio::test]
    async fn user_cancelling_at_google_is_reported() {
        let (result, pages) = run(&["/?state=s3cret-state&error=access_denied"]).await;
        assert!(matches!(result, Err(AuthError::Denied)));
        assert!(pages[0].contains("cancelled"));
    }

    #[tokio::test]
    async fn other_paths_are_ignored() {
        let (result, pages) = run(&["/favicon.ico", "/?state=s3cret-state&code=xyz"]).await;
        assert!(pages[0].starts_with("HTTP/1.1 404"));
        assert_eq!(result.unwrap().expose(), "xyz");
    }

    #[tokio::test]
    async fn an_idle_connection_does_not_block_the_redirect() {
        let lb = Loopback::bind().await.unwrap();
        let port = lb.port;
        let wait =
            tokio::spawn(lb.wait_for_code("st", Duration::from_secs(5), CancellationToken::new()));
        let _idle = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        get(port, "/?state=st&code=c").await;
        assert_eq!(wait.await.unwrap().unwrap().expose(), "c");
    }

    #[tokio::test]
    async fn listener_closes_after_the_redirect() {
        let lb = Loopback::bind().await.unwrap();
        let port = lb.port;
        let wait =
            tokio::spawn(lb.wait_for_code("st", Duration::from_secs(5), CancellationToken::new()));
        get(port, "/?state=st&code=c").await;
        wait.await.unwrap().unwrap();
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    }

    #[tokio::test]
    async fn a_fixed_port_answers_only_its_path() {
        // Port 0 stands in for Atlassian's fixed port.
        let lb = Loopback::bind_fixed(0, "/callback").await.unwrap();
        let port = lb.port;
        assert_eq!(
            lb.redirect_uri(),
            format!("http://localhost:{port}/callback")
        );
        let wait =
            tokio::spawn(lb.wait_for_code("st", Duration::from_secs(5), CancellationToken::new()));
        assert!(
            get(port, "/?state=st&code=c")
                .await
                .starts_with("HTTP/1.1 404")
        );
        get(port, "/callback?state=st&code=c2").await;
        assert_eq!(wait.await.unwrap().unwrap().expose(), "c2");
    }

    #[tokio::test]
    async fn a_taken_fixed_port_is_an_error() {
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = taken.local_addr().unwrap().port();
        assert!(Loopback::bind_fixed(port, "/callback").await.is_err());
    }

    #[tokio::test]
    async fn times_out_and_cancels() {
        let lb = Loopback::bind().await.unwrap();
        let r = lb
            .wait_for_code("st", Duration::from_millis(50), CancellationToken::new())
            .await;
        assert!(matches!(r, Err(AuthError::TimedOut)));

        let lb = Loopback::bind().await.unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let r = lb.wait_for_code("st", Duration::from_secs(5), cancel).await;
        assert!(matches!(r, Err(AuthError::Cancelled)));
    }
}
