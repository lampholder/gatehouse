//! Search, scoped at Google's end (spec 5.5).
//!
//! Every query asks only about places the profile includes: a whole shared
//! drive, or the folders of an included folder's tree in groups of
//! [`PARENTS_PER_QUERY`]. Files included on their own are matched here,
//! without a search query. Nothing Claude gets back depends on how many
//! items outside the profile match: no examined count, and no page token
//! unless something in scope may follow. Every result still goes through
//! `resolve`; the scoped query only narrows what Google returns.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::*;
use crate::drive::PARENTS_PER_QUERY;

/// Folders walked under one root, at most.
pub(in crate::gate) const MAX_FOLDERS: usize = 2000;
/// A folder tree older than this is walked again.
const TREE_TTL: Duration = Duration::from_secs(10 * 60);
/// Drive calls one `search` call makes for results (walks not counted).
const MAX_CALLS: usize = 10;
/// Files included on their own that one search looks at.
pub(super) const MAX_FILE_ROOTS: usize = 20;

pub(in crate::gate) const BAD_TOKEN: &str =
    "[Gatehouse] The page token isn't valid any more. Run the search again.";

/// What search keeps for one session.
pub(super) struct State {
    session: String,
    /// Signs page tokens. Made when the session starts, never stored.
    key: [u8; 32],
    rules: String,
    trees: HashMap<String, Tree>,
}

#[derive(Clone)]
struct Tree {
    /// The root's shared drive, if it's in one.
    drive_id: Option<String>,
    /// The root and every folder found below it, excluded ones left out.
    folders: Vec<String>,
    complete: bool,
    built: Instant,
}

/// One sub-query of a search, in a fixed order.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sub {
    Query(SearchScope),
    /// Files included on their own, matched here.
    Files,
}

struct Plan {
    subs: Vec<Sub>,
    /// Roots whose walk stopped early: their display paths.
    incomplete: Vec<String>,
}

/// Where a sub-query is, carried in the page token.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct SubState {
    /// The Drive page token of the page being read; none for the first.
    #[serde(rename = "t", default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    /// Items of that page already taken.
    #[serde(rename = "k", default)]
    skip: usize,
    #[serde(rename = "d", default)]
    done: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Cursor {
    /// The query and mode, hashed.
    q: String,
    /// The rules and the plan, hashed.
    p: String,
    /// The sub-query to take from next.
    n: usize,
    s: Vec<SubState>,
}

/// A page Drive returned, from the item to take next.
struct Buffer {
    items: VecDeque<DriveFile>,
    next: Option<String>,
}

impl DriveService {
    pub(super) fn clear_search(&self) {
        *self.search.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// This session's signing key, and the trees built under the current
    /// rules. Starts afresh for a new session or changed rules.
    fn search_state<R>(&self, ctx: &Ctx, f: impl FnOnce(&mut State) -> R) -> R {
        let rules = fingerprint(
            &serde_json::to_value(&ctx.profile.services.drive.rules).unwrap_or_default(),
        );
        let mut guard = self.search.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = match guard.as_ref() {
            Some(s) => s.session != ctx.session,
            None => true,
        };
        if fresh {
            let mut key = [0u8; 32];
            getrandom::fill(&mut key).expect("the OS has randomness");
            *guard = Some(State {
                session: ctx.session.clone(),
                key,
                rules: rules.clone(),
                trees: HashMap::new(),
            });
        }
        let state = guard.as_mut().expect("just set");
        if state.rules != rules {
            state.rules = rules;
            state.trees.clear();
        }
        f(state)
    }

    pub(super) async fn search(&self, ctx: &Ctx, a: SearchArgs) -> Done {
        let query = a.query.trim().to_owned();
        let query_len = query.chars().count();
        let with_len = |mut d: Done| {
            d.query_len = Some(query_len);
            d
        };
        let max = a.max_results.unwrap_or(limits::SEARCH_DEFAULT);
        if query.is_empty()
            || query_len as u64 > limits::QUERY_MAX_CHARS
            || !(1..=limits::SEARCH_MAX).contains(&max)
        {
            return with_len(Done::error(
                format!(
                    "[Gatehouse] The query must be 1 to {} characters and max_results 1 to {}.",
                    limits::QUERY_MAX_CHARS,
                    limits::SEARCH_MAX
                ),
                "error",
                None,
            ));
        }
        let mode = a.mode.unwrap_or(SearchMode::Fulltext);
        let rules = &ctx.profile.services.drive.rules;
        // Nothing included: nothing to find, and no need to ask Google.
        if !rules.iter().any(|r| r.effect == Effect::Include) {
            let mut d = Done::listing(pretty(&json!({"results": [], "returned": 0})), vec![]);
            d.reason = None;
            d.counts = Some((0, 0));
            return with_len(d);
        }
        let plan = match self.plan(ctx).await {
            Ok(p) => p,
            Err(e) => return with_len(auth_done(e)),
        };
        let qhash = fingerprint(&json!([mode == SearchMode::Name, query]));
        let phash = fingerprint(&json!([
            self.search_state(ctx, |s| s.rules.clone()),
            plan.subs.iter().map(sub_key).collect::<Vec<_>>()
        ]));
        let key = self.search_state(ctx, |s| s.key);
        let (mut turn, mut states) = match a.page_token.as_deref() {
            None => (0, vec![SubState::default(); plan.subs.len()]),
            Some(t) => match open_token(&key, t) {
                Some(c) if c.q == qhash && c.p == phash && c.s.len() == plan.subs.len() => {
                    (c.n % plan.subs.len().max(1), c.s)
                }
                _ => return with_len(Done::error(BAD_TOKEN, "error", None)),
            },
        };

        let sq = |scope: &SearchScope| SearchQuery {
            text: query.clone(),
            mode,
            scope: scope.clone(),
            page_size: max,
        };
        let n = plan.subs.len();
        let mut buffers: Vec<Option<Buffer>> = (0..n).map(|_| None).collect();
        let mut calls = 0usize;
        let mut results: Vec<Value> = Vec::new();
        let mut ids: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut examined = 0u32;
        let mut file_roots_left_out = 0usize;
        let cover = Coverage::new(&plan.subs);

        while (results.len() as u32) < max && states.iter().any(|s| !s.done) {
            let i = turn;
            if states[i].done {
                turn = (turn + 1) % n;
                continue;
            }
            // Make sure there's something to take from sub-query i.
            let empty = buffers[i].as_ref().is_none_or(|b| b.items.is_empty());
            if empty {
                if let Some(b) = &buffers[i] {
                    match b.next.clone() {
                        Some(t) => {
                            states[i] = SubState {
                                token: Some(t),
                                ..Default::default()
                            }
                        }
                        None => {
                            states[i].done = true;
                            continue;
                        }
                    }
                }
                if calls >= MAX_CALLS {
                    break;
                }
                calls += 1;
                let page = match &plan.subs[i] {
                    Sub::Query(scope) => self
                        .resolver
                        .api()
                        .search(&sq(scope), states[i].token.as_deref())
                        .await
                        .map(|p| (p.files, p.next_page_token)),
                    Sub::Files => match self.match_files(rules, &query, mode, &cover).await {
                        Ok((files, left_out)) => {
                            file_roots_left_out = left_out;
                            Ok((files, None))
                        }
                        Err(e) => Err(e),
                    },
                };
                let (files, next) = match page {
                    Ok(p) => p,
                    Err(e) => return with_len(drive_done(e)),
                };
                buffers[i] = Some(Buffer {
                    items: files.into_iter().skip(states[i].skip).collect(),
                    next,
                });
                continue;
            }
            let f = buffers[i]
                .as_mut()
                .and_then(|b| b.items.pop_front())
                .expect("not empty");
            states[i].skip += 1;
            turn = (turn + 1) % n;
            // An earlier sub-query returns this one; take it from there.
            if cover.earlier(i, &f) {
                continue;
            }
            examined += 1;
            match self.resolver.resolve_meta(rules, f.clone()).await {
                Ok(Outcome::Allowed { file, .. }) => {
                    if seen.insert(file.id.clone()) {
                        ids.push(file.id.clone());
                        results.push(item_json(&file));
                    }
                }
                Ok(Outcome::ShortcutOutside(_)) => {
                    if seen.insert(f.id.clone()) {
                        ids.push(f.id.clone());
                        results.push(unresolvable_json(&f));
                    }
                }
                Ok(Outcome::Denied(_)) => {}
                Err(e) => return with_len(auth_done(e)),
            }
        }
        // A sub-query whose last page is used up is done; one with another
        // page moves on to it.
        for (s, b) in states.iter_mut().zip(&buffers) {
            if let Some(b) = b
                && b.items.is_empty()
            {
                match &b.next {
                    Some(t) => {
                        *s = SubState {
                            token: Some(t.clone()),
                            ..Default::default()
                        }
                    }
                    None => s.done = true,
                }
            }
        }

        let returned = results.len() as u32;
        let mut out = json!({ "results": results, "returned": returned });
        if states.iter().any(|s| !s.done) {
            let c = Cursor {
                q: qhash,
                p: phash,
                n: turn,
                s: states,
            };
            out["next_page_token"] = json!(seal_token(&key, &c));
        }
        let mut notes: Vec<String> = plan
            .incomplete
            .iter()
            .map(|p| {
                format!(
                    "The search may be incomplete under {p}: it has more folders than Gatehouse \
                     searches. Use list_folder there."
                )
            })
            .collect();
        if file_roots_left_out > 0 {
            notes.push(format!(
                "{file_roots_left_out} files included on their own weren't searched. Read them \
                 directly if they might match."
            ));
        }
        if !notes.is_empty() {
            out["notes"] = json!(notes);
        }
        let mut d = Done::listing(pretty(&out), ids);
        d.decision = if returned < examined {
            "filtered"
        } else {
            "allow"
        };
        d.reason = None;
        d.counts = Some((examined, returned));
        with_len(d)
    }

    /// The sub-queries for the profile, in order: whole shared drives, then
    /// folder trees in groups, then files included on their own.
    async fn plan(&self, ctx: &Ctx) -> Result<Plan, AuthError> {
        let rules = &ctx.profile.services.drive.rules;
        let includes = || rules.iter().filter(|r| r.effect == Effect::Include);
        let drives: Vec<String> = includes()
            .filter(|r| r.target_kind == TargetKind::Drive)
            .map(|r| r.target_id.clone())
            .collect();
        let mut subs: Vec<Sub> = drives
            .iter()
            .map(|d| Sub::Query(SearchScope::Drive(d.clone())))
            .collect();
        let mut walked: Vec<String> = Vec::new();
        let mut in_walked: HashSet<String> = HashSet::new();
        let mut incomplete = Vec::new();
        for r in includes().filter(|r| r.target_kind == TargetKind::Folder) {
            // Inside another root's tree, with no exclude between: covered.
            if in_walked.contains(&r.target_id) {
                continue;
            }
            let Some(tree) = self.tree(ctx, r).await? else {
                continue;
            };
            if tree.drive_id.as_ref().is_some_and(|d| drives.contains(d)) {
                continue;
            }
            if !tree.complete {
                incomplete.push(r.display_path.clone());
            }
            for f in tree.folders {
                if in_walked.insert(f.clone()) {
                    walked.push(f);
                }
            }
        }
        subs.extend(
            walked
                .chunks(PARENTS_PER_QUERY)
                .map(|c| Sub::Query(SearchScope::Parents(c.to_vec()))),
        );
        if includes().any(|r| r.target_kind == TargetKind::File) {
            subs.push(Sub::Files);
        }
        Ok(Plan { subs, incomplete })
    }

    /// The folder tree under an include rule's folder: from this session's
    /// cache, or walked now. `None` if the folder is gone or unreadable.
    async fn tree(&self, ctx: &Ctx, rule: &Rule) -> Result<Option<Tree>, AuthError> {
        let cached = self.search_state(ctx, |s| s.trees.get(&rule.target_id).cloned());
        if let Some(t) = cached.filter(|t| t.built.elapsed() < TREE_TTL) {
            return Ok(Some(t));
        }
        let api = self.resolver.api();
        let root = match api.get_file(&rule.target_id).await {
            Ok(f) if !f.trashed => f,
            Ok(_) => return Ok(None),
            Err(DriveError::Auth(e)) => return Err(e),
            Err(_) => return Ok(None),
        };
        let excluded = exclusions(&ctx.profile.services.drive.rules);
        let mut folders = vec![root.id.clone()];
        let mut seen: HashSet<String> = HashSet::from([root.id.clone()]);
        let mut level = vec![root.id.clone()];
        let mut complete = true;
        'walk: while !level.is_empty() {
            let mut next = Vec::new();
            for group in level.chunks(PARENTS_PER_QUERY) {
                let mut token: Option<String> = None;
                loop {
                    let page = match api.subfolders(group, token.as_deref()).await {
                        Ok(p) => p,
                        Err(DriveError::Auth(e)) => return Err(e),
                        // Fewer results, never a wider query.
                        Err(_) => {
                            complete = false;
                            break 'walk;
                        }
                    };
                    for f in page.files {
                        if f.trashed
                            || excluded.contains(f.id.as_str())
                            || !seen.insert(f.id.clone())
                        {
                            continue;
                        }
                        if folders.len() >= MAX_FOLDERS {
                            complete = false;
                            break 'walk;
                        }
                        folders.push(f.id.clone());
                        next.push(f.id);
                    }
                    match page.next_page_token {
                        Some(t) => token = Some(t),
                        None => break,
                    }
                }
            }
            level = next;
        }
        let tree = Tree {
            drive_id: root.drive_id,
            folders,
            complete,
            built: Instant::now(),
        };
        self.search_state(ctx, |s| {
            s.trees.insert(rule.target_id.clone(), tree.clone())
        });
        Ok(Some(tree))
    }

    /// Files included on their own that no query covers, matched by name
    /// (and content, for full text) here. Also returns how many were left
    /// out over [`MAX_FILE_ROOTS`].
    async fn match_files(
        &self,
        rules: &[Rule],
        query: &str,
        mode: SearchMode,
        cover: &Coverage,
    ) -> Result<(Vec<DriveFile>, usize), DriveError> {
        let files: Vec<&Rule> = rules
            .iter()
            .filter(|r| r.effect == Effect::Include && r.target_kind == TargetKind::File)
            .collect();
        let left_out = files.len().saturating_sub(MAX_FILE_ROOTS);
        let needle = query.to_lowercase();
        let mut out = Vec::new();
        for r in files.into_iter().take(MAX_FILE_ROOTS) {
            let f = match self.resolver.api().get_file(&r.target_id).await {
                Ok(f) => f,
                Err(DriveError::Auth(e)) => return Err(DriveError::Auth(e)),
                Err(_) => continue,
            };
            if f.trashed || cover.any(&f) {
                continue;
            }
            let hit = f.name.to_lowercase().contains(&needle)
                || (mode == SearchMode::Fulltext
                    && match self.content(&f).await {
                        Ok(Some((text, _))) => text.to_lowercase().contains(&needle),
                        Ok(None) => false,
                        Err(DriveError::Auth(e)) => return Err(DriveError::Auth(e)),
                        Err(_) => false,
                    });
            if hit {
                out.push(f);
            }
        }
        Ok((out, left_out))
    }
}

/// Which sub-query returns an item, so a later one can skip it: a file in
/// two places, or a folder root inside an included drive.
struct Coverage {
    drives: HashMap<String, usize>,
    folders: HashMap<String, usize>,
}

impl Coverage {
    fn new(subs: &[Sub]) -> Self {
        let mut c = Self {
            drives: HashMap::new(),
            folders: HashMap::new(),
        };
        for (i, s) in subs.iter().enumerate() {
            match s {
                Sub::Query(SearchScope::Drive(d)) => {
                    c.drives.entry(d.clone()).or_insert(i);
                }
                Sub::Query(SearchScope::Parents(ps)) => {
                    for p in ps {
                        c.folders.entry(p.clone()).or_insert(i);
                    }
                }
                Sub::Files => {}
            }
        }
        c
    }

    /// The first sub-query that would return `f`.
    fn first(&self, f: &DriveFile) -> Option<usize> {
        let by_drive = f.drive_id.as_ref().and_then(|d| self.drives.get(d));
        let by_parent = f.parents.iter().filter_map(|p| self.folders.get(p)).min();
        by_drive.into_iter().chain(by_parent).min().copied()
    }

    fn earlier(&self, i: usize, f: &DriveFile) -> bool {
        self.first(f).is_some_and(|j| j < i)
    }

    fn any(&self, f: &DriveFile) -> bool {
        self.first(f).is_some()
    }
}

fn sub_key(s: &Sub) -> String {
    match s {
        Sub::Query(SearchScope::Drive(d)) => format!("d:{d}"),
        Sub::Query(SearchScope::Parents(ps)) => format!("p:{}", ps.join(",")),
        Sub::Files => "files".into(),
    }
}

fn fingerprint(v: &Value) -> String {
    let d = Sha256::digest(crate::audit::canonical(v).as_bytes());
    d[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// HMAC-SHA256 (RFC 2104).
fn hmac(key: &[u8; 32], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    k[..32].copy_from_slice(key);
    let pad = |x: u8| k.iter().map(|b| b ^ x).collect::<Vec<u8>>();
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(msg)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

fn seal_token(key: &[u8; 32], c: &Cursor) -> String {
    let body = serde_json::to_vec(c).expect("JSON serialises");
    let tag = hmac(key, &body);
    format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(&body),
        URL_SAFE_NO_PAD.encode(tag)
    )
}

fn open_token(key: &[u8; 32], token: &str) -> Option<Cursor> {
    let (body, tag) = token.split_once('.')?;
    let body = URL_SAFE_NO_PAD.decode(body).ok()?;
    let tag = URL_SAFE_NO_PAD.decode(tag).ok()?;
    let want = hmac(key, &body);
    // Constant time, so the tag can't be guessed a byte at a time.
    if tag.len() != want.len() || tag.iter().zip(want).fold(0u8, |a, (x, y)| a | (x ^ y)) != 0 {
        return None;
    }
    serde_json::from_slice(&body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_a_known_value() {
        // From Python: hmac.new(b"\x0b" * 32, b"Hi There", sha256).
        let key = [0x0bu8; 32];
        let tag = hmac(&key, b"Hi There");
        let hex: String = tag.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "198a607eb44bfbc69903a0f1cf2bbdc5ba0aa3f3d9ae3c1c7a3b1696a0b68cf7"
        );
    }

    #[test]
    fn tokens_open_only_with_their_key_and_untouched() {
        let key = [7u8; 32];
        let c = Cursor {
            q: "q".into(),
            p: "p".into(),
            n: 1,
            s: vec![SubState {
                token: Some("drive-token".into()),
                skip: 3,
                done: false,
            }],
        };
        let t = seal_token(&key, &c);
        let back = open_token(&key, &t).unwrap();
        assert_eq!((back.n, back.s[0].skip), (1, 3));
        assert!(open_token(&[8u8; 32], &t).is_none());
        // Change the body and keep the tag.
        let (body, tag) = t.split_once('.').unwrap();
        let mut raw = URL_SAFE_NO_PAD.decode(body).unwrap();
        let s = String::from_utf8(raw.clone())
            .unwrap()
            .replace("drive-token", "other-token");
        raw = s.into_bytes();
        let forged = format!("{}.{tag}", URL_SAFE_NO_PAD.encode(raw));
        assert!(open_token(&key, &forged).is_none());
        assert!(open_token(&key, "made-up").is_none());
        assert!(open_token(&key, "a.b").is_none());
    }
}
