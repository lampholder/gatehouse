//! What the menu bar icon shows (spec 9.5, `docs/design/icon/ICON-HANDOFF.md`).
//!
//! Three shapes of the gatehouse glyph, as macOS template images (black on
//! transparent; macOS colours them for light and dark menu bars):
//! the door shut when nothing is live, open while a profile is live, and
//! shut with a dot when Gatehouse needs the user.

use gatehouse_core::{GoogleStatus, Snapshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Closed,
    Live,
    NeedsYou,
}

impl Shape {
    /// The @2x PNG; Tauri scales it to the menu bar's height.
    pub fn png(self) -> &'static [u8] {
        match self {
            Shape::Closed => include_bytes!("../icons/tray/closed@2x.png"),
            Shape::Live => include_bytes!("../icons/tray/live@2x.png"),
            Shape::NeedsYou => include_bytes!("../icons/tray/needs-you@2x.png"),
        }
    }
}

/// The icon's shape and its tooltip (which VoiceOver reads), highest
/// priority first: anything that needs the user, then a live session,
/// then nothing. `profile_name` is the live profile's name, if known.
pub fn look(s: &Snapshot, profile_name: Option<&str>, now_ms: i64) -> (Shape, String) {
    if let Some(reason) = needs_you(s) {
        return (Shape::NeedsYou, format!("Gatehouse: {reason}"));
    }
    if let Some(live) = s.session.as_ref().filter(|v| v.ends_at_ms > now_ms) {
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

fn needs_you(s: &Snapshot) -> Option<&'static str> {
    if s.approvals.iter().any(|a| a.answer.is_none()) {
        return Some("Claude is waiting for you to allow a change");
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
        assert_eq!(
            look(&s, Some("Research"), NOW),
            (Shape::NeedsYou, "Gatehouse: sign in to Google again".into())
        );
        let mut s = live(30);
        s.audit = Some(AuditView {
            intact: false,
            ..AuditView::default()
        });
        assert_eq!(look(&s, None, NOW).0, Shape::NeedsYou);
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
}
