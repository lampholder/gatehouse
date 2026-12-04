//! Changes waiting for the user's Allow (phase 6).
//!
//! A write in a profile that asks first waits here until the user answers in
//! Gatehouse. Claude Desktop gives up on a tool call after about a minute,
//! so a call waits [`WAIT`] at most; if there's no answer by then, Claude is
//! told to call again with the same arguments, and that call picks up the
//! answer. An approval is tied to the exact call (profile, tool and
//! arguments), so a different change can't ride on it. Unanswered or
//! unused, it's gone after [`KEEP`].

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::state::Core;

/// How long one call waits for an answer.
pub const WAIT: Duration = Duration::from_secs(50);
/// How long a request, or an answer Claude hasn't picked up, is kept.
pub const KEEP: Duration = Duration::from_secs(5 * 60);
/// Previews are cut to this many characters.
const PREVIEW_CHARS: usize = 4000;

/// A waiting change, as the tray and the main window show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangeView {
    pub id: u64,
    pub profile_name: String,
    /// `edit_doc`, `write_sheet`, `replace_text_file` or `create_file`.
    pub tool: String,
    /// "Edit a Doc", in words.
    pub action: String,
    /// The file's name, or for a new file, its name and the folder's.
    pub target: String,
    pub link: Option<String>,
    /// Text the change takes out, if any.
    pub removed: Option<String>,
    /// Text or values the change puts in.
    pub added: Option<String>,
    /// More about where: "Budget!A1:C3 · 9 cells".
    pub detail: Option<String>,
    pub requested_at_ms: u64,
    /// Answered, but Claude hasn't asked again yet: `true` for Allow.
    pub answer: Option<bool>,
}

impl ChangeView {
    pub fn new(profile_name: &str, tool: &str, action: &str, target: &str) -> Self {
        Self {
            id: 0,
            profile_name: profile_name.into(),
            tool: tool.into(),
            action: action.into(),
            target: target.into(),
            link: None,
            removed: None,
            added: None,
            detail: None,
            requested_at_ms: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
            answer: None,
        }
    }
}

/// Cuts a preview to a size the tray can show.
pub fn preview(s: &str) -> String {
    let mut out: String = s.chars().take(PREVIEW_CHARS).collect();
    if s.chars().count() > PREVIEW_CHARS {
        out.push_str("\n…");
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    Denied,
    /// No answer yet; the request stays for [`KEEP`].
    StillWaiting,
}

/// The key a call is known by: what it would do, exactly.
pub fn key(profile_id: &str, tool: &str, args: &serde_json::Value) -> [u8; 32] {
    let canonical = crate::audit::canonical(&serde_json::json!({
        "profile": profile_id,
        "tool": tool,
        "args": args,
    }));
    Sha256::digest(canonical.as_bytes()).into()
}

struct Pending {
    key: [u8; 32],
    view: ChangeView,
    tx: watch::Sender<Option<bool>>,
    at: Instant,
}

pub struct Approvals {
    core: Core,
    pending: Mutex<Vec<Pending>>,
    next_id: AtomicU64,
    wait: Duration,
    keep: Duration,
}

impl Approvals {
    pub fn new(core: Core) -> Self {
        Self::with_times(core, WAIT, KEEP)
    }

    /// Shorter waits, for tests.
    pub fn with_times(core: Core, wait: Duration, keep: Duration) -> Self {
        Self {
            core,
            pending: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            wait,
            keep,
        }
    }

    /// Asks the user about the change `key`, or picks up their answer to an
    /// earlier call that asked the same.
    pub async fn ask(self: &Arc<Self>, key: [u8; 32], view: ChangeView) -> Verdict {
        let mut rx = {
            let mut pending = self.lock();
            self.prune(&mut pending);
            match pending.iter().position(|p| p.key == key) {
                Some(i) => match { *pending[i].tx.borrow() } {
                    Some(allow) => {
                        pending.remove(i);
                        self.publish(&pending);
                        return if allow {
                            Verdict::Allowed
                        } else {
                            Verdict::Denied
                        };
                    }
                    None => pending[i].tx.subscribe(),
                },
                None => {
                    let (tx, rx) = watch::channel(None);
                    let id = self.next_id.fetch_add(1, Ordering::Relaxed);
                    pending.push(Pending {
                        key,
                        view: ChangeView { id, ..view },
                        tx,
                        at: Instant::now(),
                    });
                    self.publish(&pending);
                    // Take it off the list when it's too old, even if
                    // nothing else happens.
                    let me = self.clone();
                    let keep = self.keep;
                    tokio::spawn(async move {
                        tokio::time::sleep(keep + Duration::from_millis(10)).await;
                        let mut pending = me.lock();
                        me.prune(&mut pending);
                    });
                    rx
                }
            }
        };
        let answered = tokio::time::timeout(self.wait, rx.wait_for(Option::is_some)).await;
        let answer = match answered {
            Ok(Ok(a)) => *a,
            // The request was dropped: the session ended or changed.
            Ok(Err(_)) => return Verdict::Denied,
            Err(_) => return Verdict::StillWaiting,
        };
        let mut pending = self.lock();
        pending.retain(|p| p.key != key);
        self.publish(&pending);
        match answer {
            Some(true) => Verdict::Allowed,
            _ => Verdict::Denied,
        }
    }

    /// The user's answer. Kept for the call that picks it up.
    pub fn answer(&self, id: u64, allow: bool) -> Result<(), String> {
        let mut pending = self.lock();
        self.prune(&mut pending);
        let p = pending
            .iter_mut()
            .find(|p| p.view.id == id)
            .ok_or("That change isn't waiting any more.")?;
        if p.tx.borrow().is_some() {
            return Err("That change has already been answered.".into());
        }
        p.view.answer = Some(allow);
        p.tx.send_replace(Some(allow));
        self.publish(&pending);
        Ok(())
    }

    /// Forgets every request, answered or not, and refuses the waiting
    /// ones: the session ended, or the profile changed under it.
    pub fn clear(&self) {
        let mut pending = self.lock();
        for p in pending.iter() {
            if p.tx.borrow().is_none() {
                p.tx.send_replace(Some(false));
            }
        }
        pending.clear();
        self.publish(&pending);
    }

    pub fn waiting(&self) -> Vec<ChangeView> {
        self.lock().iter().map(|p| p.view.clone()).collect()
    }

    fn prune(&self, pending: &mut Vec<Pending>) {
        let before = pending.len();
        pending.retain(|p| p.at.elapsed() < self.keep);
        if pending.len() != before {
            self.publish(pending);
        }
    }

    fn publish(&self, pending: &[Pending]) {
        let views: Vec<ChangeView> = pending.iter().map(|p| p.view.clone()).collect();
        self.core.update(|s| s.approvals = views);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Pending>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn approvals(wait_ms: u64) -> (Core, Arc<Approvals>) {
        let core = Core::new();
        let a = Arc::new(Approvals::with_times(
            core.clone(),
            Duration::from_millis(wait_ms),
            Duration::from_secs(60),
        ));
        (core, a)
    }

    fn view() -> ChangeView {
        ChangeView::new("Research", "edit_doc", "Edit a Doc", "Q1 themes")
    }

    #[tokio::test]
    async fn an_answer_in_time_comes_straight_back() {
        let (core, a) = approvals(5_000);
        let k = key("p1", "edit_doc", &json!({"file_id": "x"}));
        let asking = tokio::spawn({
            let a = a.clone();
            async move { a.ask(k, view()).await }
        });
        // It shows up for the user...
        let id = loop {
            if let Some(v) = core.snapshot().approvals.first() {
                break v.id;
            }
            tokio::task::yield_now().await;
        };
        a.answer(id, true).unwrap();
        assert_eq!(asking.await.unwrap(), Verdict::Allowed);
        // ...and is gone once used.
        assert!(core.snapshot().approvals.is_empty());
        assert!(a.answer(id, true).is_err());
    }

    #[tokio::test]
    async fn a_late_answer_waits_for_the_same_call_again() {
        let (core, a) = approvals(20);
        let args = json!({"file_id": "x", "replace": "new"});
        let k = key("p1", "edit_doc", &args);
        assert_eq!(a.ask(k, view()).await, Verdict::StillWaiting);
        let id = core.snapshot().approvals[0].id;
        a.answer(id, false).unwrap();
        assert_eq!(core.snapshot().approvals[0].answer, Some(false));
        // A different change doesn't get the answer.
        let other = key(
            "p1",
            "edit_doc",
            &json!({"file_id": "x", "replace": "other"}),
        );
        assert_eq!(a.ask(other, view()).await, Verdict::StillWaiting);
        // The same one does, once.
        assert_eq!(a.ask(k, view()).await, Verdict::Denied);
        assert_eq!(core.snapshot().approvals.len(), 1);
        assert_eq!(a.ask(k, view()).await, Verdict::StillWaiting);
    }

    #[tokio::test]
    async fn the_key_ignores_argument_order_but_not_the_profile() {
        let a = key("p1", "t", &json!({"a": 1, "b": 2}));
        assert_eq!(a, key("p1", "t", &json!({"b": 2, "a": 1})));
        assert_ne!(a, key("p2", "t", &json!({"a": 1, "b": 2})));
        assert_ne!(a, key("p1", "u", &json!({"a": 1, "b": 2})));
    }

    #[tokio::test]
    async fn clearing_refuses_what_waits() {
        let (core, a) = approvals(5_000);
        let k = key("p1", "t", &json!({}));
        let asking = tokio::spawn({
            let a = a.clone();
            async move { a.ask(k, view()).await }
        });
        while core.snapshot().approvals.is_empty() {
            tokio::task::yield_now().await;
        }
        a.clear();
        assert_eq!(asking.await.unwrap(), Verdict::Denied);
        assert!(core.snapshot().approvals.is_empty());
    }

    #[tokio::test]
    async fn old_requests_go() {
        let core = Core::new();
        let a = Arc::new(Approvals::with_times(
            core.clone(),
            Duration::from_millis(5),
            Duration::from_millis(30),
        ));
        let k = key("p1", "t", &json!({}));
        assert_eq!(a.ask(k, view()).await, Verdict::StillWaiting);
        assert_eq!(core.snapshot().approvals.len(), 1);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(core.snapshot().approvals.is_empty());
    }

    #[test]
    fn previews_are_cut() {
        assert_eq!(preview("short"), "short");
        let long = "x".repeat(PREVIEW_CHARS + 5);
        assert!(preview(&long).ends_with("\n…"));
    }
}
