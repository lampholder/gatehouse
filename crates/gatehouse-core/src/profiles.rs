//! Profiles and `profiles.json` (spec 10).
//!
//! The store is the only writer. Every save is validated and its rules
//! tidied ([`policy::normalise`]) here, whatever the UI sent. If the file
//! can't be read, the store refuses to write rather than replace it, and
//! says why.
//!
//! **Versions.** Every profile has a version number, 1 when it's made. A
//! save that changes anything makes the next one; a save that changes
//! nothing doesn't. Every version is appended to `profile-history.jsonl`
//! (one profile per line, mode 0600), which is never rewritten, so old
//! versions stay after later saves and after the profile is deleted.
//! Restoring an old version saves its content as a new version.
//! `profiles.json` is written first; a version that couldn't be appended
//! is appended at the next save or start.

use std::collections::HashSet;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::policy::{self, Rule};

pub const FILE_NAME: &str = "profiles.json";
pub const HISTORY_FILE_NAME: &str = "profile-history.jsonl";
const VERSION: u32 = 1;
pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_RULES: usize = 500;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    /// 1 for a new profile; one more for each save that changed it.
    #[serde(default = "first_version")]
    pub version: u32,
    pub name: String,
    /// Claude may create and change files in scope (phase 6). Never share,
    /// move, trash or delete them.
    pub allow_edits: bool,
    /// With edits on, each change waits for the user's Allow in Gatehouse.
    #[serde(default = "yes")]
    pub ask_before_edits: bool,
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
    #[serde(default)]
    pub allow_edits: bool,
    #[serde(default = "yes")]
    pub ask_before_edits: bool,
}

fn yes() -> bool {
    true
}

fn first_version() -> u32 {
    1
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
    #[error("That version of the profile isn't in its history.")]
    NoSuchVersion,
    #[error("{0}")]
    Invalid(String),
    #[error("Couldn't save profiles.json: {0}")]
    Io(String),
}

/// All profiles, plus why the file couldn't be read, if it couldn't.
#[derive(Debug, Clone, Serialize)]
pub struct ProfileList {
    pub profiles: Vec<Profile>,
    pub error: Option<String>,
}

pub struct ProfileStore {
    /// `profile-history.jsonl`, next to `profiles.json`.
    history: Option<PathBuf>,
    /// `None` keeps everything in memory (tests).
    path: Option<PathBuf>,
    state: Mutex<State>,
}

struct State {
    profiles: Vec<Profile>,
    unreadable: Option<String>,
    /// (id, version) of every line in the history file, so a version is
    /// appended once and a number is never used twice.
    recorded: HashSet<(String, u32)>,
}

impl ProfileStore {
    /// Reads `profiles.json` from `dir`. With no file, starts with no
    /// profiles. A profile from an older Gatehouse that allowed everything
    /// (`"unrestricted": true`) is dropped, and the file rewritten without it.
    pub async fn load(dir: Option<PathBuf>) -> Self {
        let path = dir.map(|d| d.join(FILE_NAME));
        let (profiles, unreadable, dropped) = match &path {
            None => (Vec::new(), None, false),
            Some(p) => match tokio::fs::read(p).await {
                Ok(bytes) => match parse(&bytes) {
                    Ok((profiles, dropped)) => (profiles, None, dropped),
                    Err(e) => {
                        tracing::warn!("profiles.json is unreadable; not touching it");
                        (Vec::new(), Some(e), false)
                    }
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None, false),
                Err(e) => (Vec::new(), Some(e.to_string()), false),
            },
        };
        let history = path.as_ref().map(|p| p.with_file_name(HISTORY_FILE_NAME));
        let recorded = history
            .as_deref()
            .map(read_history)
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.id, p.version))
            .collect();
        let store = Self {
            path,
            history,
            state: Mutex::new(State {
                profiles,
                unreadable,
                recorded,
            }),
        };
        {
            // Profiles from before versions, or a version whose append failed.
            let mut s = store.state.lock().await;
            let current = s.profiles.clone();
            store.record(&mut s, &current);
        }
        if dropped {
            tracing::info!("dropped an unrestricted profile from profiles.json");
            let s = store.state.lock().await;
            if let Err(e) = store.write(&s.profiles).await {
                tracing::warn!(error = %e, "couldn't rewrite profiles.json");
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
                version: 1,
                name,
                allow_edits: false,
                ask_before_edits: true,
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
        let next_version = self.next_version(&edit.id).await;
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
            let rules = valid_rules(edit.rules)?;
            let unchanged = p.name == name
                && p.default_length == edit.default_length
                && p.rules == rules
                && p.allow_edits == edit.allow_edits
                && p.ask_before_edits == edit.ask_before_edits;
            if unchanged {
                return Ok(p.clone());
            }
            p.name = name;
            p.default_length = edit.default_length;
            p.rules = rules;
            p.allow_edits = edit.allow_edits;
            p.ask_before_edits = edit.ask_before_edits;
            p.version = next_version;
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
            let base: String = src.name.chars().take(MAX_NAME_CHARS - 7).collect();
            let p = Profile {
                id: new_id("p"),
                version: 1,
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
            profiles.remove(i);
            Ok(())
        })
        .await
    }

    /// Every saved version of a profile, newest first. Includes versions of
    /// a deleted profile.
    pub async fn history(&self, id: &str) -> Vec<Profile> {
        let Some(path) = self.history.clone() else {
            return Vec::new();
        };
        let _hold = self.state.lock().await;
        let mut versions: Vec<Profile> = read_history(&path)
            .into_iter()
            .filter(|p| p.id == id)
            .collect();
        versions.sort_by_key(|p| std::cmp::Reverse(p.version));
        versions.dedup_by_key(|p| p.version);
        versions
    }

    /// Saves an old version's content as the profile's next version.
    pub async fn restore(&self, id: &str, version: u32) -> Result<Profile, ProfileError> {
        let old = self
            .history(id)
            .await
            .into_iter()
            .find(|p| p.version == version)
            .ok_or(ProfileError::NoSuchVersion)?;
        self.save(ProfileEdit {
            id: old.id,
            name: old.name,
            default_length: old.default_length,
            rules: old.rules,
            allow_edits: old.allow_edits,
            ask_before_edits: old.ask_before_edits,
        })
        .await
    }

    /// One more than any version the profile has had.
    async fn next_version(&self, id: &str) -> u32 {
        let s = self.state.lock().await;
        let current = s.profiles.iter().find(|p| p.id == id).map(|p| p.version);
        let recorded = s
            .recorded
            .iter()
            .filter(|(i, _)| i == id)
            .map(|(_, v)| *v)
            .max();
        current.max(recorded).unwrap_or(0) + 1
    }

    /// Appends the versions in `profiles` the history doesn't have yet. A
    /// failure is logged and tried again next time.
    fn record(&self, s: &mut State, profiles: &[Profile]) {
        let Some(path) = &self.history else { return };
        let new: Vec<&Profile> = profiles
            .iter()
            .filter(|p| !s.recorded.contains(&(p.id.clone(), p.version)))
            .collect();
        if new.is_empty() {
            return;
        }
        match append_history(path, &new) {
            Ok(()) => {
                for p in new {
                    s.recorded.insert((p.id.clone(), p.version));
                }
            }
            Err(e) => tracing::warn!(error = %e, "couldn't append to profile-history.jsonl"),
        }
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
        self.record(&mut s, &next);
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

/// The profiles, and whether any unrestricted ones were dropped.
fn parse(bytes: &[u8]) -> Result<(Vec<Profile>, bool), String> {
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
    let mut raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut dropped = false;
    if let Some(list) = raw.get_mut("profiles").and_then(|p| p.as_array_mut()) {
        let before = list.len();
        list.retain(|p| p.get("unrestricted") != Some(&serde_json::Value::Bool(true)));
        dropped = list.len() != before;
    }
    let file: File = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    Ok((file.profiles, dropped))
}

/// Every profile version in the history file. Lines that don't parse are
/// skipped: the history is a record, and one bad line shouldn't hide the
/// rest.
fn read_history(path: &Path) -> Vec<Profile> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            serde_json::from_str(l)
                .inspect_err(|e| tracing::warn!(error = %e, "skipping a profile-history line"))
                .ok()
        })
        .collect()
}

fn append_history(path: &Path, profiles: &[&Profile]) -> std::io::Result<()> {
    let mut text = String::new();
    for p in profiles {
        text.push_str(&serde_json::to_string(p).map_err(std::io::Error::other)?);
        text.push('\n');
    }
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_data()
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
            via_shortcut: false,
        }
    }

    fn edit(p: &Profile) -> ProfileEdit {
        ProfileEdit {
            id: p.id.clone(),
            name: p.name.clone(),
            default_length: p.default_length,
            rules: p.rules.clone(),
            allow_edits: p.allow_edits,
            ask_before_edits: p.ask_before_edits,
        }
    }

    async fn store(dir: &tempfile::TempDir) -> ProfileStore {
        ProfileStore::load(Some(dir.path().to_owned())).await
    }

    #[tokio::test]
    async fn first_run_has_no_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let list = s.list().await;
        assert_eq!(list.error, None);
        assert!(list.profiles.is_empty());
        // Nothing to write yet.
        assert!(!dir.path().join(FILE_NAME).exists());
    }

    #[tokio::test]
    async fn an_old_unrestricted_profile_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let kept = s.create().await.unwrap();
        drop(s);
        // Add an "Everything I can open" profile as an older Gatehouse wrote it.
        let path = dir.path().join(FILE_NAME);
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut old = json["profiles"][0].clone();
        old["id"] = "p_old".into();
        old["name"] = "Everything I can open".into();
        old["unrestricted"] = true.into();
        json["profiles"].as_array_mut().unwrap().push(old);
        json["profiles"][0]["unrestricted"] = false.into();
        std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();

        let s = store(&dir).await;
        let list = s.list().await;
        assert_eq!(list.error, None);
        assert_eq!(list.profiles, vec![kept]);
        // ...and gone from disk too.
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("p_old"));
        assert!(!text.contains("unrestricted"));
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
        assert_eq!(list.profiles.len(), 1);
        assert_eq!(s.get(&p.id).await.unwrap(), saved);
        // On disk, private.
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(dir.path().join(FILE_NAME)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join(FILE_NAME)).unwrap()).unwrap();
        assert_eq!(json["version"], 1);
        assert_eq!(json["profiles"][0]["default_length"], "until_18");
        assert_eq!(json["profiles"][0]["rules"][1]["effect"], "exclude");
        assert_eq!(json["profiles"][0]["rules"][1]["target_kind"], "folder");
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

    fn history_lines(dir: &tempfile::TempDir) -> Vec<(String, u32)> {
        read_history(&dir.path().join(HISTORY_FILE_NAME))
            .into_iter()
            .map(|p| (p.id, p.version))
            .collect()
    }

    #[tokio::test]
    async fn each_change_is_a_new_version_and_old_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        assert_eq!(p.version, 1);
        // Saving with nothing changed keeps the version.
        let same = s.save(edit(&p)).await.unwrap();
        assert_eq!((same.version, &same.updated_at), (1, &p.updated_at));
        let mut e = edit(&p);
        e.rules = vec![rule("f1", Effect::Include, &[])];
        let v2 = s.save(e).await.unwrap();
        assert_eq!(v2.version, 2);
        let mut e = edit(&v2);
        e.allow_edits = true;
        let v3 = s.save(e).await.unwrap();
        assert_eq!(v3.version, 3);
        let h = s.history(&p.id).await;
        assert_eq!(h.iter().map(|p| p.version).collect::<Vec<_>>(), [3, 2, 1]);
        assert_eq!(h[1], v2);
        assert!(h[2].rules.is_empty());
        // The file is private and only ever appended to.
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(dir.path().join(HISTORY_FILE_NAME)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(history_lines(&dir).len(), 3);
        // History outlives the profile, and a restart.
        s.delete(&p.id).await.unwrap();
        drop(s);
        let s = store(&dir).await;
        assert_eq!(s.history(&p.id).await.len(), 3);
    }

    #[tokio::test]
    async fn restoring_saves_the_old_content_as_a_new_version() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        let mut e = edit(&p);
        e.rules = vec![rule("f1", Effect::Include, &[])];
        e.name = "Research".into();
        let v2 = s.save(e).await.unwrap();
        let mut e = edit(&v2);
        e.rules = vec![rule("f2", Effect::Include, &[])];
        s.save(e).await.unwrap();
        let v4 = s.restore(&p.id, 2).await.unwrap();
        assert_eq!(v4.version, 4);
        assert_eq!((v4.rules.clone(), v4.name.clone()), (v2.rules, v2.name));
        assert_eq!(s.get(&p.id).await, Some(v4));
        assert_eq!(s.history(&p.id).await.len(), 4);
        assert_eq!(s.restore(&p.id, 9).await, Err(ProfileError::NoSuchVersion));
    }

    #[tokio::test]
    async fn profiles_from_before_versions_start_at_one() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        drop(s);
        // As an older Gatehouse wrote it: no version, no history file.
        let path = dir.path().join(FILE_NAME);
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        json["profiles"][0]
            .as_object_mut()
            .unwrap()
            .remove("version");
        std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
        std::fs::remove_file(dir.path().join(HISTORY_FILE_NAME)).unwrap();
        let s = store(&dir).await;
        assert_eq!(s.get(&p.id).await.unwrap().version, 1);
        assert_eq!(history_lines(&dir), [(p.id.clone(), 1)]);
    }

    #[tokio::test]
    async fn a_version_that_couldnt_be_recorded_is_recorded_later() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir).await;
        let p = s.create().await.unwrap();
        // The history file can't be written: a folder is in the way.
        let hist = dir.path().join(HISTORY_FILE_NAME);
        std::fs::remove_file(&hist).unwrap();
        std::fs::create_dir(&hist).unwrap();
        let mut e = edit(&p);
        e.allow_edits = true;
        let v2 = s.save(e).await.unwrap();
        assert_eq!(v2.version, 2);
        std::fs::remove_dir(&hist).unwrap();
        drop(s);
        // Next start appends what's current; nothing reuses a number.
        let s = store(&dir).await;
        assert_eq!(history_lines(&dir), [(p.id.clone(), 2)]);
        let mut e = edit(&v2);
        e.allow_edits = false;
        assert_eq!(s.save(e).await.unwrap().version, 3);
    }
}
