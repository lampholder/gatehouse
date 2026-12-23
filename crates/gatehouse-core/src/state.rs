//! Shared app state, owned by the main process.
//!
//! The UI reads it through [`Core::subscribe`]; it never sees tokens.

use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use serde::Serialize;
use tokio::sync::watch;

/// What the UI and the tray show. Cheap to clone; contains no secrets.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Snapshot {
    /// Number of sidecar connections currently open (normally 0 or 1).
    pub claude_connections: usize,
    /// When Claude last called a tool, in milliseconds since the Unix epoch.
    pub last_call_ms: Option<u64>,
    /// Where the socket is listening, if it is.
    pub socket_path: Option<String>,
    /// Set if the socket server couldn't start.
    pub socket_error: Option<String>,
    /// Google sign-in state.
    pub google: GoogleStatus,
    /// Why the last sign-in attempt failed, in words for the user. Cleared
    /// when a new attempt starts.
    pub google_error: Option<String>,
    /// Google granted edit access (the `drive` scope).
    pub google_can_edit: bool,
    pub jira: JiraStatus,
    pub jira_error: Option<String>,
    /// The live session, if any (spec 7.1).
    pub session: Option<crate::session::SessionView>,
    /// The audit log's chain status (spec 7.2). `None` before it's open.
    pub audit: Option<crate::audit::AuditView>,
    /// Changes waiting for the user's Allow, oldest first (phase 6).
    pub approvals: Vec<crate::approvals::ChangeView>,
    /// A check after Claude wrote to Jira failed: Jira writes are blocked
    /// for the rest of the session, and the menu bar says why.
    pub jira_alert: Option<String>,
}

/// Google sign-in state, as the UI and `gatehouse_status` show it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum GoogleStatus {
    /// This build has no OAuth client compiled in.
    NotConfigured,
    #[default]
    SignedOut,
    /// Waiting for the user to finish in the browser.
    SigningIn,
    SignedIn {
        email: String,
        name: String,
    },
    /// The refresh token was revoked or expired (spec 4.1 step 7). Every
    /// Drive call is refused until the user signs in again.
    NeedsSignIn {
        email: String,
    },
}

/// Handle to the core state. Clone freely.
/// Jira sign-in (Jira handoff 3). The site is the one Gatehouse uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JiraStatus {
    NotConfigured,
    #[default]
    SignedOut,
    SigningIn,
    SignedIn {
        name: String,
        site_url: String,
        site_name: String,
        /// Comments and labels can work: the write scopes were granted.
        can_write: bool,
        /// Comments in service desk projects (internal notes) can work.
        can_note: bool,
    },
    NeedsSignIn {
        name: String,
        site_url: String,
    },
}

#[derive(Clone)]
pub struct Core {
    inner: Arc<Inner>,
}

struct Inner {
    snapshot: Mutex<Snapshot>,
    tx: watch::Sender<Snapshot>,
    traffic: watch::Sender<Traffic>,
}

/// Calls passing through the gate, for the menu bar's traffic animation
/// (`docs/design/traffic/TRAFFIC-ANIMATION-HANDOFF.md`). Kept apart from
/// [`Snapshot`]: it changes on every call and only the icon needs it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Traffic {
    /// Calls a service is working on now.
    pub in_flight: u32,
    /// When a call Gatehouse let through last finished: one that only
    /// fetches, and one that changes something.
    pub last_read: Option<Instant>,
    pub last_write: Option<Instant>,
}

/// A call a service is working on. Dropped without [`InFlight::finish`]
/// (the call was abandoned), it only stops counting.
pub(crate) struct InFlight {
    core: Core,
    done: bool,
}

impl InFlight {
    /// The call ended: `allowed` if Gatehouse let it through, `write` if it
    /// changes something.
    pub(crate) fn finish(mut self, allowed: bool, write: bool) {
        self.done = true;
        let now = Instant::now();
        self.core.inner.traffic.send_modify(|t| {
            t.in_flight = t.in_flight.saturating_sub(1);
            if allowed {
                *if write {
                    &mut t.last_write
                } else {
                    &mut t.last_read
                } = Some(now);
            }
        });
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if !self.done {
            self.core
                .inner
                .traffic
                .send_modify(|t| t.in_flight = t.in_flight.saturating_sub(1));
        }
    }
}

impl Default for Core {
    fn default() -> Self {
        Self::new()
    }
}

impl Core {
    pub fn new() -> Self {
        let (tx, _rx) = watch::channel(Snapshot::default());
        Self {
            inner: Arc::new(Inner {
                snapshot: Mutex::new(Snapshot::default()),
                tx,
                traffic: watch::Sender::new(Traffic::default()),
            }),
        }
    }

    /// Receives every change to [`Traffic`].
    pub fn traffic(&self) -> watch::Receiver<Traffic> {
        self.inner.traffic.subscribe()
    }

    /// A service starts on a call.
    pub(crate) fn call_started(&self) -> InFlight {
        self.inner.traffic.send_modify(|t| t.in_flight += 1);
        InFlight {
            core: self.clone(),
            done: false,
        }
    }

    /// Current state.
    pub fn snapshot(&self) -> Snapshot {
        self.lock().clone()
    }

    /// Receives every change to the snapshot.
    pub fn subscribe(&self) -> watch::Receiver<Snapshot> {
        self.inner.tx.subscribe()
    }

    pub(crate) fn update(&self, f: impl FnOnce(&mut Snapshot)) {
        let snap = {
            let mut guard = self.lock();
            f(&mut guard);
            guard.clone()
        };
        self.inner.tx.send_replace(snap);
    }

    /// Records that the socket server couldn't start, for the UI to show.
    pub fn set_socket_error(&self, error: String) {
        self.update(|s| {
            s.socket_path = None;
            s.socket_error = Some(error);
        });
    }

    pub(crate) fn connection_opened(&self) {
        self.update(|s| s.claude_connections += 1);
    }

    pub(crate) fn connection_closed(&self) {
        self.update(|s| s.claude_connections = s.claude_connections.saturating_sub(1));
    }

    pub(crate) fn record_call(&self) {
        let ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .ok();
        self.update(|s| s.last_call_ms = ms);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Snapshot> {
        // A panic while holding this lock can't leave the snapshot in an
        // unsafe state (it's display data only), so recover from poisoning.
        self.inner
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
}
