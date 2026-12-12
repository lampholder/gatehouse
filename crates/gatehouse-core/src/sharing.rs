//! Who else can see an item, for the check before every write (phase 6).
//!
//! Writing into a file that people outside the user's organisation can
//! read is a way for data to leave, for example after a prompt injection
//! in something Claude read. So a write goes ahead only if everyone who can
//! see the item is inside the organisation: the user's email domain. A
//! personal Google account has no organisation, so there it means only the
//! user.

use crate::drive::Permission;

/// Domains that are personal accounts, not organisations.
const PERSONAL: &[&str] = &["gmail.com", "googlemail.com"];

/// Why an item counts as shared outside. Stable codes for the audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exposure {
    /// Anyone with the link, or anyone at all.
    Anyone,
    /// Everyone in another domain.
    OtherDomain,
    /// A person or group outside the organisation.
    Outsider,
}

impl Exposure {
    pub fn code(self) -> &'static str {
        match self {
            Self::Anyone => "anyone_with_link",
            Self::OtherDomain => "other_domain",
            Self::Outsider => "outside_person",
        }
    }

    /// In words, for the user. Never names anyone.
    pub fn words(self) -> &'static str {
        match self {
            Self::Anyone => "anyone with the link can see it",
            Self::OtherDomain => "it's shared with another organisation",
            Self::Outsider => "it's shared with someone outside your organisation",
        }
    }
}

/// The user's organisation: their email domain, or `None` for a personal
/// account.
pub fn organisation(user_email: &str) -> Option<String> {
    let domain = user_email.rsplit_once('@')?.1.to_ascii_lowercase();
    (!PERSONAL.contains(&domain.as_str())).then_some(domain)
}

/// Whether `email` is the user or in the user's organisation.
pub fn is_inside(email: &str, user_email: &str) -> bool {
    let email = email.to_ascii_lowercase();
    email == user_email.to_ascii_lowercase()
        || organisation(user_email)
            .is_some_and(|o| email.rsplit_once('@').is_some_and(|(_, d)| d == o))
}

/// The first way `perms` reach outside, if any.
pub fn exposure(perms: &[Permission], user_email: &str) -> Option<Exposure> {
    let org = organisation(user_email);
    let inside = |email: &str| is_inside(email, user_email);
    for p in perms.iter().filter(|p| !p.deleted) {
        match p.kind.as_str() {
            "anyone" => return Some(Exposure::Anyone),
            "domain" => {
                let d = p.domain.as_deref().unwrap_or("").to_ascii_lowercase();
                if org.as_deref() != Some(d.as_str()) {
                    return Some(Exposure::OtherDomain);
                }
            }
            "user" | "group" => match p.email_address.as_deref() {
                Some(e) if inside(e) => {}
                // No address to check: assume the worst.
                _ => return Some(Exposure::Outsider),
            },
            // A kind Drive adds later: don't guess.
            _ => return Some(Exposure::Outsider),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(e: &str) -> Permission {
        Permission {
            kind: "user".into(),
            email_address: Some(e.into()),
            ..Default::default()
        }
    }

    fn domain(d: &str) -> Permission {
        Permission {
            kind: "domain".into(),
            domain: Some(d.into()),
            ..Default::default()
        }
    }

    #[test]
    fn who_is_inside() {
        assert!(is_inside("Me@Example.com", "me@example.com"));
        assert!(is_inside("colleague@example.com", "me@example.com"));
        assert!(!is_inside("someone@other.org", "me@example.com"));
        // A personal account has no organisation: only the user is inside.
        assert!(is_inside("me@gmail.com", "me@gmail.com"));
        assert!(!is_inside("friend@gmail.com", "me@gmail.com"));
    }

    #[test]
    fn inside_the_organisation_is_fine() {
        let perms = [
            user("me@example.com"),
            user("Colleague@Example.com"),
            domain("example.com"),
        ];
        assert_eq!(exposure(&perms, "me@example.com"), None);
        assert_eq!(exposure(&[], "me@example.com"), None);
    }

    #[test]
    fn anything_outside_is_caught() {
        let me = "me@example.com";
        let anyone = Permission {
            kind: "anyone".into(),
            ..Default::default()
        };
        assert_eq!(exposure(&[anyone], me), Some(Exposure::Anyone));
        assert_eq!(
            exposure(&[domain("partner.example")], me),
            Some(Exposure::OtherDomain)
        );
        assert_eq!(
            exposure(&[user("a@partner.example")], me),
            Some(Exposure::Outsider)
        );
        // A subdomain is another organisation.
        assert_eq!(
            exposure(&[user("a@eu.example.com")], me),
            Some(Exposure::Outsider)
        );
        let no_address = Permission {
            kind: "group".into(),
            ..Default::default()
        };
        assert_eq!(exposure(&[no_address], me), Some(Exposure::Outsider));
        let odd = Permission {
            kind: "something_new".into(),
            ..Default::default()
        };
        assert_eq!(exposure(&[odd], me), Some(Exposure::Outsider));
        // A deleted account can't see anything.
        let gone = Permission {
            deleted: true,
            ..user("a@partner.example")
        };
        assert_eq!(exposure(&[gone], me), None);
    }

    #[test]
    fn a_personal_account_has_no_organisation() {
        assert_eq!(organisation("me@gmail.com"), None);
        assert_eq!(
            organisation("me@Example.com").as_deref(),
            Some("example.com")
        );
        let me = "me@gmail.com";
        assert_eq!(exposure(&[user("ME@gmail.com")], me), None);
        assert_eq!(
            exposure(&[user("friend@gmail.com")], me),
            Some(Exposure::Outsider)
        );
        assert_eq!(
            exposure(&[domain("gmail.com")], me),
            Some(Exposure::OtherDomain)
        );
    }
}
