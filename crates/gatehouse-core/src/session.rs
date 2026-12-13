//! Sessions (spec 7.1): at most one profile live, for a limited time.
//!
//! - Launching the app always starts with no session. Nothing is stored.
//! - Expiry is checked on every call ([`Sessions::current`]) and by a timer
//!   that keeps the UI and tray up to date ([`Sessions::run_timer`]).

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone, Utc};
use serde::Serialize;
use tokio::sync::Notify;

use crate::audit::{AuditLog, Entry};
use crate::profiles::{Profile, SessionLength};
use crate::state::Core;

pub const EXTEND_BY: Duration = Duration::minutes(30);
/// "Until 18:00" (spec 9.2).
pub const END_OF_DAY: NaiveTime = NaiveTime::from_hms_opt(18, 0, 0).expect("valid time");

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub profile_id: String,
    pub profile_name: String,
    /// The profile's version now: saving the live profile updates it.
    pub profile_version: u32,
    pub length: SessionLength,
    pub started_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
}

/// How the last session ended, for the message Claude gets afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Expired,
    EndedByUser,
    /// Its profile was archived (or, before archiving, deleted).
    ProfileArchived,
    /// Its profile's risk rating turned red (a Jira project's outsider
    /// flag changed, say).
    RatedRed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub at: DateTime<Utc>,
    pub reason: EndReason,
}

/// What the UI and tray show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionView {
    pub profile_id: String,
    pub started_at_ms: i64,
    pub ends_at_ms: i64,
    /// Distinct files and issues Claude has read this session (rework
    /// handoff 2.1.1): a file read five times counts once.
    pub items_read: u32,
    /// Calls Gatehouse refused this session.
    pub blocked: u32,
}

/// What Claude has done in one session, for the live card.
#[derive(Default)]
struct Tally {
    /// `<profile id>@<start ms>`, as the gate names a session.
    session: String,
    read: std::collections::HashSet<String>,
    blocked: u32,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SessionError {
    #[error(
        "It's already past 18:00, so \"Until 18:00\" would end straight away. Pick a length instead."
    )]
    PastEndOfDay,
    #[error("There's no session to change.")]
    NoSession,
    /// Rework handoff: no switching. End the live session first.
    #[error("Another profile is live. End its session first.")]
    AnotherLive,
}

struct Inner {
    active: Option<Session>,
    ended: Option<Ended>,
    tally: Tally,
}

pub struct Sessions {
    core: Core,
    clock: Clock,
    inner: Mutex<Inner>,
    changed: Notify,
    audit: Option<Arc<AuditLog>>,
}

impl Sessions {
    pub fn new(core: Core) -> Self {
        Self::with_clock(core, Arc::new(Utc::now))
    }

    pub fn with_clock(core: Core, clock: Clock) -> Self {
        Self {
            core,
            clock,
            inner: Mutex::new(Inner {
                active: None,
                ended: None,
                tally: Tally::default(),
            }),
            changed: Notify::new(),
            audit: None,
        }
    }

    /// Logs every start, extension and end (spec 7.2).
    pub fn with_audit(mut self, audit: Arc<AuditLog>) -> Self {
        self.audit = Some(audit);
        self
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// Starts `profile`, replacing any session already live.
    pub fn start(&self, profile: &Profile, length: SessionLength) -> Result<Session, SessionError> {
        let now = self.now();
        if self.current().is_some() {
            return Err(SessionError::AnotherLive);
        }
        let ends_at = match length {
            SessionLength::HalfHour => now + Duration::minutes(30),
            SessionLength::Hour => now + Duration::hours(1),
            SessionLength::FourHours => now + Duration::hours(4),
            SessionLength::UntilSix => {
                let six = end_of_day(now);
                if six <= now {
                    return Err(SessionError::PastEndOfDay);
                }
                six
            }
        };
        let session = Session {
            profile_id: profile.id.clone(),
            profile_name: profile.name.clone(),
            profile_version: profile.version,
            length,
            started_at: now,
            ends_at,
        };
        self.set(|i| {
            i.active = Some(session.clone());
            i.ended = None;
            // A new session counts from nothing, even one of the same
            // profile started in the same millisecond as the last.
            i.tally = Tally::default();
        });
        Ok(session)
    }

    /// Adds 30 minutes.
    pub fn extend(&self) -> Result<Session, SessionError> {
        let now = self.now();
        let mut out = Err(SessionError::NoSession);
        self.set(|i| {
            expire(i, now);
            let Some(s) = i.active.as_mut() else { return };
            s.ends_at += EXTEND_BY;
            out = Ok(s.clone());
        });
        out
    }

    pub fn end(&self) {
        self.end_with(EndReason::EndedByUser);
    }

    /// Ends the session if `profile_id` is the live one.
    pub fn profile_archived(&self, profile_id: &str) {
        let live = self.current().is_some_and(|s| s.profile_id == profile_id);
        if live {
            self.end_with(EndReason::ProfileArchived);
        }
    }

    /// Ends the session if `profile_id` is the live one: it's rated red now.
    pub fn profile_rated_red(&self, profile_id: &str) {
        let live = self.current().is_some_and(|s| s.profile_id == profile_id);
        if live {
            self.end_with(EndReason::RatedRed);
        }
    }

    /// Keeps the name shown in stamps up to date after a rename.
    pub fn profile_saved(&self, profile: &Profile) {
        self.set(|i| {
            if let Some(s) = i.active.as_mut()
                && s.profile_id == profile.id
            {
                s.profile_name = profile.name.clone();
                s.profile_version = profile.version;
            }
        });
    }

    fn end_with(&self, reason: EndReason) {
        let now = self.now();
        self.set(|i| {
            if i.active.take().is_some() {
                i.ended = Some(Ended { at: now, reason });
            }
        });
    }

    /// The live session, or `None` (after expiring it if its time is up).
    pub fn current(&self) -> Option<Session> {
        let now = self.now();
        let mut out = None;
        self.set(|i| {
            expire(i, now);
            out = i.active.clone();
        });
        out
    }

    /// How the last session ended, if one did since the app started.
    pub fn last_ended(&self) -> Option<Ended> {
        self.current();
        self.lock().ended.clone()
    }

    /// Ends sessions on time even when Claude isn't calling, so the UI and
    /// tray change when they should. Runs until the app quits.
    pub async fn run_timer(self: Arc<Self>) {
        loop {
            let wait = self
                .current()
                .map(|s| (s.ends_at - self.now()).to_std().unwrap_or_default());
            match wait {
                Some(d) => {
                    tokio::select! {
                        _ = tokio::time::sleep(d) => {}
                        _ = self.changed.notified() => {}
                    }
                }
                None => self.changed.notified().await,
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Changes the state, then updates the snapshot if the view changed.
    fn set(&self, f: impl FnOnce(&mut Inner)) {
        let (before, after, ended, counts) = {
            let mut i = self.lock();
            let before = i.active.clone();
            f(&mut i);
            let counts = i.active.as_ref().map_or((0, 0), |s| i.tally.counts(s));
            (before, i.active.clone(), i.ended.clone(), counts)
        };
        if before != after {
            self.log_change(before.as_ref(), after.as_ref(), ended.as_ref());
            let view = after.map(|s| SessionView {
                profile_id: s.profile_id,
                started_at_ms: s.started_at.timestamp_millis(),
                ends_at_ms: s.ends_at.timestamp_millis(),
                items_read: counts.0,
                blocked: counts.1,
            });
            self.core.update(|snap| snap.session = view);
            self.changed.notify_one();
        }
    }
}

impl Tally {
    /// (items read, blocked) for `s`: nothing yet if the tally is for
    /// another session.
    fn counts(&self, s: &Session) -> (u32, u32) {
        if self.session == key(s) {
            (self.read.len() as u32, self.blocked)
        } else {
            (0, 0)
        }
    }
}

/// How the gate names a session: `<profile id>@<start ms>`. Saving the live
/// profile keeps its start, so the tally carries on.
fn key(s: &Session) -> String {
    format!("{}@{}", s.profile_id, s.started_at.timestamp_millis())
}

impl Sessions {
    /// Counts a call for the live card: the items it read, and whether it
    /// was refused. Ignored unless `session` is the live one.
    pub fn note_call(&self, session: &str, read: &[String], blocked: bool) {
        let counts = {
            let mut i = self.lock();
            let Some(s) = i.active.as_ref() else { return };
            if key(s) != session {
                return;
            }
            if i.tally.session != session {
                i.tally = Tally {
                    session: session.to_owned(),
                    ..Tally::default()
                };
            }
            let before = (i.tally.read.len(), i.tally.blocked);
            i.tally.read.extend(read.iter().cloned());
            if blocked {
                i.tally.blocked += 1;
            }
            if before == (i.tally.read.len(), i.tally.blocked) {
                return;
            }
            (i.tally.read.len() as u32, i.tally.blocked)
        };
        self.core.update(|snap| {
            if let Some(v) = snap.session.as_mut() {
                v.items_read = counts.0;
                v.blocked = counts.1;
            }
        });
    }

    fn log_change(&self, before: Option<&Session>, after: Option<&Session>, ended: Option<&Ended>) {
        let Some(audit) = &self.audit else { return };
        let entry = |event: &str, s: &Session| {
            Entry::event(event)
                .profile(&s.profile_id, &s.profile_name)
                .version(s.profile_version)
        };
        let same =
            |a: &Session, b: &Session| a.profile_id == b.profile_id && a.started_at == b.started_at;
        match (before, after) {
            (Some(a), Some(b)) if same(a, b) => {
                // A rename isn't a session event; a new version is: the old
                // one stops and the new one starts (rework handoff 5.2).
                if a.profile_version != b.profile_version {
                    audit.note(entry("session_end", a).detail("edited"));
                    audit.note(entry("session_start", b).detail("edited"));
                } else if a.ends_at != b.ends_at {
                    audit.note(entry("session_extended", b).detail(EXTEND_CODE));
                }
            }
            (Some(a), Some(b)) => {
                audit.note(entry("session_end", a).detail("switched"));
                audit.note(entry("session_start", b).detail(length_code(b.length)));
            }
            (None, Some(b)) => {
                audit.note(entry("session_start", b).detail(length_code(b.length)));
            }
            (Some(a), None) => {
                let e = match ended.map(|e| e.reason) {
                    Some(EndReason::Expired) => entry("session_expired", a),
                    Some(EndReason::ProfileArchived) => {
                        entry("session_end", a).detail("profile_archived")
                    }
                    Some(EndReason::RatedRed) => entry("session_end", a).detail("rated_red"),
                    _ => entry("session_end", a).detail("ended_by_user"),
                };
                audit.note(e);
            }
            (None, None) => {}
        }
    }
}

const EXTEND_CODE: &str = "+30m";

/// As `profiles.json` writes it: `30m`, `1h`, `4h` or `until_18`.
fn length_code(l: SessionLength) -> String {
    serde_json::to_value(l)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn expire(i: &mut Inner, now: DateTime<Utc>) {
    if let Some(s) = &i.active
        && s.ends_at <= now
    {
        i.ended = Some(Ended {
            at: s.ends_at,
            reason: EndReason::Expired,
        });
        i.active = None;
    }
}

/// 18:00 local time on `now`'s local day.
fn end_of_day(now: DateTime<Utc>) -> DateTime<Utc> {
    let local = now.with_timezone(&Local).date_naive().and_time(END_OF_DAY);
    Local
        .from_local_datetime(&local)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
        // 18:00 doesn't exist today (a DST jump): treat it as passed.
        .unwrap_or(now)
}

/// `HH:MM` in local time, for stamps and messages.
pub fn local_hhmm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Clockwork(Arc<Mutex<DateTime<Utc>>>);

    impl Clockwork {
        fn at(t: DateTime<Utc>) -> (Self, Clock) {
            let cell = Arc::new(Mutex::new(t));
            let c = cell.clone();
            (Self(cell), Arc::new(move || *c.lock().unwrap()))
        }
        fn advance(&self, d: Duration) {
            *self.0.lock().unwrap() += d;
        }
    }

    fn profile() -> Profile {
        Profile {
            id: "p1".into(),
            version: 1,
            name: "Research".into(),
            default_length: SessionLength::Hour,
            services: Default::default(),
            created_at: String::new(),
            updated_at: String::new(),
            archived: false,
        }
    }

    /// Today at `h:m` local time, as UTC.
    fn local(h: u32, m: u32) -> DateTime<Utc> {
        let d = Local::now().date_naive().and_hms_opt(h, m, 0).unwrap();
        Local
            .from_local_datetime(&d)
            .earliest()
            .unwrap()
            .with_timezone(&Utc)
    }

    fn sessions(t: DateTime<Utc>) -> (Core, Clockwork, Sessions) {
        let core = Core::new();
        let (cw, clock) = Clockwork::at(t);
        (core.clone(), cw, Sessions::with_clock(core, clock))
    }

    #[test]
    fn every_change_is_audited() {
        let core = Core::new();
        let (cw, clock) = Clockwork::at(local(10, 0));
        let audit = Arc::new(crate::audit::AuditLog::in_memory(
            core.clone(),
            clock.clone(),
        ));
        let s = Sessions::with_clock(core, clock).with_audit(audit.clone());
        let mut a = profile();
        s.start(&a, SessionLength::Hour).unwrap();
        s.extend().unwrap();
        a.name = "Renamed".into();
        s.profile_saved(&a);
        // A new version while live: the old one stops, the new one starts,
        // and the end time stays.
        let ends = s.current().unwrap().ends_at;
        a.version += 1;
        s.profile_saved(&a);
        assert_eq!(s.current().unwrap().ends_at, ends);
        let b = Profile {
            id: "p2".into(),
            name: "Other".into(),
            ..profile()
        };
        // No switching.
        assert_eq!(
            s.start(&b, SessionLength::HalfHour),
            Err(SessionError::AnotherLive)
        );
        s.end();
        s.start(&b, SessionLength::HalfHour).unwrap();
        s.end();
        s.start(&a, SessionLength::UntilSix).unwrap();
        s.profile_archived("p1");
        s.start(&b, SessionLength::HalfHour).unwrap();
        cw.advance(Duration::minutes(31));
        s.current();

        let got: Vec<(String, String, Option<String>)> = audit
            .recent()
            .into_iter()
            .rev()
            .map(|x| {
                (
                    x.entry.event,
                    x.entry.profile_name.unwrap_or_default(),
                    x.entry.detail,
                )
            })
            .collect();
        let want = [
            ("session_start", "Research", Some("1h")),
            ("session_extended", "Research", Some("+30m")),
            ("session_end", "Renamed", Some("edited")),
            ("session_start", "Renamed", Some("edited")),
            ("session_end", "Renamed", Some("ended_by_user")),
            ("session_start", "Other", Some("30m")),
            ("session_end", "Other", Some("ended_by_user")),
            ("session_start", "Renamed", Some("until_18")),
            ("session_end", "Renamed", Some("profile_archived")),
            ("session_start", "Other", Some("30m")),
            ("session_expired", "Other", None),
        ];
        let want: Vec<_> = want
            .iter()
            .map(|(e, n, d)| (e.to_string(), n.to_string(), d.map(str::to_owned)))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn starts_with_none_and_expires_on_time() {
        let (core, cw, s) = sessions(local(10, 0));
        assert!(s.current().is_none());
        assert_eq!(core.snapshot().session, None);

        let started = s.start(&profile(), SessionLength::HalfHour).unwrap();
        assert_eq!(started.ends_at - started.started_at, Duration::minutes(30));
        assert_eq!(core.snapshot().session.unwrap().profile_id, "p1");

        cw.advance(Duration::minutes(29));
        assert!(s.current().is_some());
        cw.advance(Duration::minutes(1));
        assert!(s.current().is_none());
        assert_eq!(core.snapshot().session, None);
        assert_eq!(s.last_ended().unwrap().reason, EndReason::Expired);
    }

    #[test]
    fn lengths() {
        let (_, _, s) = sessions(local(10, 0));
        for (len, mins) in [
            (SessionLength::HalfHour, 30),
            (SessionLength::Hour, 60),
            (SessionLength::FourHours, 240),
            (SessionLength::UntilSix, 8 * 60),
        ] {
            s.end();
            let x = s.start(&profile(), len).unwrap();
            assert_eq!((x.ends_at - x.started_at).num_minutes(), mins, "{len:?}");
        }
    }

    #[test]
    fn until_six_is_refused_after_six() {
        let (_, _, s) = sessions(local(18, 0));
        assert_eq!(
            s.start(&profile(), SessionLength::UntilSix),
            Err(SessionError::PastEndOfDay)
        );
        assert!(s.current().is_none());
    }

    #[test]
    fn extend_adds_thirty_minutes() {
        let (_, _, s) = sessions(local(10, 0));
        assert_eq!(s.extend(), Err(SessionError::NoSession));
        let a = s.start(&profile(), SessionLength::Hour).unwrap();
        let b = s.extend().unwrap();
        assert_eq!(b.ends_at - a.ends_at, EXTEND_BY);
    }

    #[test]
    fn ending_and_archiving() {
        let (_, _, s) = sessions(local(10, 0));
        s.start(&profile(), SessionLength::Hour).unwrap();
        s.profile_archived("other");
        assert!(s.current().is_some());
        s.profile_archived("p1");
        assert!(s.current().is_none());
        assert_eq!(s.last_ended().unwrap().reason, EndReason::ProfileArchived);

        s.start(&profile(), SessionLength::Hour).unwrap();
        s.end();
        assert_eq!(s.last_ended().unwrap().reason, EndReason::EndedByUser);
        // Starting again clears it.
        s.start(&profile(), SessionLength::Hour).unwrap();
        assert_eq!(s.last_ended(), None);
    }

    #[test]
    fn renames_reach_the_live_session() {
        let (_, _, s) = sessions(local(10, 0));
        s.start(&profile(), SessionLength::Hour).unwrap();
        let mut p = profile();
        p.name = "Renamed".into();
        s.profile_saved(&p);
        assert_eq!(s.current().unwrap().profile_name, "Renamed");
    }

    #[tokio::test]
    async fn the_timer_ends_sessions_without_a_call() {
        let core = Core::new();
        let s = Arc::new(Sessions::new(core.clone()));
        tokio::spawn(s.clone().run_timer());
        let mut p = profile();
        p.id = "p2".into();
        s.start(&p, SessionLength::HalfHour).unwrap();
        // Shorten it by hand: the timer must notice the change.
        s.set(|i| {
            if let Some(a) = i.active.as_mut() {
                a.ends_at = Utc::now() + Duration::milliseconds(50);
            }
        });
        let mut rx = core.subscribe();
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while rx.borrow_and_update().session.is_some() {
                rx.changed().await.unwrap();
            }
        })
        .await
        .expect("the timer ended the session");
    }
}
