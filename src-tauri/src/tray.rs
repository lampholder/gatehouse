//! What the menu bar icon shows (spec 9.5, `docs/design/icon/ICON-HANDOFF.md`).
//!
//! The gatehouse glyph as macOS template images (black on transparent;
//! macOS colours them for light and dark menu bars): the door shut when
//! nothing is live, open while a profile is live, and a dot when Gatehouse
//! needs the user (with the door open or shut as the session is).
//!
//! The door lifts when a session starts and drops when it ends
//! ([`transition`]); anything involving the dot just swaps. While calls
//! pass through an open door, chevrons stream through the doorway
//! ([`next_loop`]). Playback lives in the app shell; this module only
//! decides what to show.

use std::time::{Duration, Instant};

use gatehouse_core::{GoogleStatus, Snapshot, Traffic};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Closed,
    Live,
    /// Needs the user, nothing live: door shut, a dot.
    NeedsYou,
    /// Needs the user while a session is live: door open, a dot.
    NeedsYouLive,
}

impl Shape {
    /// The @2x PNG; Tauri scales it to the menu bar's height.
    pub fn png(self) -> &'static [u8] {
        match self {
            Shape::Closed => include_bytes!("../icons/tray/closed@2x.png"),
            Shape::Live => include_bytes!("../icons/tray/live@2x.png"),
            Shape::NeedsYou => include_bytes!("../icons/tray/needs-you@2x.png"),
            Shape::NeedsYouLive => include_bytes!("../icons/tray/needs-you-live@2x.png"),
        }
    }

    pub const ALL: [Shape; 4] = [
        Shape::Closed,
        Shape::Live,
        Shape::NeedsYou,
        Shape::NeedsYouLive,
    ];
}

/// The icon's shape and its tooltip (which VoiceOver reads), highest
/// priority first: anything that needs the user, then a live session,
/// then nothing. `profile_name` is the live profile's name, if known.
pub fn look(s: &Snapshot, profile_name: Option<&str>, now_ms: i64) -> (Shape, String) {
    let live = s.session.as_ref().filter(|v| v.ends_at_ms > now_ms);
    if let Some(reason) = needs_you(s) {
        let shape = if live.is_some() {
            Shape::NeedsYouLive
        } else {
            Shape::NeedsYou
        };
        return (shape, format!("Gatehouse: {reason}"));
    }
    if let Some(live) = live {
        let mins = (live.ends_at_ms - now_ms) / 60_000;
        let left = if mins < 1 {
            "less than a minute left".to_owned()
        } else {
            format!("{mins} min left")
        };
        let name = profile_name.unwrap_or("a profile is live");
        return (Shape::Live, format!("Gatehouse: {name}, {left}"));
    }
    (Shape::Closed, "Gatehouse: no session".to_owned())
}

// -- The door ---------------------------------------------------------------

/// Time between frames.
pub const FRAME_MS: u64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seq {
    Open,
    Close,
}

/// How far the door is raised in each frame, in grid units (7.25 is fully
/// open). Frame 0 is where it starts; the last frame is never shown, the
/// static icon is, so the animation always ends on exactly that picture.
pub const OPEN: [f32; 7] = [0.0, 0.40, 1.61, 3.63, 5.64, 6.85, 7.25];
pub const CLOSE: [f32; 5] = [7.25, 6.80, 5.44, 3.17, 0.0];

impl Seq {
    pub fn raised(self) -> &'static [f32] {
        match self {
            Seq::Open => &OPEN,
            Seq::Close => &CLOSE,
        }
    }

    /// The in-between frames' PNGs, indexed like [`Seq::raised`].
    pub fn png(self, i: usize) -> Option<&'static [u8]> {
        Some(match (self, i) {
            (Seq::Open, 1) => include_bytes!("../icons/tray/anim/open-1@2x.png"),
            (Seq::Open, 2) => include_bytes!("../icons/tray/anim/open-2@2x.png"),
            (Seq::Open, 3) => include_bytes!("../icons/tray/anim/open-3@2x.png"),
            (Seq::Open, 4) => include_bytes!("../icons/tray/anim/open-4@2x.png"),
            (Seq::Open, 5) => include_bytes!("../icons/tray/anim/open-5@2x.png"),
            (Seq::Close, 1) => include_bytes!("../icons/tray/anim/close-1@2x.png"),
            (Seq::Close, 2) => include_bytes!("../icons/tray/anim/close-2@2x.png"),
            (Seq::Close, 3) => include_bytes!("../icons/tray/anim/close-3@2x.png"),
            _ => return None,
        })
    }
}

/// What's in the menu bar now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shown {
    Shape(Shape),
    /// An in-between frame of a door animation.
    Door(Seq, usize),
    /// A frame of traffic through the open door, with the dot or not.
    Traffic(Way, usize, bool),
}

// -- Traffic (docs/design/traffic/TRAFFIC-ANIMATION-HANDOFF.md) ---------------

/// Time between traffic frames: a loop of 7 every 0.6 s.
pub const TRAFFIC_FRAME_MS: u64 = 86;
pub const TRAFFIC_FRAMES: usize = 7;
/// How long the traffic keeps going after the last call let through.
pub const LINGER: Duration = Duration::from_secs(1);

/// Which way the chevrons run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Right to left: out of the gate, towards Claude.
    Reads,
    /// Left to right: Claude changing something.
    Writes,
}

impl Way {
    /// A frame's @2x PNG; `dot` for the one with the "needs you" dot.
    pub fn png(self, i: usize, dot: bool) -> Option<&'static [u8]> {
        macro_rules! way {
            ($w:literal, $s:literal) => {
                [
                    include_bytes!(concat!("../icons/tray/traffic/", $w, "-0", $s, "@2x.png"))
                        as &[u8],
                    include_bytes!(concat!("../icons/tray/traffic/", $w, "-1", $s, "@2x.png")),
                    include_bytes!(concat!("../icons/tray/traffic/", $w, "-2", $s, "@2x.png")),
                    include_bytes!(concat!("../icons/tray/traffic/", $w, "-3", $s, "@2x.png")),
                    include_bytes!(concat!("../icons/tray/traffic/", $w, "-4", $s, "@2x.png")),
                    include_bytes!(concat!("../icons/tray/traffic/", $w, "-5", $s, "@2x.png")),
                    include_bytes!(concat!("../icons/tray/traffic/", $w, "-6", $s, "@2x.png")),
                ]
            };
        }
        const READS: [&[u8]; TRAFFIC_FRAMES] = way!("reads", "");
        const READS_DOT: [&[u8]; TRAFFIC_FRAMES] = way!("reads", "-dot");
        const WRITES: [&[u8]; TRAFFIC_FRAMES] = way!("writes", "");
        const WRITES_DOT: [&[u8]; TRAFFIC_FRAMES] = way!("writes", "-dot");
        let set = match (self, dot) {
            (Way::Reads, false) => &READS,
            (Way::Reads, true) => &READS_DOT,
            (Way::Writes, false) => &WRITES,
            (Way::Writes, true) => &WRITES_DOT,
        };
        set.get(i).copied()
    }
}

/// Whether the door is open in `shape`, and if so whether the dot shows.
/// Traffic only ever plays through an open door.
pub fn open_door(shape: Shape) -> Option<bool> {
    match shape {
        Shape::Live => Some(false),
        Shape::NeedsYouLive => Some(true),
        Shape::Closed | Shape::NeedsYou => None,
    }
}

/// At a loop boundary, the way the next loop runs, or `None` to stop and
/// show the plain open door. `playing`: a loop just finished.
///
/// A loop starts once Gatehouse has let a call through (a refused one
/// never starts it), and they keep coming while calls are in flight and
/// for [`LINGER`] after the last one let through. A write let through in
/// that time makes the loop run as writes; direction only changes here,
/// between loops, so it can't jitter.
pub fn next_loop(t: &Traffic, playing: bool, now: Instant) -> Option<Way> {
    let recent = |at: Option<Instant>| at.is_some_and(|at| now.duration_since(at) < LINGER);
    if recent(t.last_write) {
        Some(Way::Writes)
    } else if recent(t.last_read) || (playing && t.in_flight > 0) {
        Some(Way::Reads)
    } else {
        None
    }
}

/// The in-between frames to show, [`FRAME_MS`] apart, before the static
/// `to` icon. Only shut to open and open to shut animate. Interrupted
/// mid-way, it carries on from the new sequence's nearest frame in the
/// new direction (never back the way it came), so it reverses smoothly.
pub fn transition(from: Shown, to: Shape) -> Vec<(Seq, usize)> {
    let seq = match to {
        Shape::Live => Seq::Open,
        Shape::Closed => Seq::Close,
        _ => return Vec::new(),
    };
    let frames = seq.raised();
    let start = match from {
        Shown::Shape(Shape::Closed) if seq == Seq::Open => 1,
        Shown::Shape(Shape::Live) | Shown::Traffic(..) if seq == Seq::Close => 1,
        Shown::Door(s, i) => {
            let at = s.raised()[i];
            let ahead = |r: f32| match seq {
                Seq::Open => r >= at,
                Seq::Close => r <= at,
            };
            frames
                .iter()
                .position(|&r| ahead(r))
                .unwrap_or(frames.len())
        }
        _ => return Vec::new(),
    };
    (start..frames.len() - 1).map(|i| (seq, i)).collect()
}

/// Whether the user turned on Reduce Motion; then the icon just swaps.
#[cfg(target_os = "macos")]
pub fn reduce_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(not(target_os = "macos"))]
pub fn reduce_motion() -> bool {
    false
}

fn needs_you(s: &Snapshot) -> Option<&'static str> {
    if s.approvals.iter().any(|a| a.answer.is_none()) {
        return Some("Claude is waiting for you to allow a change");
    }
    if s.jira_alert.is_some() {
        return Some("a check after Claude wrote to Jira failed");
    }
    if matches!(s.google, GoogleStatus::NeedsSignIn { .. }) {
        return Some("sign in to Google again");
    }
    if let Some(audit) = &s.audit {
        if audit.write_error.is_some() {
            return Some("can't write the audit log");
        }
        if !audit.intact {
            return Some("the audit log's hash chain is broken");
        }
    }
    if s.socket_error.is_some() {
        return Some("not listening for Claude");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use gatehouse_core::audit::AuditView;
    use gatehouse_core::session::SessionView;

    const NOW: i64 = 1_800_000_000_000;

    fn live(mins: i64) -> Snapshot {
        Snapshot {
            session: Some(SessionView {
                profile_id: "p1".into(),
                started_at_ms: NOW - 60_000,
                ends_at_ms: NOW + mins * 60_000 + 30_000,
                items_read: 0,
                blocked: 0,
            }),
            ..Snapshot::default()
        }
    }

    #[test]
    fn nothing_live_is_a_shut_door() {
        assert_eq!(
            look(&Snapshot::default(), None, NOW),
            (Shape::Closed, "Gatehouse: no session".into())
        );
        // An expired session the timer hasn't cleared yet counts as none.
        let mut s = live(0);
        s.session.as_mut().unwrap().ends_at_ms = NOW;
        assert_eq!(look(&s, Some("Research"), NOW).0, Shape::Closed);
    }

    #[test]
    fn a_live_profile_opens_the_door() {
        assert_eq!(
            look(&live(47), Some("Product research"), NOW),
            (
                Shape::Live,
                "Gatehouse: Product research, 47 min left".into()
            )
        );
        assert_eq!(
            look(&live(0), Some("Research"), NOW).1,
            "Gatehouse: Research, less than a minute left"
        );
    }

    #[test]
    fn needing_the_user_wins_over_live() {
        let mut s = live(30);
        s.google = GoogleStatus::NeedsSignIn {
            email: "someone@example.com".into(),
        };
        // The dot, with the door still open: the session is still live.
        assert_eq!(
            look(&s, Some("Research"), NOW),
            (
                Shape::NeedsYouLive,
                "Gatehouse: sign in to Google again".into()
            )
        );
        s.session = None;
        assert_eq!(look(&s, None, NOW).0, Shape::NeedsYou);
        let mut s = live(30);
        s.audit = Some(AuditView {
            intact: false,
            ..AuditView::default()
        });
        assert_eq!(look(&s, None, NOW).0, Shape::NeedsYouLive);
        let mut s = Snapshot {
            socket_error: Some("address in use".into()),
            ..Snapshot::default()
        };
        assert_eq!(look(&s, None, NOW).1, "Gatehouse: not listening for Claude");
        s.socket_error = None;
        s.audit = Some(AuditView {
            intact: true,
            ..AuditView::default()
        });
        assert_eq!(look(&s, None, NOW).0, Shape::Closed);
    }

    #[test]
    fn the_door_lifts_and_drops() {
        use Shape::*;
        // Frames 1 to 5 at 50 to 250 ms; the static icon comes at 300.
        let open: Vec<_> = (1..=5).map(|i| (Seq::Open, i)).collect();
        assert_eq!(transition(Shown::Shape(Closed), Live), open);
        let close: Vec<_> = (1..=3).map(|i| (Seq::Close, i)).collect();
        assert_eq!(transition(Shown::Shape(Live), Closed), close);
        // Every frame it can show exists.
        for (seq, i) in open.iter().chain(&close) {
            assert!(seq.png(*i).is_some());
        }
        // Anything with the dot, or no change, just swaps.
        for (from, to) in [
            (Closed, NeedsYou),
            (NeedsYou, Closed),
            (NeedsYou, Live),
            (Live, NeedsYouLive),
            (NeedsYouLive, Live),
            (NeedsYouLive, Closed),
            (Live, Live),
            (Closed, Closed),
        ] {
            assert_eq!(
                transition(Shown::Shape(from), to),
                vec![],
                "{from:?} to {to:?}"
            );
        }
    }

    #[test]
    fn an_interrupted_door_reverses_from_where_it_is() {
        let t = transition;
        // Lifted to 3.63, then the session ends: drop from 3.17.
        assert_eq!(
            t(Shown::Door(Seq::Open, 3), Shape::Closed),
            vec![(Seq::Close, 3)]
        );
        // Lifted to 1.61: the next frame down is shut, never back up to
        // 3.17 first.
        assert_eq!(t(Shown::Door(Seq::Open, 2), Shape::Closed), vec![]);
        // Dropped to 5.44, then live again: lift through 5.64 and 6.85.
        assert_eq!(
            t(Shown::Door(Seq::Close, 2), Shape::Live),
            vec![(Seq::Open, 4), (Seq::Open, 5)]
        );
        // Mid-way, and the dot appears: just swap.
        assert_eq!(t(Shown::Door(Seq::Open, 3), Shape::NeedsYouLive), vec![]);
        // Traffic flowing when the session ends: the door drops at once.
        assert_eq!(
            t(Shown::Traffic(Way::Reads, 4, false), Shape::Closed),
            vec![(Seq::Close, 1), (Seq::Close, 2), (Seq::Close, 3)]
        );
    }

    #[test]
    fn every_traffic_frame_is_there() {
        for way in [Way::Reads, Way::Writes] {
            for dot in [false, true] {
                for i in 0..TRAFFIC_FRAMES {
                    assert!(way.png(i, dot).is_some_and(|p| p.starts_with(b"\x89PNG")));
                }
                assert!(way.png(TRAFFIC_FRAMES, dot).is_none());
            }
        }
        assert_eq!(open_door(Shape::NeedsYouLive), Some(true));
        assert_eq!(open_door(Shape::NeedsYou), None);
    }

    #[test]
    fn traffic_starts_on_calls_let_through_and_writes_win() {
        let now = Instant::now();
        let ago = |ms| Some(now - Duration::from_millis(ms));
        let t = |in_flight, last_read, last_write| Traffic {
            in_flight,
            last_read,
            last_write,
        };
        // Nothing yet, or only calls in flight (they may yet be refused).
        assert_eq!(next_loop(&t(0, None, None), false, now), None);
        assert_eq!(next_loop(&t(2, None, None), false, now), None);
        // A read let through starts it; a write let through runs it the
        // other way, even while reads continue.
        assert_eq!(
            next_loop(&t(0, ago(10), None), false, now),
            Some(Way::Reads)
        );
        assert_eq!(
            next_loop(&t(3, ago(10), ago(400)), true, now),
            Some(Way::Writes)
        );
        // Once going, calls still in flight keep it going.
        assert_eq!(
            next_loop(&t(1, ago(5_000), None), true, now),
            Some(Way::Reads)
        );
        // About a second after the last one, it stops.
        assert_eq!(
            next_loop(&t(0, ago(999), None), true, now),
            Some(Way::Reads)
        );
        assert_eq!(next_loop(&t(0, ago(1_000), ago(1_200)), true, now), None);
        // The write is over but reads go on: back to reads.
        assert_eq!(
            next_loop(&t(1, ago(100), ago(1_500)), true, now),
            Some(Way::Reads)
        );
    }
}
