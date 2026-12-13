use std::os::unix::fs::PermissionsExt;

use chrono::{Duration, TimeZone};

use super::*;

fn at(day: u32, h: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, h, 0, 0).unwrap()
}

/// A clock tests can move.
fn clock(start: DateTime<Utc>) -> (Arc<Mutex<DateTime<Utc>>>, Clock) {
    let cell = Arc::new(Mutex::new(start));
    let c = cell.clone();
    (cell, Arc::new(move || *c.lock().unwrap()))
}

fn open(dir: &Path, start: DateTime<Utc>) -> (Core, Arc<Mutex<DateTime<Utc>>>, AuditLog) {
    let core = Core::new();
    let (cell, c) = clock(start);
    let log = AuditLog::open(core.clone(), Some(dir), c);
    (core, cell, log)
}

fn call(decision: &str, reason: &str) -> Entry {
    Entry {
        tool: Some("read_file".into()),
        decision: Some(decision.into()),
        reason: Some(reason.into()),
        file_ids: vec!["f1".into()],
        ..Entry::event("tool_call")
    }
}

fn lines(dir: &Path) -> Vec<(PathBuf, String)> {
    log_files(&dir.join(DIR_NAME))
        .unwrap()
        .into_iter()
        .flat_map(|p| {
            std::fs::read_to_string(&p)
                .unwrap()
                .lines()
                .map(|l| (p.clone(), l.to_owned()))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn hash_matches_an_independent_implementation() {
    // Worked out separately with Python's json (sorted keys, no spaces) and
    // hashlib, so this checks the spec's formula, not just itself.
    let e = Entry {
        seq: 1,
        ts: "2026-12-01T14:27:40Z".into(),
        tool: Some("read_file".into()),
        profile_id: Some("p_1".into()),
        profile_name: Some("Product \"research\"\n".into()),
        profile_version: Some(3),
        decision: Some("deny".into()),
        reason: Some("excluded_by_rule".into()),
        rule_id: Some("r_1".into()),
        file_ids: vec!["1aF3".into()],
        prev: GENESIS.into(),
        ..Entry::event("tool_call")
    };
    assert_eq!(
        hash_entry(&e),
        "5df7acf6c37d7894dd9879425538117b6bd05bd2f665a443d87bf402989869a5"
    );
}

#[test]
fn lines_from_before_service_and_project_ids_still_verify() {
    // The same entry as written by 0.7, without `service` or
    // `project_ids`: lines are hashed as read, so it keeps its hash.
    let mut v = serde_json::json!({
        "seq": 1, "ts": "2026-12-01T14:27:40Z", "event": "tool_call",
        "tool": "read_file", "profile_id": "p_1",
        "profile_name": "Product \"research\"\n", "profile_version": 3,
        "decision": "deny", "reason": "excluded_by_rule", "rule_id": "r_1",
        "file_ids": ["1aF3"], "counts": null, "query_len": null,
        "detail": null, "prev": GENESIS,
    });
    assert_eq!(
        hash_value(&mut v).as_deref(),
        Some("69dd04e3ed944afbf69658f9ee87e62a57ce50431684dd8c1ad6cd744bd29044")
    );
    // And it still reads.
    v["hash"] = "69dd04e3ed944afbf69658f9ee87e62a57ce50431684dd8c1ad6cd744bd29044".into();
    let e: Entry = serde_json::from_value(v).unwrap();
    assert_eq!((e.service, e.project_ids), (None, vec![]));
}

#[test]
fn canonical_json_follows_jcs() {
    let v: Value = serde_json::from_str(
        r#"{"b":[1,{"z":null,"a":true}],"a":"x\u0001\t\"\\/é€😀","€":1,"😀":2,"ﬀ":3}"#,
    )
    .unwrap();
    // Keys by UTF-16 code units: "😀" (D83D…) sorts before "ﬀ" (FB00).
    assert_eq!(
        canonical(&v),
        r#"{"a":"x\u0001\t\"\\/é€😀","b":[1,{"a":true,"z":null}],"€":1,"😀":2,"ﬀ":3}"#
    );
}

#[test]
fn entries_chain_and_files_are_private() {
    let dir = tempfile::tempdir().unwrap();
    let (core, _, log) = open(dir.path(), at(1, 10));
    let a = log.append(Entry::event("app_start")).unwrap();
    let b = log.append(call("deny", "no_matching_rule")).unwrap();
    assert_eq!((a.seq, b.seq), (1, 2));
    assert_eq!(a.prev, GENESIS);
    assert_eq!(b.prev, a.hash);
    assert_eq!(a.ts, "2026-12-01T10:00:00Z");

    let l = lines(dir.path());
    assert_eq!(l.len(), 2);
    let first: Entry = serde_json::from_str(&l[0].1).unwrap();
    assert_eq!(first, a);
    // Every key is written, null or not.
    assert!(l[0].1.contains(r#""rule_id":null"#));
    assert_eq!(
        std::fs::metadata(&l[0].0).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(dir.path().join(DIR_NAME))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let view = core.snapshot().audit.unwrap();
    assert!(view.intact);
    assert_eq!(view.entries, 2);
}

#[test]
fn the_chain_continues_across_days_and_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let (_, t, log) = open(dir.path(), at(1, 23));
    log.append(Entry::event("app_start")).unwrap();
    *t.lock().unwrap() = at(2, 1);
    let b = log.append(Entry::event("app_quit")).unwrap();
    drop(log);
    let names: Vec<_> = lines(dir.path())
        .iter()
        .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["2026-12-01.jsonl", "2026-12-02.jsonl"]);

    let (core, _, log) = open(dir.path(), at(2, 9));
    let c = log.append(Entry::event("app_start")).unwrap();
    assert_eq!(c.seq, 3);
    assert_eq!(c.prev, b.hash);
    assert!(core.snapshot().audit.unwrap().intact);
    // The Activity screen gets the history back, without the memory-only
    // parts.
    let recent = log.recent();
    assert_eq!(recent.len(), 3);
    assert_eq!(recent[0].entry.event, "app_start");
    assert_eq!(recent[1].entry, b);
}

/// Opens a log with three entries, lets `tamper` change the lines, and
/// returns what a fresh start makes of it.
fn tampered(tamper: impl FnOnce(&mut Vec<String>)) -> (AuditView, Vec<Activity>) {
    let dir = tempfile::tempdir().unwrap();
    let (_, _, log) = open(dir.path(), at(1, 10));
    log.append(call("allow", "rule_include")).unwrap();
    log.append(call("deny", "excluded_by_rule")).unwrap();
    log.append(call("allow", "rule_include")).unwrap();
    drop(log);
    let path = dir.path().join(DIR_NAME).join("2026-12-01.jsonl");
    let mut l: Vec<String> = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    tamper(&mut l);
    std::fs::write(&path, l.join("\n") + "\n").unwrap();
    let (core, _, log) = open(dir.path(), at(1, 11));
    (core.snapshot().audit.unwrap(), log.recent())
}

#[test]
fn an_untouched_log_verifies() {
    let (v, _) = tampered(|_| {});
    assert!(v.intact, "{:?}", v.problem);
}

#[test]
fn tampering_is_caught() {
    type Tamper = Box<dyn FnOnce(&mut Vec<String>)>;
    let cases: Vec<(&str, Tamper, &str)> = vec![
        (
            "changed decision",
            Box::new(|l| l[1] = l[1].replace(r#""deny""#, r#""allow""#)),
            "line 2 has been changed",
        ),
        (
            "deleted line",
            Box::new(|l| {
                l.remove(1);
            }),
            "line 2 is entry 3, expected 2",
        ),
        (
            "reordered",
            Box::new(|l| l.swap(0, 1)),
            "line 1 is entry 2, expected 1",
        ),
        (
            "rehashed but unlinked",
            Box::new(|l| {
                let mut e: Entry = serde_json::from_str(&l[1]).unwrap();
                e.decision = Some("allow".into());
                e.prev = GENESIS.into();
                e.hash = hash_entry(&e);
                l[1] = serde_json::to_string(&e).unwrap();
            }),
            "line 2 doesn't follow on",
        ),
        (
            "extra key",
            Box::new(|l| l[0] = l[0].replacen('{', r#"{"note":"hi","#, 1)),
            "line 1 has been changed",
        ),
        (
            "garbage",
            Box::new(|l| l[2] = "{oops".into()),
            "line 3 isn't a valid entry",
        ),
    ];
    for (name, f, want) in cases {
        let (v, recent) = tampered(f);
        assert!(!v.intact, "{name}");
        let p = v.problem.unwrap();
        assert!(p.contains(want), "{name}: {p}");
        // ...and the break is logged, once.
        let logged: Vec<_> = recent
            .iter()
            .filter(|a| a.entry.event == "audit_chain_broken")
            .collect();
        assert_eq!(logged.len(), 1, "{name}");
        assert_eq!(logged[0].entry.detail.as_deref(), Some(p.as_str()));
    }
}

#[test]
fn verify_on_demand_sees_later_damage() {
    let dir = tempfile::tempdir().unwrap();
    let (core, _, log) = open(dir.path(), at(1, 10));
    log.append(call("allow", "rule_include")).unwrap();
    assert!(log.verify().intact);
    let path = dir.path().join(DIR_NAME).join("2026-12-01.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("f1", "f2")).unwrap();
    let v = log.verify();
    assert!(!v.intact);
    assert!(!core.snapshot().audit.unwrap().intact);
    log.verify();
    let breaks = log
        .recent()
        .iter()
        .filter(|a| a.entry.event == "audit_chain_broken")
        .count();
    assert_eq!(breaks, 1);
}

#[test]
fn titles_go_on_disk_and_content_stays_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let (_, _, log) = open(dir.path(), at(1, 10));
    let long = "x".repeat(RECEIVED_MAX_CHARS + 5);
    log.append_with(
        Entry {
            query_len: Some(12),
            target_name: Some("Secret plan".into()),
            ..call("allow", "rule_include")
        },
        Extras {
            query: Some("pricing 2027".into()),
            received: Some(long),
            sent: None,
        },
    )
    .unwrap();
    let a = &log.recent()[0];
    assert_eq!(a.query.as_deref(), Some("pricing 2027"));
    assert_eq!(a.received.as_ref().unwrap().len(), RECEIVED_MAX_CHARS);
    assert!(a.received_truncated);
    let on_disk =
        std::fs::read_to_string(dir.path().join(DIR_NAME).join("2026-12-01.jsonl")).unwrap();
    assert!(on_disk.contains(r#""target_name":"Secret plan""#));
    assert!(!on_disk.contains("pricing"));
    assert!(!on_disk.contains("xxxx"));
    assert!(on_disk.contains(r#""query_len":12"#));
}

#[test]
fn a_filter_reaches_back_past_the_latest() {
    let dir = tempfile::tempdir().unwrap();
    let (_, t, log) = open(dir.path(), at(1, 10));
    let mine = |n: u32| {
        Entry::event("session_start")
            .profile("p1", "Research")
            .version(n)
    };
    log.append(mine(1)).unwrap();
    // Push it out of the latest entries, across a day.
    for _ in 0..KEEP_RECENT {
        log.append(Entry::event("app_start")).unwrap();
    }
    *t.lock().unwrap() = at(2, 9);
    log.append(Entry::event("session_start").profile("p2", "Other"))
        .unwrap();
    log.append_with(
        Entry {
            profile_id: Some("p1".into()),
            ..call("allow", "rule_include")
        },
        Extras {
            query: Some("plans".into()),
            ..Extras::default()
        },
    )
    .unwrap();
    let p1 = |log: &AuditLog| {
        log.query(&Query {
            profile_id: Some("p1".into()),
            ..Query::default()
        })
    };
    let found = p1(&log);
    assert_eq!(found.total, 2);
    assert_eq!(
        found
            .entries
            .iter()
            .map(|a| a.entry.event.as_str())
            .collect::<Vec<_>>(),
        ["tool_call", "session_start"]
    );
    // Still in memory: details kept.
    assert_eq!(found.entries[0].query.as_deref(), Some("plans"));
    assert_eq!(found.entries[1].entry.profile_version, Some(1));
    // All profiles: the latest 500, out of everything.
    let all = log.query(&Query::default());
    assert_eq!(all.entries.len(), KEEP_RECENT);
    assert_eq!(all.total, KEEP_RECENT as u64 + 3);
    // After a restart, the same entries, without what only memory held.
    drop(log);
    let (_, _, log) = open(dir.path(), at(2, 10));
    let again = p1(&log);
    assert_eq!(again.entries.len(), 2);
    assert_eq!(again.entries[0].query, None);
}

#[test]
fn filters_combine_as_the_handoff_says() {
    let dir = tempfile::tempdir().unwrap();
    let (_, _, log) = open(dir.path(), at(1, 10));
    let jira = |tool: &str, decision: &str| Entry {
        tool: Some(tool.into()),
        service: Some("jira".into()),
        decision: Some(decision.into()),
        profile_id: Some("p1".into()),
        ..Entry::event("tool_call")
    };
    let entries = [
        Entry::event("app_start"),
        Entry::event("session_start").profile("p1", "Research"),
        jira("jira_get_issue", "allow"),
        jira("jira_get_issue", "deny"),
        jira("jira_add_comment", "allow"),
        Entry {
            counts: Some(BTreeMap::from([
                ("returned".into(), 6),
                ("hidden".into(), 3),
            ])),
            ..jira("jira_search", "allow")
        },
        // Before services were logged: a Drive read, by its old name.
        Entry {
            tool: Some("read_file".into()),
            decision: Some("deny".into()),
            profile_id: Some("p1".into()),
            ..Entry::event("tool_call")
        },
        Entry {
            tool: Some("drive_edit_doc".into()),
            decision: Some("pending".into()),
            profile_id: Some("p2".into()),
            ..Entry::event("tool_call")
        },
        Entry::event("session_end").profile("p1", "Research"),
    ];
    for e in entries {
        log.append(e).unwrap();
    }
    let seqs = |profile: Option<&str>, service: Option<&str>, show: Show| {
        log.query(&Query {
            profile_id: profile.map(Into::into),
            service: service.map(Into::into),
            show,
            since_ms: None,
        })
        .entries
        .iter()
        .rev()
        .map(|a| a.entry.seq)
        .collect::<Vec<_>>()
    };
    let outcomes: Vec<_> = log
        .query(&Query::default())
        .entries
        .iter()
        .rev()
        .map(|a| outcome(&a.entry))
        .collect();
    use Outcome::*;
    assert_eq!(
        outcomes,
        [
            None,
            None,
            Some(Allowed),
            Some(Blocked),
            Some(Changed),
            Some(Filtered),
            Some(Blocked),
            Some(Blocked),
            None
        ]
    );
    // Profile, service and Show together: blocked or filtered Jira calls.
    assert_eq!(seqs(Some("p1"), Some("jira"), Show::Blocked), [4, 6]);
    // Markers only, whatever the service; the app's own only for all.
    assert_eq!(seqs(None, Some("jira"), Show::Sessions), [1, 2, 9]);
    assert_eq!(seqs(Some("p1"), None, Show::Sessions), [2, 9]);
    // A service chosen: markers still give context under All.
    assert_eq!(seqs(Some("p1"), Some("drive"), Show::All), [2, 7, 9]);
    assert_eq!(seqs(None, None, Show::Changes), [5]);
    assert_eq!(seqs(None, None, Show::Allowed), [3]);
}

#[test]
fn a_view_exports_as_csv() {
    let dir = tempfile::tempdir().unwrap();
    let (_, _, log) = open(dir.path(), at(1, 10));
    log.append(Entry {
        service: Some("drive".into()),
        target_name: Some("=HYPERLINK(\"x\"), plans".into()),
        profile_name: Some("Research".into()),
        profile_version: Some(3),
        ..call("allow", "rule_include")
    })
    .unwrap();
    log.append(call("deny", "excluded_by_rule")).unwrap();
    let to = dir.path().join("view.csv");
    let n = log
        .export_csv(
            &Query {
                show: Show::Allowed,
                ..Query::default()
            },
            &to,
        )
        .unwrap();
    assert_eq!(n, 1);
    let csv = std::fs::read_to_string(&to).unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(
        lines[0],
        "time,profile,profile_version,service,event,target,result,reason,entry,hash"
    );
    assert_eq!(lines.len(), 2);
    // Quoted, and never read as a formula.
    assert!(lines[1].contains(r#","'=HYPERLINK(""x""), plans","#));
    assert!(lines[1].contains(",Research,3,drive,read_file,"));
    assert!(lines[1].contains(",allowed,rule_include,1,"));
}

#[test]
fn a_changed_line_shows_at_the_next_check() {
    let dir = tempfile::tempdir().unwrap();
    let (_, _, log) = open(dir.path(), at(1, 10));
    for _ in 0..3 {
        log.append(call("allow", "rule_include")).unwrap();
    }
    assert!(log.recheck().intact);
    let file = dir.path().join(DIR_NAME).join("2026-12-01.jsonl");
    let text = std::fs::read_to_string(&file).unwrap();
    let mut ls: Vec<String> = text.lines().map(str::to_owned).collect();
    ls[1] = ls[1].replace("rule_include", "rule_inclxde");
    std::fs::write(&file, ls.join("\n") + "\n").unwrap();
    // Gatehouse doesn't notice by writing: its own chain carries on.
    log.append(call("allow", "rule_include")).unwrap();
    let v = log.recheck();
    assert!(!v.intact);
    assert_eq!(v.broken_at, Some(2));
}

#[test]
fn recent_is_capped_and_newest_first() {
    let core = Core::new();
    let (t, c) = clock(at(1, 10));
    let log = AuditLog::in_memory(core, c);
    for _ in 0..KEEP_RECENT + 3 {
        *t.lock().unwrap() += Duration::seconds(1);
        log.append(Entry::event("app_start")).unwrap();
    }
    let r = log.recent();
    assert_eq!(r.len(), KEEP_RECENT);
    assert_eq!(r[0].entry.seq, (KEEP_RECENT + 3) as u64);
}

#[test]
fn export_joins_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let (_, t, log) = open(dir.path(), at(1, 10));
    log.append(Entry::event("app_start")).unwrap();
    *t.lock().unwrap() = at(3, 10);
    log.append(Entry::event("app_quit")).unwrap();
    let to = dir.path().join("out.jsonl");
    assert_eq!(log.export(&to).unwrap(), 2);
    let text = std::fs::read_to_string(&to).unwrap();
    assert!(text.contains("app_start") && text.contains("app_quit"));
    assert_eq!(
        std::fs::metadata(&to).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // Never over an existing file.
    assert!(log.export(&to).is_err());
}

#[test]
fn only_dated_files_count() {
    assert!(is_log_name("2026-12-01.jsonl"));
    assert!(!is_log_name("2026-12-01.jsonl.bak"));
    assert!(!is_log_name("notes.jsonl"));
    assert!(!is_log_name("2026_12_01.jsonl"));
}

/// Makes writes fail by putting a file where the audit folder goes.
fn break_dir(dir: &Path) {
    let audit = dir.join(DIR_NAME);
    std::fs::remove_dir_all(&audit).unwrap();
    std::fs::write(&audit, b"not a folder").unwrap();
}

#[test]
fn a_failed_write_changes_nothing_and_recovers() {
    let dir = tempfile::tempdir().unwrap();
    let (core, _, log) = open(dir.path(), at(1, 10));
    let a = log.append(Entry::event("app_start")).unwrap();
    assert!(log.healthy());
    let saved = std::fs::read(dir.path().join(DIR_NAME).join("2026-12-01.jsonl")).unwrap();

    break_dir(dir.path());
    assert!(log.append(call("allow", "rule_include")).is_err());
    assert!(!log.healthy());
    let view = core.snapshot().audit.unwrap();
    assert!(
        view.write_error
            .unwrap()
            .contains("Couldn't write the audit log")
    );
    assert_eq!(view.entries, 1);
    assert_eq!(log.recent().len(), 1, "a failed entry isn't shown either");

    // Put the folder back: the next entry follows on from the last one
    // written, and the chain still verifies.
    std::fs::remove_file(dir.path().join(DIR_NAME)).unwrap();
    std::fs::create_dir(dir.path().join(DIR_NAME)).unwrap();
    std::fs::write(dir.path().join(DIR_NAME).join("2026-12-01.jsonl"), saved).unwrap();
    let b = log.append(Entry::event("app_quit")).unwrap();
    assert_eq!((b.seq, b.prev.as_str()), (2, a.hash.as_str()));
    assert!(log.healthy());
    assert_eq!(core.snapshot().audit.unwrap().write_error, None);
    assert!(log.verify().intact);
}

#[test]
fn moving_the_log_carries_the_chain_on() {
    let dir = tempfile::tempdir().unwrap();
    let (core, cell, log) = open(dir.path(), at(1, 9));
    log.append(call("allow", "included_by_rule")).unwrap();
    *cell.lock().unwrap() = at(2, 9);
    log.append(call("deny", "excluded_by_rule")).unwrap();
    let to = dir.path().join("Logs").join("Gatehouse");
    log.move_to(&to).unwrap();
    // The files went, the old folder with them, and the move is logged.
    assert!(!dir.path().join(DIR_NAME).exists());
    assert_eq!(log.dir().as_deref(), Some(to.as_path()));
    assert_eq!(
        core.snapshot().audit.unwrap().path.as_deref(),
        Some(to.to_str().unwrap())
    );
    log.append(call("allow", "included_by_rule")).unwrap();
    let found = verify_dir(&to);
    assert_eq!((found.problem, found.entries), (None, 4));
    assert_eq!(found.recent[2].event, "audit_log_moved");
    let mode = std::fs::metadata(to.join("2026-12-02.jsonl"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    // Moving to where it already is changes nothing.
    log.move_to(&to).unwrap();
    assert_eq!(verify_dir(&to).entries, 4);
}

#[test]
fn a_folder_with_its_own_log_isnt_used() {
    let dir = tempfile::tempdir().unwrap();
    let (_, _, log) = open(dir.path(), at(1, 9));
    log.append(call("allow", "included_by_rule")).unwrap();
    let other = dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("2026-11-30.jsonl"), b"{}\n").unwrap();
    let e = log.move_to(&other).unwrap_err();
    assert!(e.contains("already has audit log files"), "{e}");
    // Nothing moved, and the log still works where it was.
    assert_eq!(log.dir(), Some(dir.path().join(DIR_NAME)));
    log.append(call("allow", "included_by_rule")).unwrap();
    assert_eq!(verify_dir(&dir.path().join(DIR_NAME)).entries, 2);
    assert_eq!(log_files(&other).unwrap().len(), 1);
}

#[test]
fn a_failed_move_leaves_no_copies() {
    let dir = tempfile::tempdir().unwrap();
    let (_, _, log) = open(dir.path(), at(1, 9));
    log.append(call("allow", "included_by_rule")).unwrap();
    // A file where the folder should be.
    let blocked = dir.path().join("blocked");
    std::fs::write(&blocked, b"").unwrap();
    assert!(log.move_to(&blocked.join("Gatehouse")).is_err());
    assert_eq!(log.dir(), Some(dir.path().join(DIR_NAME)));
    assert_eq!(verify_dir(&dir.path().join(DIR_NAME)).entries, 1);
}

#[test]
fn entries_from_before_profile_versions_still_verify() {
    // A line as Gatehouse wrote it before entries had profile_version.
    let dir = tempfile::tempdir().unwrap();
    let audit = dir.path().join(DIR_NAME);
    std::fs::create_dir(&audit).unwrap();
    let line = r#"{"counts":null,"decision":"deny","detail":null,"event":"tool_call","file_ids":["1aF3"],"hash":"832ee675470c6a9fbebe8e5c729c616d1ef44f3a0da5173812b8880c603a702a","prev":"0000000000000000000000000000000000000000000000000000000000000000","profile_id":"p_1","profile_name":"Product \"research\"\n","query_len":null,"reason":"excluded_by_rule","rule_id":"r_1","seq":1,"tool":"read_file","ts":"2026-12-01T14:27:40Z"}"#;
    std::fs::write(audit.join("2026-12-01.jsonl"), format!("{line}\n")).unwrap();
    let found = verify_dir(&audit);
    assert_eq!((found.problem, found.entries), (None, 1));
    assert_eq!(found.recent[0].profile_version, None);
    // ...and the chain carries on from it with the new shape.
    let (_, _, log) = open(dir.path(), at(2, 9));
    log.append(call("allow", "included_by_rule")).unwrap();
    assert_eq!(verify_dir(&audit).problem, None);
}
