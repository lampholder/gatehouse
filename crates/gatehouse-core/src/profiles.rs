//! Profiles and `profiles.json` (spec 10).
//!
//! The store is the only writer. Every save is validated and its rules
//! tidied ([`policy::normalise`]) here, whatever the UI sent. If the file
//! can't be read, the store refuses to write rather than replace it, and
//! says why.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::policy::{self, Rule};

pub const FILE_NAME: &str = "profiles.json";
const VERSION: u32 = 1;
pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_RULES: usize = 500;
pub const UNRESTRICTED_NAME: &str = "Everything I can open";

/// Default session length (spec 9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionLength {
    #[serde(rename = "30m")]
    HalfHour,
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "4h")]
    FourHours,
    /// Until 18:00 local time.
    #[serde(rename = "until_18")]
    UntilSix,
}

impl SessionLength {
    /// Spec 5.2: unrestricted sessions are capped at 60 minutes.
    pub fn allowed_unrestricted(self) -> bool {
        matches!(self, Self::HalfHour | Self::Hour)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// "Everything I can open" (spec 5.2): a flag, not a rule.
    pub unrestricted: bool,
    /// Always false in v1 (spec 2).
    pub allow_edits: bool,
    pub default_length: SessionLength,
    pub rules: Vec<Rule>,
    pub created_at: String,
    pub updated_at: String,
}

/// What the UI sends to save: the parts a person can change.
#[derive(Debug, Clone, Deserialize)]
pub struct ProfileEdit {
    pub id: String,
    pub name: String,
    pub default_length: SessionLength,
    pub rules: Vec<Rule>,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    profiles: Vec<Profile>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProfileError {
    #[error(
        "Gatehouse couldn't read profiles.json ({0}), so it won't change it. Fix or move the file, then restart Gatehouse."
    )]
    Unreadable(String),
    #[error("That profile doesn't exist any more.")]
    NotFound,
    #[error("{0}")]
    Invalid(String),
    #[error("Couldn't save profiles.json: {0}")]
    Io(String),
    #[error("\"{UNRESTRICTED_NAME}\" can't be deleted or duplicated.")]
    Unrestricted,
}

/// All profiles, plus why the file couldn't be read, if it couldn't.
#[derive(Debug, Clone, Serialize)]
pub struct ProfileList {
    pub profiles: Vec<Profile>,
    pub error: Option<String>,
}

pub struct ProfileStore {
    /// `None` keeps everything in memory (tests).
    path: Option<PathBuf>,
    state: Mutex<State>,
}

struct State {
    profiles: Vec<Profile>,
    unreadable: Option<String>,
}

impl ProfileStore {
    /// Reads `profiles.json` from `dir`. With no file, starts with just
    /// "Everything I can open" and writes it.
    pub async fn load(dir: Option<PathBuf>) -> Self {
        let path = dir.map(|d| d.join(FILE_NAME));
        let (profiles, unreadable, fresh) = match &path {
            None => (Vec::new(), None, true),
            Some(p) => match tokio::fs::read(p).await {
                Ok(bytes) => match parse(&bytes) {
                    Ok(profiles) => (profiles, None, false),
                    Err(e) => {
                        tracing::warn!("profiles.json is unreadable; not touching it");
                        (Vec::new(), Some(e), false)
                    }
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None, true),
                Err(e) => (Vec::new(), Some(e.to_string()), false),
            },
        };
        let store = Self {
            path,
            state: Mutex::new(State {
                profiles,
                unreadable,
            }),
        };
        if fresh {
            let mut s = store.state.lock().await;
            s.profiles.push(Profile {
                id: new_id("p"),
                name: UNRESTRICTED_NAME.into(),
                unrestricted: true,
                allow_edits: false,
                default_length: SessionLength::HalfHour,
                rules: Vec::new(),
                created_at: now(),
                updated_at: now(),
            });
            if let Err(e) = store.write(&s.profiles).await {
                tracing::warn!(error = %e, "couldn't write the first profiles.json");
            }
        }
        store
    }

    pub async fn list(&self) -> ProfileList {
        let s = self.state.lock().await;
        ProfileList {
            profiles: s.profiles.clone(),
            error: s
                .unreadable
                .as_ref()
                .map(|e| ProfileError::Unreadable(e.clone()).to_string()),
        }
    }

    pub async fn get(&self, id: &str) -> Option<Profile> {
        let s = self.state.lock().await;
        s.profiles.iter().find(|p| p.id == id).cloned()
    }

    /// A new, empty profile, saved straight away.
    pub async fn create(&self) -> Result<Profile, ProfileError> {
        self.mutate(|profiles| {
            let name = unique_name(profiles, "New profile");
            let p = Profile {
                id: new_id("p"),
                name,
                unrestricted: false,
                allow_edits: false,
                default_length: SessionLength::Hour,
                rules: Vec::new(),
                created_at: now(),
                updated_at: now(),
            };
            profiles.push(p.clone());
            Ok(p)
        })
        .await
    }

    /// Saves changes to an existing profile. Returns it as stored, with its
    /// rules tidied.
    pub async fn save(&self, edit: ProfileEdit) -> Result<Profile, ProfileError> {
        self.mutate(|profiles| {
            if !profiles.iter().any(|p| p.id == edit.id) {
                return Err(ProfileError::NotFound);
            }
            let name = valid_name(&edit.name)?;
            if profiles
                .iter()
                .any(|p| p.id != edit.id && p.name.eq_ignore_ascii_case(&name))
            {
                return Err(ProfileError::Invalid(format!(
                    "There's already a profile called \"{name}\"."
                )));
            }
            let p = profiles
                .iter_mut()
                .find(|p| p.id == edit.id)
                .ok_or(ProfileError::NotFound)?;
            if p.unrestricted {
                if !edit.rules.is_empty() {
                    return Err(ProfileError::Invalid(
                        "This profile has no rules: it allows anything you can open.".into(),
                    ));
                }
                if !edit.default_length.allowed_unrestricted() {
                    return Err(ProfileError::Invalid(
                        "Sessions for this profile can be at most an hour.".into(),
                    ));
                }
            }
            let rules = valid_rules(edit.rules)?;
            p.name = name;
            p.default_length = edit.default_length;
            p.rules = rules;
            p.allow_edits = false;
            p.updated_at = now();
            Ok(p.clone())
        })
        .await
    }

    /// A copy named "<name> (copy)", saved straight away.
    pub async fn duplicate(&self, id: &str) -> Result<Profile, ProfileError> {
        self.mutate(|profiles| {
            let src = profiles
                .iter()
                .find(|p| p.id == id)
                .ok_or(ProfileError::NotFound)?;
            if src.unrestricted {
                return Err(ProfileError::Unrestricted);
            }
            let base: String = src.name.chars().take(MAX_NAME_CHARS - 7).collect();
            let p = Profile {
                id: new_id("p"),
                name: unique_name(profiles, &format!("{base} (copy)")),
                rules: src
                    .rules
                    .iter()
                    .map(|r| Rule {
                        id: new_id("r"),
                        ..r.clone()
                    })
                    .collect(),
                created_at: now(),
                updated_at: now(),
                ..src.clone()
            };
            profiles.push(p.clone());
            Ok(p)
        })
        .await
    }

    pub async fn delete(&self, id: &str) -> Result<(), ProfileError> {
        self.mutate(|profiles| {
            let i = profiles
                .iter()
                .position(|p| p.id == id)
                .ok_or(ProfileError::NotFound)?;
            if profiles[i].unrestricted {
                return Err(ProfileError::Unrestricted);
            }
            profiles.remove(i);
            Ok(())
        })
        .await
    }

    /// Applies `f` to a copy, writes it, and only then keeps it.
    async fn mutate<T>(
        &self,
        f: impl FnOnce(&mut Vec<Profile>) -> Result<T, ProfileError>,
    ) -> Result<T, ProfileError> {
        let mut s = self.state.lock().await;
        if let Some(e) = &s.unreadable {
            return Err(ProfileError::Unreadable(e.clone()));
        }
        let mut next = s.profiles.clone();
        let out = f(&mut next)?;
        self.write(&next)
            .await
            .map_err(|e| ProfileError::Io(e.to_string()))?;
        s.profiles = next;
        Ok(out)
    }

    async fn write(&self, profiles: &[Profile]) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = File {
            version: VERSION,
            profiles: profiles.to_vec(),
        };
        let json = serde_json::to_vec_pretty(&file).expect("profiles serialise");
        crate::fsutil::write_atomic(path, &json).await
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<Profile>, String> {
    #[derive(Deserialize)]
    struct Version {
        version: u32,
    }
    let v: Version = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if v.version != VERSION {
        return Err(format!(
            "version {} isn't one this Gatehouse knows",
            v.version
        ));
    }
    let file: File = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    Ok(file.profiles)
}

fn valid_name(name: &str) -> Result<String, ProfileError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ProfileError::Invalid("Give the profile a name.".into()));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(ProfileError::Invalid(format!(
            "Profile names can be at most {MAX_NAME_CHARS} characters."
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(ProfileError::Invalid(
            "Profile names can't contain line breaks or control characters.".into(),
        ));
    }
    Ok(name.to_owned())
}

fn valid_rules(rules: Vec<Rule>) -> Result<Vec<Rule>, ProfileError> {
    if rules.len() > MAX_RULES {
        return Err(ProfileError::Invalid(format!(
            "A profile can have at most {MAX_RULES} rules."
        )));
    }
    for r in &rules {
        if r.id.is_empty() || r.target_id.is_empty() {
            return Err(ProfileError::Invalid(
                "A rule is missing its target.".into(),
            ));
        }
        if r.ancestor_ids.iter().any(|a| a == &r.target_id) {
            return Err(ProfileError::Invalid("A rule is inside itself.".into()));
        }
    }
    Ok(policy::normalise(rules))
}

/// `base`, or `base 2`, `base 3`… if that's taken.
fn unique_name(profiles: &[Profile], base: &str) -> String {
    let taken = |n: &str| profiles.iter().any(|p| p.name.eq_ignore_ascii_case(n));
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|i| format!("{base} {i}"))
        .find(|n| !taken(n))
        .expect("some number is free")
}

/// `p_` or `r_` and 128 random bits in hex.
pub fn new_id(prefix: &str) -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("the OS has random numbers");
    format!("{prefix}_{:032x}", u128::from_le_bytes(b))
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Effect, TargetKind};

    fn rule(target: &str, effect: Effect, ancestors: &[&str]) -> Rule {
        Rule {
            id: new_id("r"),
            target_id: target.into(),
            target_kind: TargetKind::Folder,
            effect,
            display_path: format!("Drive › {target}"),
            drive_id: Some("d".into()),
            ancestor_ids: ancestors.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn edit(p: &Profile) -> ProfileEdit {
        ProfileEdit {
            id: p.id.clone(),
            name: p.name.clone(),
            default_length: p.default_length,
            rules: p.rules.clone(),
        }
    }

    async fn store(dir: &tempfile::TempDir) -> ProfileStore {
        ProfileStore::load(Some(dir.path().to_owned())).await
    }

    #[tokio::test]
    async fn first_run_has_only_the_unrestricted_profile() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let list = s.list().await;
        assert_eq!(list.error, None);
        assert_eq!(list.profiles.len(), 1);
        let p = &list.profiles[0];
        assert!(p.unrestricted);
        assert_eq!(p.name, UNRESTRICTED_NAME);
        assert_eq!(p.default_length, SessionLength::HalfHour);
        // ...and it's on disk, private.
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(dir.path().join(FILE_NAME)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }

    #[tokio::test]
    async fn profiles_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        assert_eq!(p.name, "New profile");
        assert_eq!(p.default_length, SessionLength::Hour);
        let mut e = edit(&p);
        e.name = "  Product research ".into();
        e.default_length = SessionLength::UntilSix;
        e.rules = vec![
            rule("d", Effect::Include, &[]),
            rule("f", Effect::Exclude, &["d"]),
        ];
        let saved = s.save(e).await.unwrap();
        assert_eq!(saved.name, "Product research");
        drop(s);

        let s = store(&dir).await;
        let list = s.list().await;
        assert_eq!(list.profiles.len(), 2);
        assert_eq!(s.get(&p.id).await.unwrap(), saved);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join(FILE_NAME)).unwrap()).unwrap();
        assert_eq!(json["version"], 1);
        assert_eq!(json["profiles"][1]["default_length"], "until_18");
        assert_eq!(json["profiles"][1]["rules"][1]["effect"], "exclude");
        assert_eq!(json["profiles"][1]["rules"][1]["target_kind"], "folder");
    }

    #[tokio::test]
    async fn save_tidies_rules_whatever_the_ui_sent() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let mut e = edit(&p);
        e.rules = vec![
            rule("d", Effect::Include, &[]),
            rule("f", Effect::Include, &["d"]), // redundant
            rule("x", Effect::Exclude, &[]),    // excludes nothing
        ];
        let saved = s.save(e).await.unwrap();
        assert_eq!(saved.rules.len(), 1);
        assert_eq!(saved.rules[0].target_id, "d");
    }

    #[tokio::test]
    async fn bad_saves_are_refused_and_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let other = s.create().await.unwrap();
        assert_eq!(other.name, "New profile 2");

        let try_save = |f: fn(&mut ProfileEdit)| {
            let mut e = edit(&p);
            f(&mut e);
            s.save(e)
        };
        for (f, why) in [
            (
                (|e: &mut ProfileEdit| e.name = "   ".into()) as fn(&mut ProfileEdit),
                "a name",
            ),
            (|e| e.name = "x".repeat(81), "at most 80"),
            (|e| e.name = "a\nb".into(), "line breaks"),
            (|e| e.name = "new profile 2".into(), "already a profile"),
            (
                |e| e.rules = vec![rule("", Effect::Include, &[])],
                "missing",
            ),
            (
                |e| e.rules = vec![rule("a", Effect::Include, &["a"])],
                "inside itself",
            ),
            (
                |e| {
                    e.rules = (0..501)
                        .map(|i| rule(&format!("t{i}"), Effect::Include, &[]))
                        .collect()
                },
                "at most 500",
            ),
            (|e| e.id = "p_nope".into(), "doesn't exist"),
        ] {
            let err = try_save(f).await.unwrap_err().to_string();
            assert!(err.contains(why), "{err} should mention {why}");
        }
        assert_eq!(s.get(&p.id).await.unwrap(), p);
    }

    #[tokio::test]
    async fn the_unrestricted_profile_has_limits() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let u = s.list().await.profiles[0].clone();

        let mut e = edit(&u);
        e.rules = vec![rule("d", Effect::Include, &[])];
        assert!(matches!(s.save(e).await, Err(ProfileError::Invalid(_))));

        let mut e = edit(&u);
        e.default_length = SessionLength::FourHours;
        assert!(matches!(s.save(e).await, Err(ProfileError::Invalid(_))));
        let mut e = edit(&u);
        e.default_length = SessionLength::UntilSix;
        assert!(matches!(s.save(e).await, Err(ProfileError::Invalid(_))));

        let mut e = edit(&u);
        e.default_length = SessionLength::Hour;
        e.name = "Anything".into();
        let saved = s.save(e).await.unwrap();
        assert!(saved.unrestricted);

        assert_eq!(s.delete(&u.id).await, Err(ProfileError::Unrestricted));
        assert!(matches!(
            s.duplicate(&u.id).await,
            Err(ProfileError::Unrestricted)
        ));
    }

    #[tokio::test]
    async fn duplicate_copies_rules_with_new_ids() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let mut e = edit(&p);
        e.name = "Research".into();
        e.rules = vec![rule("d", Effect::Include, &[])];
        let p = s.save(e).await.unwrap();

        let copy = s.duplicate(&p.id).await.unwrap();
        assert_eq!(copy.name, "Research (copy)");
        assert_ne!(copy.id, p.id);
        assert_eq!(copy.rules[0].target_id, "d");
        assert_ne!(copy.rules[0].id, p.rules[0].id);
        assert_eq!(s.duplicate(&p.id).await.unwrap().name, "Research (copy) 2");
    }

    #[tokio::test]
    async fn delete_removes_it_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        s.delete(&p.id).await.unwrap();
        assert_eq!(s.delete(&p.id).await, Err(ProfileError::NotFound));
        assert!(store(&dir).await.get(&p.id).await.is_none());
    }

    #[tokio::test]
    async fn an_unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        for bad in [&b"{not json"[..], br#"{"version": 2, "profiles": []}"#] {
            std::fs::write(&path, bad).unwrap();
            let s = store(&dir).await;
            let list = s.list().await;
            assert!(list.profiles.is_empty());
            assert!(list.error.unwrap().contains("won't change it"));
            assert!(matches!(s.create().await, Err(ProfileError::Unreadable(_))));
            assert_eq!(std::fs::read(&path).unwrap(), bad);
        }
    }

    #[test]
    fn ids_are_random_and_prefixed() {
        let a = new_id("p");
        assert!(a.starts_with("p_") && a.len() == 34);
        assert_ne!(a, new_id("p"));
    }
}
