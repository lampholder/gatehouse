//! The audit log (spec 7.2): one JSON line per event in
//! `audit/YYYY-MM-DD.jsonl` (UTC dates), hash-chained across files.
//!
//! `hash = sha256(prev_hash_bytes || canonical_json(entry_without_hash))`,
//! where `canonical_json` is RFC 8785 (JCS). The first entry's `prev` is 64
//! zeros. The chain is checked when Gatehouse starts and when the user asks;
//! a break shows a red banner and is logged as an `audit_chain_broken`
//! event.
//!
//! **What the chain doesn't prove.** Anyone who can write these files can
//! also rewrite the whole chain from the first broken entry onwards, and it
//! will verify again. The chain catches accidental damage and careless
//! edits, not a local attacker. Shipping the log somewhere else as it's
//! written is what closes that gap.
//!
//! The folder is the user's choice (Settings); [`AuditLog::move_to`]
//! moves the files there and carries on the same chain.
//!
//! **What's never written:** file content, search terms (only their
//! length), and the names of anything Claude was refused or that was
//! filtered out. The Activity screen also shows the names of allowed items,
//! the search text and the exact text Claude received; those are held in
//! memory only ([`Activity`]) and are gone when Gatehouse quits.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::io::{BufRead, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::state::Core;

/// The folder's name inside the app directory, used before the folder
/// could be chosen (and still the default off macOS).
pub const DIR_NAME: &str = "audit";
/// Entries the Activity screen can show, newest kept.
pub const KEEP_RECENT: usize = 500;
/// "What Claude received" is cut to this many characters in memory.
pub const RECEIVED_MAX_CHARS: usize = 20_000;
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// One line of the log. Every key is always written, `null` when it
/// doesn't apply, so each line has the same shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    pub ts: String,
    /// `tool_call`, `session_start`, `session_extended`, `session_end`,
    /// `session_expired`, `profile_saved`, `profile_deleted`,
    /// `auth_signed_in`, `auth_needs_sign_in`, `auth_signed_out`,
    /// `app_start`, `app_quit` or `audit_chain_broken`.
    pub event: String,
    pub tool: Option<String>,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    /// The profile's version: for a tool call, the one that decided it.
    /// Missing from entries written before profiles had versions.
    pub profile_version: Option<u32>,
    /// `allow`, `deny`, `filtered`, `refused_no_session` or `error`.
    pub decision: Option<String>,
    pub reason: Option<String>,
    pub rule_id: Option<String>,
    pub file_ids: Vec<String>,
    /// For example `{"examined": 9, "returned": 3}` for a search.
    pub counts: Option<BTreeMap<String, u64>>,
    pub query_len: Option<u64>,
    /// A short code that explains the event, such as a session's length
    /// (`1h`) or why it ended (`ended_by_user`). Never names or content.
    pub detail: Option<String>,
    /// The service a tool call went to: `drive` or `jira`. Missing from
    /// entries written before 0.8.0.
    pub service: Option<String>,
    /// Jira: the projects of the issues in `file_ids`. Empty otherwise.
    #[serde(default)]
    pub project_ids: Vec<String>,
    /// What was touched, by name: a file's name, or an issue's key and
    /// summary (Activity handoff 6). Never content. Never set for a Drive
    /// item that was refused. Missing from older entries, which kept names
    /// in memory only.
    pub target_name: Option<String>,
    pub prev: String,
    pub hash: String,
}

impl Entry {
    pub fn event(event: &str) -> Self {
        Self {
            event: event.to_owned(),
            ..Default::default()
        }
    }

    pub fn detail(mut self, d: impl Into<String>) -> Self {
        self.detail = Some(d.into());
        self
    }

    pub fn profile(mut self, id: &str, name: &str) -> Self {
        self.profile_id = Some(id.to_owned());
        self.profile_name = Some(name.to_owned());
        self
    }

    pub fn version(mut self, v: u32) -> Self {
        self.profile_version = Some(v);
        self
    }
}

impl Activity {
    /// An entry with none of the details only memory holds.
    fn bare(entry: Entry) -> Self {
        Self {
            outcome: outcome(&entry),
            entry,
            query: None,
            received: None,
            received_truncated: false,
            sent: None,
        }
    }
}

/// What only memory holds about an entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extras {
    pub query: Option<String>,
    /// The exact text Claude got back.
    pub received: Option<String>,
    /// For an edit: what Claude asked to write.
    pub sent: Option<String>,
}

/// A row on the Activity screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Activity {
    #[serde(flatten)]
    pub entry: Entry,
    /// A call's result, worked out once here for every screen.
    pub outcome: Option<Outcome>,
    pub query: Option<String>,
    pub received: Option<String>,
    pub received_truncated: bool,
    pub sent: Option<String>,
}

/// The chain's state, for the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AuditView {
    pub intact: bool,
    pub entries: u64,
    /// Where the chain first breaks, in words.
    pub problem: Option<String>,
    /// The entry it breaks at, to select on the Activity screen.
    pub broken_at: Option<u64>,
    /// Set if the last write failed.
    pub write_error: Option<String>,
    pub path: Option<String>,
}

/// What a pass over the files found.
#[derive(Debug, Default)]
pub struct Verified {
    pub entries: u64,
    pub problem: Option<String>,
    /// The `seq` of the entry where it breaks, as far as it can tell.
    pub broken_at: Option<u64>,
    /// The last readable entry's `seq` and `hash`: where new entries chain on.
    pub tail: Option<(u64, String)>,
    /// The last [`KEEP_RECENT`] readable entries, oldest first.
    pub recent: VecDeque<Entry>,
}

struct Inner {
    /// `None` keeps everything in memory (tests, and no home directory).
    dir: Option<PathBuf>,
    seq: u64,
    prev: String,
    recent: VecDeque<Activity>,
    view: AuditView,
    /// The problem last logged, so the same break isn't logged twice.
    reported: Option<String>,
}

pub struct AuditLog {
    core: Core,
    clock: Clock,
    inner: Mutex<Inner>,
    /// Told after every entry written, so the chain is checked again.
    appended: std::sync::Arc<tokio::sync::Notify>,
}

impl AuditLog {
    /// Opens the log in `app_dir/audit`, checks the chain and continues it.
    pub fn open(core: Core, app_dir: Option<&Path>, clock: Clock) -> Self {
        Self::open_at(core, app_dir.map(|d| d.join(DIR_NAME)), clock)
    }

    /// Opens the log in `dir` itself, checks the chain and continues it.
    pub fn open_at(core: Core, dir: Option<PathBuf>, clock: Clock) -> Self {
        let found = match &dir {
            Some(d) => verify_dir(d),
            None => Verified::default(),
        };
        let (seq, prev) = found.tail.clone().unwrap_or((0, GENESIS.to_owned()));
        let log = Self {
            core,
            clock,
            inner: Mutex::new(Inner {
                dir: dir.clone(),
                seq,
                prev,
                recent: found.recent.iter().cloned().map(Activity::bare).collect(),
                view: AuditView {
                    intact: found.problem.is_none(),
                    entries: found.entries,
                    problem: found.problem.clone(),
                    broken_at: found.broken_at,
                    write_error: None,
                    path: dir.as_ref().map(|d| d.display().to_string()),
                },
                reported: None,
            }),
            appended: Default::default(),
        };
        log.publish();
        log.report(found.problem);
        log
    }

    pub fn in_memory(core: Core, clock: Clock) -> Self {
        Self::open(core, None, clock)
    }

    /// Adds an event to the chain and returns it as written. If it can't be
    /// written, nothing changes: the chain on disk stays intact, the error
    /// shows in the UI, and the next append tries again.
    pub fn append(&self, entry: Entry) -> Result<Entry, String> {
        self.append_with(entry, Extras::default())
    }

    /// For events that go ahead whether or not they're logged (sessions,
    /// profiles, sign-in, start and quit). A failure still shows in the
    /// UI, and Claude's calls are refused until the log works again.
    pub fn note(&self, entry: Entry) {
        let _ = self.append(entry);
    }

    /// Whether the last write worked. Tool calls are refused while it
    /// didn't (see [`crate::gate`]).
    pub fn healthy(&self) -> bool {
        self.lock().view.write_error.is_none()
    }

    pub fn append_with(&self, mut entry: Entry, extras: Extras) -> Result<Entry, String> {
        let now = (self.clock)();
        let mut i = self.lock();
        entry.seq = i.seq + 1;
        entry.ts = now.to_rfc3339_opts(SecondsFormat::Secs, true);
        entry.prev = i.prev.clone();
        entry.hash = String::new();
        entry.hash = hash_entry(&entry);
        if let Some(Err(e)) = i.dir.as_ref().map(|d| write_line(d, &now, &entry)) {
            let msg = format!("Couldn't write the audit log: {e}");
            tracing::error!(error = %e, "audit write failed");
            i.view.write_error = Some(msg.clone());
            let view = i.view.clone();
            drop(i);
            self.core.update(|s| s.audit = Some(view));
            return Err(msg);
        }
        i.seq = entry.seq;
        i.prev = entry.hash.clone();
        i.view.entries += 1;
        i.view.write_error = None;

        let (received, received_truncated) = match extras.received {
            Some(t) if t.chars().count() > RECEIVED_MAX_CHARS => {
                (Some(t.chars().take(RECEIVED_MAX_CHARS).collect()), true)
            }
            other => (other, false),
        };
        i.recent.push_back(Activity {
            outcome: outcome(&entry),
            entry: entry.clone(),
            query: extras.query,
            received,
            received_truncated,
            sent: extras.sent.map(|t| cap_chars(&t)),
        });
        while i.recent.len() > KEEP_RECENT {
            i.recent.pop_front();
        }
        let view = i.view.clone();
        drop(i);
        self.core.update(|s| s.audit = Some(view));
        self.appended.notify_one();
        Ok(entry)
    }

    /// The latest entries, newest first.
    pub fn recent(&self) -> Vec<Activity> {
        self.lock().recent.iter().rev().cloned().collect()
    }

    /// Checks the whole chain again (spec 7.2, "on demand").
    pub fn verify(&self) -> AuditView {
        let found = {
            // Hold the lock so nothing is appended mid-check.
            let mut i = self.lock();
            let Some(dir) = i.dir.clone() else {
                return i.view.clone();
            };
            let found = verify_dir(&dir);
            i.view.intact = found.problem.is_none();
            i.view.entries = found.entries;
            i.view.problem = found.problem.clone();
            i.view.broken_at = found.broken_at;
            found
        };
        self.publish();
        self.report(found.problem);
        self.lock().view.clone()
    }

    pub fn view(&self) -> AuditView {
        self.lock().view.clone()
    }

    /// Notified after each entry is written.
    pub fn appended(&self) -> std::sync::Arc<tokio::sync::Notify> {
        self.appended.clone()
    }

    /// Checks the whole chain again without holding up new entries
    /// (Activity handoff 7: "Log intact" only stands over checked entries,
    /// and a line changed on disk shows within one new entry). An entry
    /// written while it reads is checked next time.
    pub fn recheck(&self) -> AuditView {
        let Some(dir) = self.dir() else {
            return self.view();
        };
        let found = verify_dir(&dir);
        {
            let mut i = self.lock();
            i.view.intact = found.problem.is_none();
            i.view.problem = found.problem.clone();
            i.view.broken_at = found.broken_at;
            i.view.entries = i.view.entries.max(found.entries);
        }
        self.publish();
        self.report(found.problem);
        self.view()
    }

    /// Copies every log file, oldest first, into one file at `to` (0600).
    /// Returns the number of lines.
    pub fn export(&self, to: &Path) -> std::io::Result<u64> {
        let hold = self.lock();
        let Some(dir) = hold.dir.clone() else {
            return Err(std::io::Error::other("there's no audit log on disk"));
        };
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(to)?;
        let mut lines = 0;
        for f in log_files(&dir)? {
            let bytes = std::fs::read(&f)?;
            lines += bytes.iter().filter(|b| **b == b'\n').count() as u64;
            out.write_all(&bytes)?;
        }
        out.sync_all()?;
        Ok(lines)
    }

    /// The folder the log is written to.
    pub fn dir(&self) -> Option<PathBuf> {
        self.lock().dir.clone()
    }

    /// Moves the log to `to` and writes there from now on: copies every
    /// file, checks the copy carries the same chain, then removes the old
    /// files. `to` must have no log files of its own. If anything fails,
    /// the copies are removed and the log stays where it was.
    pub fn move_to(&self, to: &Path) -> Result<(), String> {
        let mut i = self.lock();
        let Some(from) = i.dir.clone() else {
            return Err("There's no audit log on disk to move.".into());
        };
        if same_dir(&from, to) {
            return Ok(());
        }
        match log_files(to) {
            Ok(f) if !f.is_empty() => {
                return Err("That folder already has audit log files in it. \
                    Choose another folder, or move those files away first."
                    .into());
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("Can't use that folder: {e}"));
            }
            _ => {}
        }
        let files = match log_files(&from) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("Can't read the audit log: {e}")),
        };
        let before = verify_dir(&from);
        let mut copied = Vec::new();
        let copy = (|| -> std::io::Result<()> {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(to)?;
            for f in &files {
                let dest = to.join(f.file_name().unwrap_or_default());
                let mut out = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&dest)?;
                copied.push(dest);
                out.write_all(&std::fs::read(f)?)?;
                out.sync_all()?;
            }
            Ok(())
        })();
        let after = verify_dir(to);
        let same = after.tail == before.tail && after.entries == before.entries;
        if let Err(e) = copy.as_ref().map_err(|e| e.to_string()).and_then(|_| {
            if same {
                Ok(())
            } else {
                Err("the copy didn't match".into())
            }
        }) {
            for c in &copied {
                let _ = std::fs::remove_file(c);
            }
            return Err(format!("Couldn't move the audit log: {e}"));
        }
        i.dir = Some(to.to_owned());
        i.view.path = Some(to.display().to_string());
        drop(i);
        for f in &files {
            let _ = std::fs::remove_file(f);
        }
        // Only if it's empty now; anything else there stays.
        let _ = std::fs::remove_dir(&from);
        self.publish();
        self.note(Entry::event("audit_log_moved"));
        Ok(())
    }

    fn publish(&self) {
        let view = self.lock().view.clone();
        self.core.update(|s| s.audit = Some(view));
    }

    /// Logs a break once.
    fn report(&self, problem: Option<String>) {
        let Some(p) = problem else { return };
        {
            let mut i = self.lock();
            if i.reported.as_deref() == Some(p.as_str()) {
                return;
            }
            i.reported = Some(p.clone());
        }
        tracing::error!(problem = %p, "audit chain broken");
        self.note(Entry::event("audit_chain_broken").detail(p));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(x), Ok(y)) if x == y
        )
}

// -- The chain ----------------------------------------------------------------

/// `sha256(prev bytes || JCS(entry without "hash"))`, lowercase hex.
pub fn hash_entry(entry: &Entry) -> String {
    let mut v = serde_json::to_value(entry).expect("entries serialise");
    hash_value(&mut v).unwrap_or_default()
}

/// As [`hash_entry`], for a line as read. `None` if `prev` isn't 64 hex
/// digits.
fn hash_value(v: &mut Value) -> Option<String> {
    let obj = v.as_object_mut()?;
    obj.remove("hash");
    let prev = unhex(obj.get("prev")?.as_str()?)?;
    let mut h = Sha256::new();
    h.update(prev);
    h.update(canonical(v).as_bytes());
    Some(hex(&h.finalize()))
}

/// Checks every `YYYY-MM-DD.jsonl` in `dir`, in date order. Reports the
/// first break and carries on from it, so the count and tail still cover
/// every readable line.
pub fn verify_dir(dir: &Path) -> Verified {
    let mut out = Verified::default();
    let files = match log_files(dir) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        Err(e) => {
            out.problem = Some(format!("the audit folder can't be read ({e})"));
            return out;
        }
    };
    let mut prev = GENESIS.to_owned();
    let mut want_seq = 1u64;
    for path in files {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) => {
                fail(&mut out, want_seq, format!("{name} can't be read ({e})"));
                continue;
            }
        };
        for (n, line) in std::io::BufReader::new(file).lines().enumerate() {
            let at = format!("{name} line {}", n + 1);
            let line = match line {
                Ok(l) if l.trim().is_empty() => continue,
                Ok(l) => l,
                Err(_) => {
                    fail(&mut out, want_seq, format!("{at} can't be read"));
                    continue;
                }
            };
            let Ok(mut v) = serde_json::from_str::<Value>(&line) else {
                fail(&mut out, want_seq, format!("{at} isn't a valid entry"));
                continue;
            };
            let typed = serde_json::from_value::<Entry>(v.clone()).ok();
            let Some(entry) = typed else {
                fail(&mut out, want_seq, format!("{at} isn't a valid entry"));
                continue;
            };
            out.entries += 1;
            if entry.seq != want_seq {
                fail(
                    &mut out,
                    want_seq,
                    format!("{at} is entry {}, expected {want_seq}", entry.seq),
                );
            }
            if entry.prev != prev {
                fail(
                    &mut out,
                    entry.seq,
                    format!("{at} doesn't follow on from the entry before"),
                );
            }
            if hash_value(&mut v).as_deref() != Some(entry.hash.as_str()) {
                fail(
                    &mut out,
                    entry.seq,
                    format!("{at} has been changed since it was written"),
                );
            }
            want_seq = entry.seq + 1;
            prev = entry.hash.clone();
            out.tail = Some((entry.seq, entry.hash.clone()));
            out.recent.push_back(entry);
            if out.recent.len() > KEEP_RECENT {
                out.recent.pop_front();
            }
        }
    }
    out
}

/// Keeps the first problem found.
fn fail(out: &mut Verified, seq: u64, p: String) {
    if out.problem.is_none() {
        out.problem = Some(p);
        out.broken_at = Some(seq);
    }
}

fn log_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_log_name)
        })
        .collect();
    files.sort();
    Ok(files)
}

/// `YYYY-MM-DD.jsonl`
fn is_log_name(n: &str) -> bool {
    let b = n.as_bytes();
    n.len() == 16
        && n.ends_with(".jsonl")
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..10]
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn write_line(dir: &Path, now: &DateTime<Utc>, entry: &Entry) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let path = dir.join(format!("{}.jsonl", now.format("%Y-%m-%d")));
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?;
    let mut line = canonical(&serde_json::to_value(entry).map_err(std::io::Error::other)?);
    line.push('\n');
    // One write per line, so a crash can only cut off the last one.
    f.write_all(line.as_bytes())?;
    f.sync_data()
}

// -- RFC 8785 (JCS) -------------------------------------------------------------

/// JSON Canonicalization Scheme: object keys sorted by UTF-16 code units,
/// no whitespace, strings escaped as ECMAScript's `JSON.stringify` does.
/// Numbers are written as serde_json writes them, which matches JCS for
/// integers; entries never hold any other kind of number.
/// At most [`RECEIVED_MAX_CHARS`] characters.
fn cap_chars(t: &str) -> String {
    t.chars().take(RECEIVED_MAX_CHARS).collect()
}

pub fn canonical(v: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, v);
    out
}

fn write_value(out: &mut String, v: &Value) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => write_str(out, s),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, x);
            }
            out.push(']');
        }
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(out, k);
                out.push(':');
                write_value(out, &m[k]);
            }
            out.push('}');
        }
    }
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

mod query;
pub use query::{Found, Outcome, Query, Show, outcome, service};

#[cfg(test)]
mod tests;
