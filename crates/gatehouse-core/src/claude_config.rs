//! Claude Desktop configuration (spec section 8).
//!
//! Gatehouse can add itself to `claude_desktop_config.json`. The user sees
//! the exact change first ([`inspect`]); [`write`] then makes only that
//! change: it refuses if the file changed since, keeps every other key in
//! its place, backs the old file up next to it, and replaces it atomically.
//! It never writes over a file it can't parse.
//!
//! The same read lists other MCP servers that look like ways into Google
//! Drive, which would get round the profile (the bypass check).

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// Key under `mcpServers`.
pub const SERVER_KEY: &str = "gatehouse";
const FILE_NAME: &str = "claude_desktop_config.json";
/// Unchanged lines shown around each change.
const CONTEXT: usize = 3;

/// Where Claude Desktop keeps its config: on macOS
/// `~/Library/Application Support/Claude/claude_desktop_config.json`.
pub fn config_path() -> Option<PathBuf> {
    dirs_config().map(|d| d.join("Claude").join(FILE_NAME))
}

fn dirs_config() -> Option<PathBuf> {
    // `~/Library/Application Support` on macOS, `~/.config` on Linux.
    gatehouse_shared::paths::config_dir()
}

/// The `mcpServers.gatehouse` entry.
pub fn server_entry(sidecar: &Path) -> Value {
    json!({ "command": sidecar.to_string_lossy(), "args": ["--stdio"] })
}

/// The JSON snippet the user can paste into `claude_desktop_config.json`.
pub fn snippet(sidecar: &Path) -> String {
    let v = json!({ "mcpServers": { SERVER_KEY: server_entry(sidecar) } });
    serde_json::to_string_pretty(&v).expect("a JSON value always serialises")
}

/// What Gatehouse found in Claude's config, and what writing would change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Inspection {
    pub path: String,
    pub state: ConfigState,
    /// Why the file can't be changed, in words, when it can't.
    pub problem: Option<String>,
    /// The change, line by line. Empty when there's nothing to change.
    pub diff: Vec<DiffLine>,
    /// Hash of the file as read; [`write`] refuses if it no longer matches.
    pub fingerprint: String,
    /// Other servers that look like a way into Google Drive.
    pub bypasses: Vec<Bypass>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigState {
    /// Gatehouse is set up, pointing at this app's helper.
    UpToDate,
    /// No Gatehouse entry yet, or the file doesn't exist yet.
    NotSetUp,
    /// A Gatehouse entry that points somewhere else (an older copy).
    Outdated,
    /// Claude Desktop's folder isn't there: it hasn't been installed or run.
    NoClaude,
    /// The file can't be read or parsed, or isn't shaped as expected.
    Unusable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffLine {
    /// `+` added, `-` removed, ` ` unchanged, `…` unchanged lines left out.
    pub kind: char,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bypass {
    pub name: String,
    /// What it looks like it reaches: "drive" or "jira".
    pub service: String,
    /// Where the match was: "name", "command" or "args".
    pub matched: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WriteError {
    #[error("Claude's config changed since you reviewed it. Review the change again.")]
    Changed,
    #[error("{0}")]
    Unusable(String),
    #[error("Claude Desktop's folder isn't there. Open Claude Desktop once, then try again.")]
    NoClaude,
    #[error("Couldn't write Claude's config: {0}")]
    Io(String),
}

/// What [`write`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Written {
    /// The copy of the old file, if there was one.
    pub backup: Option<String>,
}

/// Reads the config and works out the change, without writing anything.
pub fn inspect(path: &Path, sidecar: &Path) -> Inspection {
    let read = read(path);
    let mut out = Inspection {
        path: path.to_string_lossy().into_owned(),
        state: ConfigState::NotSetUp,
        problem: None,
        diff: Vec::new(),
        fingerprint: fingerprint(read.bytes.as_deref()),
        bypasses: Vec::new(),
    };
    let doc = match plan(&read, sidecar) {
        Ok(p) => p,
        Err(WriteError::NoClaude) => {
            out.state = ConfigState::NoClaude;
            return out;
        }
        Err(e) => {
            out.state = ConfigState::Unusable;
            out.problem = Some(e.to_string());
            return out;
        }
    };
    out.bypasses = bypasses(&doc.before);
    out.state = match doc.before["mcpServers"].get(SERVER_KEY) {
        None => ConfigState::NotSetUp,
        Some(e) if *e == server_entry(sidecar) => ConfigState::UpToDate,
        Some(_) => ConfigState::Outdated,
    };
    if out.state != ConfigState::UpToDate {
        let old = read
            .bytes
            .as_deref()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        out.diff = diff(&old, &doc.after_text);
    }
    out
}

/// Makes the change [`inspect`] showed, if the file is still as it was then.
/// `stamp` names the backup (`20261204-153012`).
pub async fn write(
    path: &Path,
    sidecar: &Path,
    fingerprint_seen: &str,
    stamp: &str,
) -> Result<Written, WriteError> {
    let read = read(path);
    if fingerprint(read.bytes.as_deref()) != fingerprint_seen {
        return Err(WriteError::Changed);
    }
    let doc = plan(&read, sidecar)?;
    let backup = match &read.bytes {
        Some(bytes) => {
            let b = backup_path(path, stamp);
            crate::fsutil::write_atomic(&b, bytes)
                .await
                .map_err(|e| WriteError::Io(e.to_string()))?;
            Some(b.to_string_lossy().into_owned())
        }
        None => None,
    };
    crate::fsutil::write_atomic(path, doc.after_text.as_bytes())
        .await
        .map_err(|e| WriteError::Io(e.to_string()))?;
    Ok(Written { backup })
}

struct Read {
    /// `None` if the file doesn't exist.
    bytes: Option<Vec<u8>>,
    dir_exists: bool,
    error: Option<String>,
}

fn read(path: &Path) -> Read {
    let dir_exists = path.parent().is_some_and(Path::is_dir);
    match std::fs::read(path) {
        Ok(b) => Read {
            bytes: Some(b),
            dir_exists,
            error: None,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read {
            bytes: None,
            dir_exists,
            error: None,
        },
        Err(e) => Read {
            bytes: None,
            dir_exists,
            error: Some(e.to_string()),
        },
    }
}

struct Plan {
    before: Value,
    after_text: String,
}

/// The file as it is and as it would be. Every other key stays, in order.
fn plan(read: &Read, sidecar: &Path) -> Result<Plan, WriteError> {
    if let Some(e) = &read.error {
        return Err(WriteError::Unusable(format!(
            "Gatehouse can't read Claude's config: {e}"
        )));
    }
    let before: Value = match &read.bytes {
        None if !read.dir_exists => return Err(WriteError::NoClaude),
        None => Value::Object(Map::new()),
        Some(b) if b.iter().all(u8::is_ascii_whitespace) => Value::Object(Map::new()),
        Some(b) => serde_json::from_slice(b).map_err(|e| {
            WriteError::Unusable(format!(
                "Claude's config isn't valid JSON ({e}), so Gatehouse won't change it. Fix it \
                 or add the snippet by hand."
            ))
        })?,
    };
    let mut after = before.clone();
    let Some(root) = after.as_object_mut() else {
        return Err(WriteError::Unusable(
            "Claude's config isn't a JSON object, so Gatehouse won't change it.".into(),
        ));
    };
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(servers) = servers.as_object_mut() else {
        return Err(WriteError::Unusable(
            "mcpServers in Claude's config isn't an object, so Gatehouse won't change it.".into(),
        ));
    };
    servers.insert(SERVER_KEY.into(), server_entry(sidecar));
    let mut after_text = serde_json::to_string_pretty(&after).expect("JSON serialises");
    after_text.push('\n');
    Ok(Plan { before, after_text })
}

fn fingerprint(bytes: Option<&[u8]>) -> String {
    match bytes {
        None => "none".into(),
        Some(b) => Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect(),
    }
}

/// `claude_desktop_config.json.gatehouse-backup-<stamp>`, or with `-2`,
/// `-3`… if that's taken.
fn backup_path(path: &Path, stamp: &str) -> PathBuf {
    let base = format!(
        "{}.gatehouse-backup-{stamp}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut p = dir.join(&base);
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base}-{n}"));
        n += 1;
    }
    p
}

/// Servers other than Gatehouse whose name, command or arguments mention
/// Drive or Google (spec 8), or Jira or Atlassian (Jira handoff 7).
fn bypasses(config: &Value) -> Vec<Bypass> {
    const LOOKS: [(&str, &[&str]); 2] = [
        ("jira", &["jira", "atlassian", "rovo"]),
        ("drive", &["drive", "google"]),
    ];
    LOOKS
        .iter()
        .flat_map(|(service, words)| {
            bypasses_of(config, |s: &str| {
                let s = s.to_lowercase();
                words.iter().any(|w| s.contains(w))
            })
            .into_iter()
            .map(|(name, matched)| Bypass {
                name,
                service: (*service).to_owned(),
                matched,
            })
        })
        .collect()
}

/// The servers `looks` matches, with where it matched.
fn bypasses_of(config: &Value, looks: impl Fn(&str) -> bool + Copy) -> Vec<(String, String)> {
    let Some(servers) = config["mcpServers"].as_object() else {
        return Vec::new();
    };
    servers
        .iter()
        .filter(|(name, _)| *name != SERVER_KEY)
        .filter_map(|(name, v)| {
            let args = v["args"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).any(looks))
                .unwrap_or(false);
            let matched = if looks(name) {
                "name"
            } else if v["command"].as_str().is_some_and(looks)
                || v["url"].as_str().is_some_and(looks)
            {
                "command"
            } else if args {
                "args"
            } else {
                return None;
            };
            Some((name.clone(), matched.to_owned()))
        })
        .collect()
}

/// A line diff (longest common subsequence), with unchanged runs cut to
/// [`CONTEXT`] lines around each change.
fn diff(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut all = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            all.push((' ', a[i]));
            i += 1;
            j += 1;
        } else if i < n && (j == m || lcs[i + 1][j] >= lcs[i][j + 1]) {
            // Removals before additions, as diffs usually read.
            all.push(('-', a[i]));
            i += 1;
        } else {
            all.push(('+', b[j]));
            j += 1;
        }
    }
    // Keep unchanged lines near a change; fold the rest.
    let near = |k: usize| {
        let lo = k.saturating_sub(CONTEXT);
        let hi = (k + CONTEXT).min(all.len() - 1);
        (lo..=hi).any(|x| all[x].0 != ' ')
    };
    let mut out: Vec<DiffLine> = Vec::new();
    let mut folded = 0usize;
    for (k, (kind, text)) in all.iter().enumerate() {
        if *kind == ' ' && !near(k) {
            folded += 1;
            continue;
        }
        if folded > 0 {
            out.push(fold(folded));
            folded = 0;
        }
        out.push(DiffLine {
            kind: *kind,
            text: (*text).to_owned(),
        });
    }
    if folded > 0 {
        out.push(fold(folded));
    }
    out
}

fn fold(n: usize) -> DiffLine {
    DiffLine {
        kind: '…',
        text: format!("{n} unchanged {}", if n == 1 { "line" } else { "lines" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDECAR: &str = "/Applications/Gatehouse.app/Contents/MacOS/gatehouse-mcp";

    fn setup(content: Option<&str>) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("Claude");
        std::fs::create_dir(&claude).unwrap();
        let path = claude.join(FILE_NAME);
        if let Some(c) = content {
            std::fs::write(&path, c).unwrap();
        }
        (dir, path)
    }

    fn sidecar() -> &'static Path {
        Path::new(SIDECAR)
    }

    #[test]
    fn snippet_points_at_the_sidecar_in_stdio_mode() {
        let v: Value = serde_json::from_str(&snippet(sidecar())).unwrap();
        assert_eq!(v["mcpServers"]["gatehouse"]["command"], SIDECAR);
        assert_eq!(v["mcpServers"]["gatehouse"]["args"], json!(["--stdio"]));
    }

    #[tokio::test]
    async fn a_clean_install_gets_a_new_file() {
        let (_d, path) = setup(None);
        let i = inspect(&path, sidecar());
        assert_eq!(i.state, ConfigState::NotSetUp);
        assert!(
            i.diff
                .iter()
                .any(|l| l.kind == '+' && l.text.contains(SIDECAR))
        );
        let w = write(&path, sidecar(), &i.fingerprint, "20261204-150000")
            .await
            .unwrap();
        assert_eq!(w.backup, None);
        assert_eq!(inspect(&path, sidecar()).state, ConfigState::UpToDate);
        assert!(inspect(&path, sidecar()).diff.is_empty());
    }

    #[tokio::test]
    async fn everything_else_stays_in_its_place_and_is_backed_up() {
        let old = r#"{
  "preferences": {"zeta": 1, "alpha": 2},
  "mcpServers": {
    "notes": {"command": "/usr/local/bin/notes-mcp", "args": []}
  },
  "globalShortcut": "Cmd+Space"
}"#;
        let (_d, path) = setup(Some(old));
        let i = inspect(&path, sidecar());
        assert_eq!(i.state, ConfigState::NotSetUp);
        assert!(i.bypasses.is_empty());
        write(&path, sidecar(), &i.fingerprint, "20261204-150000")
            .await
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        // Same keys, same order, plus Gatehouse after the existing server.
        let keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["preferences", "mcpServers", "globalShortcut"]);
        let prefs: Vec<_> = v["preferences"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(prefs, ["zeta", "alpha"]);
        let servers: Vec<_> = v["mcpServers"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(servers, ["notes", "gatehouse"]);
        let backup = path.with_file_name(format!("{FILE_NAME}.gatehouse-backup-20261204-150000"));
        assert_eq!(std::fs::read_to_string(backup).unwrap(), old);
    }

    #[tokio::test]
    async fn a_change_since_the_review_is_refused() {
        let (_d, path) = setup(Some("{}"));
        let i = inspect(&path, sidecar());
        std::fs::write(&path, r#"{"mcpServers": {"x": {}}}"#).unwrap();
        assert_eq!(
            write(&path, sidecar(), &i.fingerprint, "s").await,
            Err(WriteError::Changed)
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            r#"{"mcpServers": {"x": {}}}"#
        );
    }

    #[tokio::test]
    async fn broken_files_are_never_overwritten() {
        for bad in ["{ not json", "[1, 2]", r#"{"mcpServers": []}"#] {
            let (_d, path) = setup(Some(bad));
            let i = inspect(&path, sidecar());
            assert_eq!(i.state, ConfigState::Unusable, "{bad}");
            assert!(i.problem.is_some());
            assert!(matches!(
                write(&path, sidecar(), &i.fingerprint, "s").await,
                Err(WriteError::Unusable(_))
            ));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
        }
    }

    #[tokio::test]
    async fn no_claude_folder_means_no_claude() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Claude").join(FILE_NAME);
        let i = inspect(&path, sidecar());
        assert_eq!(i.state, ConfigState::NoClaude);
        assert_eq!(
            write(&path, sidecar(), &i.fingerprint, "s").await,
            Err(WriteError::NoClaude)
        );
        assert!(!path.parent().unwrap().exists());
    }

    #[tokio::test]
    async fn an_old_entry_is_updated_and_backups_dont_collide() {
        let (_d, path) = setup(Some(
            r#"{"mcpServers": {"gatehouse": {"command": "/old/gatehouse-mcp", "args": ["--stdio"]}}}"#,
        ));
        let i = inspect(&path, sidecar());
        assert_eq!(i.state, ConfigState::Outdated);
        assert!(
            i.diff
                .iter()
                .any(|l| l.kind == '-' && l.text.contains("/old/"))
        );
        std::fs::write(
            path.with_file_name(format!("{FILE_NAME}.gatehouse-backup-s")),
            "earlier",
        )
        .unwrap();
        let w = write(&path, sidecar(), &i.fingerprint, "s").await.unwrap();
        assert!(w.backup.unwrap().ends_with(".gatehouse-backup-s-2"));
    }

    #[test]
    fn other_ways_into_drive_are_listed() {
        let v = json!({"mcpServers": {
            "gatehouse": {"command": "/x/gatehouse-mcp"},
            "gdrive": {"command": "npx", "args": ["x"]},
            "files": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-GDrive"]},
            "mail": {"command": "/opt/google-mail-mcp"},
            "remote": {"url": "https://drive.example/mcp"},
            "notes": {"command": "notes"},
            "atl": {"url": "https://mcp.atlassian.com/v1/sse"},
            "tickets": {"command": "npx", "args": ["mcp-jira"]}
        }});
        let found: Vec<(String, String, String)> = bypasses(&v)
            .into_iter()
            .map(|b| (b.name, b.service, b.matched))
            .collect();
        let f = |n: &str, s: &str, m: &str| (n.to_owned(), s.to_owned(), m.to_owned());
        assert_eq!(
            found,
            [
                f("atl", "jira", "command"),
                f("tickets", "jira", "args"),
                f("gdrive", "drive", "name"),
                f("files", "drive", "args"),
                f("mail", "drive", "command"),
                f("remote", "drive", "command"),
            ]
        );
    }

    #[test]
    fn the_diff_shows_changes_with_a_little_context() {
        let old: String = (1..=20).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 10\n", "line ten\n");
        let d = diff(&old, &new);
        let kinds: String = d.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, "…   -+   …");
        assert_eq!(d[0].text, "6 unchanged lines");
        assert_eq!(d[4].text, "line 10");
        assert_eq!(d[5].text, "line ten");
    }
}
