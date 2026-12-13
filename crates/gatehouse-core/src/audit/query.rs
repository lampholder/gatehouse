//! Reading the log for the Activity screen (Activity handoff 3 and 5): each
//! call's result, the filters, and the CSV of a view.
//!
//! Lines that don't parse are skipped here; checking the chain is
//! [`AuditLog::verify`]'s job.

use std::collections::VecDeque;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use gatehouse_shared::tools::names;
use serde::{Deserialize, Serialize};

use super::{Activity, AuditLog, Entry, KEEP_RECENT, log_files};

/// What became of a call. Only tool calls have one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// A read went through unchanged.
    Allowed,
    /// A write went through.
    Changed,
    /// It went through, but Gatehouse removed part of the answer.
    Filtered,
    /// Gatehouse refused it (or held it, waiting for the user's Allow).
    Blocked,
}

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Outcome::Allowed => "allowed",
            Outcome::Changed => "changed",
            Outcome::Filtered => "filtered",
            Outcome::Blocked => "blocked",
        }
    }
}

/// The Show control.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    #[default]
    All,
    Allowed,
    Changes,
    /// Blocked or filtered: Gatehouse stepping in.
    Blocked,
    /// Markers only (sessions, saves, the app starting and quitting).
    Sessions,
}

/// The Activity screen's filters. They combine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Query {
    pub profile_id: Option<String>,
    /// `drive` or `jira`.
    pub service: Option<String>,
    #[serde(default)]
    pub show: Show,
    /// Only entries from this time on (ms since the epoch): "this session
    /// only", from the live card.
    #[serde(default)]
    pub since_ms: Option<i64>,
}

/// A call's result; `None` for anything that isn't a call.
pub fn outcome(e: &Entry) -> Option<Outcome> {
    if e.event != "tool_call" {
        return None;
    }
    let tool = e.tool.as_deref().unwrap_or_default();
    let tool = names::renamed(tool).unwrap_or(tool);
    let hidden = e
        .counts
        .as_ref()
        .and_then(|c| c.get("hidden"))
        .is_some_and(|n| *n > 0);
    Some(match e.decision.as_deref() {
        Some("allow") if names::is_write(tool) => Outcome::Changed,
        Some("allow") if hidden => Outcome::Filtered,
        Some("allow") => Outcome::Allowed,
        Some("filtered") => Outcome::Filtered,
        _ => Outcome::Blocked,
    })
}

/// The service a call went to. Entries before 0.8.0 don't say, so it's
/// worked out from the tool: every tool then was Drive's or Jira's.
pub fn service(e: &Entry) -> Option<&str> {
    if e.event != "tool_call" {
        return None;
    }
    if let Some(s) = e.service.as_deref() {
        return Some(s);
    }
    match e.tool.as_deref() {
        None | Some(names::GATEHOUSE_STATUS) => None,
        Some(t) if t.starts_with("jira_") => Some("jira"),
        Some(_) => Some("drive"),
    }
}

impl Query {
    /// Whether `e` is shown (Activity handoff 3.5).
    pub fn matches(&self, e: &Entry) -> bool {
        let call = e.event == "tool_call";
        if let Some(since) = self.since_ms {
            let at = chrono::DateTime::parse_from_rfc3339(&e.ts).map(|t| t.timestamp_millis());
            if at.is_ok_and(|t| t < since) {
                return false;
            }
        }
        // A profile chosen: its calls and its markers. The app's own
        // markers ("Gatehouse started") only under All profiles.
        if let Some(p) = &self.profile_id
            && e.profile_id.as_deref() != Some(p.as_str())
        {
            return false;
        }
        if !call {
            // Markers give calls their context, whatever the service.
            return matches!(self.show, Show::All | Show::Sessions);
        }
        if self.show == Show::Sessions {
            return false;
        }
        if let Some(s) = &self.service
            && service(e) != Some(s.as_str())
        {
            return false;
        }
        let o = outcome(e);
        match self.show {
            Show::All => true,
            Show::Allowed => o == Some(Outcome::Allowed),
            Show::Changes => o == Some(Outcome::Changed),
            Show::Blocked => matches!(o, Some(Outcome::Blocked | Outcome::Filtered)),
            Show::Sessions => false,
        }
    }
}

/// The latest entries a [`Query`] matches, and how many it matches in all.
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    /// Newest first, at most [`KEEP_RECENT`].
    pub entries: Vec<Activity>,
    pub total: u64,
}

impl AuditLog {
    /// Every entry `q` matches, oldest first, with `keep` deciding what to
    /// hold on to; returns how many matched.
    fn scan(&self, pick: impl Fn(&Entry) -> bool, mut keep: impl FnMut(Entry)) -> u64 {
        let (dir, recent) = {
            let i = self.lock();
            (i.dir.clone(), i.recent.clone())
        };
        let mut total = 0;
        let Some(dir) = dir else {
            for a in recent.iter().filter(|a| pick(&a.entry)) {
                total += 1;
                keep(a.entry.clone());
            }
            return total;
        };
        for path in log_files(&dir).unwrap_or_default() {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for line in text.lines() {
                let Ok(e) = serde_json::from_str::<Entry>(line) else {
                    continue;
                };
                if pick(&e) {
                    total += 1;
                    keep(e);
                }
            }
        }
        total
    }

    /// The latest [`KEEP_RECENT`] entries `q` matches, newest first, read
    /// from the files so a filter reaches back past the latest overall.
    /// One still in memory keeps what only memory holds.
    pub fn query(&self, q: &Query) -> Found {
        let mut found: VecDeque<Entry> = VecDeque::new();
        let total = self.scan(
            |e| q.matches(e),
            |e| {
                found.push_back(e);
                if found.len() > KEEP_RECENT {
                    found.pop_front();
                }
            },
        );
        let recent = self.lock().recent.clone();
        let entries = found
            .into_iter()
            .rev()
            .map(|entry| {
                recent
                    .iter()
                    .find(|a| a.entry.hash == entry.hash)
                    .cloned()
                    .unwrap_or_else(|| Activity::bare(entry))
            })
            .collect();
        Found { entries, total }
    }

    /// The entry numbered `seq`, if a line with it can be read: for "Log
    /// broken at entry N", which may be older than any shown.
    pub fn entry(&self, seq: u64) -> Option<Activity> {
        let mut found = None;
        self.scan(|e| e.seq == seq, |e| found = Some(e));
        let entry = found?;
        let recent = self.lock().recent.clone();
        Some(
            recent
                .iter()
                .find(|a| a.entry.hash == entry.hash)
                .cloned()
                .unwrap_or_else(|| Activity::bare(entry)),
        )
    }

    /// Writes every entry `q` matches, oldest first, to `to` as CSV (0600):
    /// a report, which can't be checked against the chain on its own.
    /// Returns how many rows.
    pub fn export_csv(&self, q: &Query, to: &Path) -> std::io::Result<u64> {
        let mut rows: Vec<Entry> = Vec::new();
        let total = self.scan(|e| q.matches(e), |e| rows.push(e));
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(to)?;
        let mut text = String::from(
            "time,profile,profile_version,service,event,target,result,reason,entry,hash\n",
        );
        for e in &rows {
            let time = chrono::DateTime::parse_from_rfc3339(&e.ts)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
                })
                .unwrap_or_else(|_| e.ts.clone());
            let target = e
                .target_name
                .clone()
                .unwrap_or_else(|| e.file_ids.join(" "));
            let fields = [
                time,
                e.profile_name.clone().unwrap_or_default(),
                e.profile_version.map(|v| v.to_string()).unwrap_or_default(),
                service(e).unwrap_or_default().to_owned(),
                e.tool.clone().unwrap_or_else(|| e.event.clone()),
                target,
                outcome(e).map(Outcome::word).unwrap_or_default().to_owned(),
                e.reason.clone().unwrap_or_default(),
                e.seq.to_string(),
                e.hash.clone(),
            ];
            let line: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
            text.push_str(&line.join(","));
            text.push('\n');
        }
        out.write_all(text.as_bytes())?;
        out.sync_all()?;
        Ok(total)
    }
}

/// One CSV field, quoted when it needs to be. A field a spreadsheet would
/// read as a formula (a file name starting with `=`, say) gets a leading
/// `'`, so opening the report can't run anything.
fn csv_field(f: &str) -> String {
    let f = if f.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{f}")
    } else {
        f.to_owned()
    };
    if f.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", f.replace('"', "\"\""))
    } else {
        f
    }
}
