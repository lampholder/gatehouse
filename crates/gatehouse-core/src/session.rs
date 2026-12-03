//! Sessions (spec 7.1): at most one profile live, for a limited time.
//!
//! - Launching the app always starts with no session. Nothing is stored.
//! - Expiry is checked on every call ([`Sessions::current`]) and by a timer
//!   that keeps the UI and tray up to date ([`Sessions::run_timer`]).
//! - The unrestricted profile is capped at 60 minutes in total, extensions
//!   included.

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone, Utc};
use serde::Serialize;
use tokio::sync::Notify;

use crate::profiles::{Profile, SessionLength};
use crate::state::Core;

pub const EXTEND_BY: Duration = Duration::minutes(30);
pub const UNRESTRICTED_MAX: Duration = Duration::minutes(60);
/// "Until 18:00" (spec 9.2).
pub const END_OF_DAY: NaiveTime = NaiveTime::from_hms_opt(18, 0, 0).expect("valid time");

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub profile_id: String,
    pub profile_name: String,
    pub unrestricted: bool,
    pub started_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
}

/// How the last session ended, for the message Claude gets afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Expired,
    EndedByUser,
    ProfileDeleted,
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
    pub unrestricted: bool,
    /// Whether "Add 30 min" would do anything.
    pub can_extend: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SessionError {
    #[error(
        "It's already past 18:00, so \"Until 18:00\" would end straight away. Pick a length instead."
    )]
    PastEndOfDay,
    #[error("Sessions for \"Everything I can open\" can be at most an hour.")]
    UnrestrictedTooLong,
    #[error("There's no session to change.")]
    NoSession,
    #[error("This session can't be extended any further.")]
    CantExtend,
}

struct Inner {
    active: Option<Session>,
    ended: Option<Ended>,
}

pub struct Sessions {
    core: Core,
    clock: Clock,
    inner: Mutex<Inner>,
    changed: Notify,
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
            }),
            changed: Notify::new(),
        }
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// Starts `profile`, replacing any session already live.
    pub fn start(&self, profile: &Profile, length: SessionLength) -> Result<Session, SessionError> {
        let now = self.now();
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
        if profile.unrestricted && !length.allowed_unrestricted() {
            return Err(SessionError::UnrestrictedTooLong);
        }
        let session = Session {
            profile_id: profile.id.clone(),
            profile_name: profile.name.clone(),
            unrestricted: profile.unrestricted,
            started_at: now,
            ends_at,
        };
        self.set(|i| {
            i.active = Some(session.clone());
            i.ended = None;
        });
        Ok(session)
    }

    /// Adds 30 minutes. The unrestricted profile stops at an hour in all.
    pub fn extend(&self) -> Result<Session, SessionError> {
        let now = self.now();
        let mut out = Err(SessionError::NoSession);
        self.set(|i| {
            expire(i, now);
            let Some(s) = i.active.as_mut() else { return };
            let mut ends = s.ends_at + EXTEND_BY;
            if s.unrestricted {
                ends = ends.min(s.started_at + UNRESTRICTED_MAX);
            }
            out = if ends > s.ends_at {
                s.ends_at = ends;
                Ok(s.clone())
            } else {
                Err(SessionError::CantExtend)
            };
        });
        out
    }

    pub fn end(&self) {
        self.end_with(EndReason::EndedByUser);
    }

    /// Ends the session if `profile_id` is the live one.
    pub fn profile_deleted(&self, profile_id: &str) {
        let live = self.current().is_some_and(|s| s.profile_id == profile_id);
        if live {
            self.end_with(EndReason::ProfileDeleted);
        }
    }

    /// Keeps the name shown in stamps up to date after a rename.
    pub fn profile_saved(&self, profile: &Profile) {
        self.set(|i| {
            if let Some(s) = i.active.as_mut()
                && s.profile_id == profile.id
            {
                s.profile_name = profile.name.clone();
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
        let (before, after) = {
            let mut i = self.lock();
            let before = i.active.clone();
            f(&mut i);
            (before, i.active.clone())
        };
        if before != after {
            let view = after.map(|s| SessionView {
                can_extend: !s.unrestricted || s.ends_at < s.started_at + UNRESTRICTED_MAX,
                profile_id: s.profile_id,
                started_at_ms: s.started_at.timestamp_millis(),
                ends_at_ms: s.ends_at.timestamp_millis(),
                unrestricted: s.unrestricted,
            });
            self.core.update(|snap| snap.session = view);
            self.changed.notify_one();
        }
    }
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

    fn profile(unrestricted: bool) -> Profile {
        Profile {
            id: "p1".into(),
            name: "Research".into(),
            unrestricted,
            allow_edits: false,
            default_length: SessionLength::Hour,
            rules: Vec::new(),
            created_at: String::new(),
            updated_at: String::new(),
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
    fn starts_with_none_and_expires_on_time() {
        let (core, cw, s) = sessions(local(10, 0));
        assert!(s.current().is_none());
        assert_eq!(core.snapshot().session, None);

        let started = s.start(&profile(false), SessionLength::HalfHour).unwrap();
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
            let x = s.start(&profile(false), len).unwrap();
            assert_eq!((x.ends_at - x.started_at).num_minutes(), mins, "{len:?}");
        }
    }

    #[test]
    fn until_six_is_refused_after_six() {
        let (_, _, s) = sessions(local(18, 0));
        assert_eq!(
            s.start(&profile(false), SessionLength::UntilSix),
            Err(SessionError::PastEndOfDay)
        );
        assert!(s.current().is_none());
    }

    #[test]
    fn extend_adds_thirty_minutes() {
        let (_, _, s) = sessions(local(10, 0));
        assert_eq!(s.extend(), Err(SessionError::NoSession));
        let a = s.start(&profile(false), SessionLength::Hour).unwrap();
        let b = s.extend().unwrap();
        assert_eq!(b.ends_at - a.ends_at, EXTEND_BY);
    }

    #[test]
    fn unrestricted_is_capped_at_an_hour_in_all() {
        let (core, cw, s) = sessions(local(10, 0));
        let u = profile(true);
        assert_eq!(
            s.start(&u, SessionLength::FourHours),
            Err(SessionError::UnrestrictedTooLong)
        );
        assert_eq!(
            s.start(&u, SessionLength::UntilSix),
            Err(SessionError::UnrestrictedTooLong)
        );
        let a = s.start(&u, SessionLength::HalfHour).unwrap();
        assert!(core.snapshot().session.unwrap().can_extend);
        cw.advance(Duration::minutes(10));
        let b = s.extend().unwrap();
        assert_eq!(b.ends_at - a.started_at, UNRESTRICTED_MAX);
        assert!(!core.snapshot().session.unwrap().can_extend);
        assert_eq!(s.extend(), Err(SessionError::CantExtend));

        let a = s.start(&u, SessionLength::Hour).unwrap();
        assert_eq!(s.extend(), Err(SessionError::CantExtend));
        assert_eq!(s.current().unwrap().ends_at, a.ends_at);
    }

    #[test]
    fn ending_and_deleting() {
        let (_, _, s) = sessions(local(10, 0));
        s.start(&profile(false), SessionLength::Hour).unwrap();
        s.profile_deleted("other");
        assert!(s.current().is_some());
        s.profile_deleted("p1");
        assert!(s.current().is_none());
        assert_eq!(s.last_ended().unwrap().reason, EndReason::ProfileDeleted);

        s.start(&profile(false), SessionLength::Hour).unwrap();
        s.end();
        assert_eq!(s.last_ended().unwrap().reason, EndReason::EndedByUser);
        // Starting again clears it.
        s.start(&profile(false), SessionLength::Hour).unwrap();
        assert_eq!(s.last_ended(), None);
    }

    #[test]
    fn renames_reach_the_live_session() {
        let (_, _, s) = sessions(local(10, 0));
        s.start(&profile(false), SessionLength::Hour).unwrap();
        let mut p = profile(false);
        p.name = "Renamed".into();
        s.profile_saved(&p);
        assert_eq!(s.current().unwrap().profile_name, "Renamed");
    }

    #[tokio::test]
    async fn the_timer_ends_sessions_without_a_call() {
        let core = Core::new();
        let s = Arc::new(Sessions::new(core.clone()));
        tokio::spawn(s.clone().run_timer());
        let mut p = profile(false);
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
