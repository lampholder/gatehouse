use serde_json::json;

use super::*;
use crate::drive::FOLDER_MIME;
use crate::drive::fake::FakeDrive;
use crate::jira::fake::FakeJira;
use crate::policy::Rule;
use crate::profiles::{JiraProjectRef, JiraScope, JiraSiteRef, LinkedIssues};

fn rule(target: &str, kind: TargetKind, effect: Effect) -> Rule {
    Rule {
        id: format!("r-{target}"),
        target_id: target.into(),
        target_kind: kind,
        effect,
        display_path: target.into(),
        drive_id: None,
        ancestor_ids: vec![],
        via_shortcut: false,
    }
}

fn drive_only(rules: Vec<Rule>, edits: bool) -> Services {
    Services::drive_only(rules, edits, true)
}

fn jira(projects: &[(&str, &str)]) -> JiraScope {
    JiraScope {
        site: JiraSiteRef {
            cloud_id: "cloud-1".into(),
            url: "https://example.atlassian.net".into(),
        },
        projects: projects
            .iter()
            .map(|(id, key)| JiraProjectRef::read(id, key))
            .collect(),
        narrow_jql: String::new(),
        linked: LinkedIssues::KeyOnly,
        access: Default::default(),
    }
}

fn flags(outsiders: bool) -> ProjectFlags {
    ProjectFlags {
        sample: Some(outsiders::Sample {
            outsiders,
            reason: "r".into(),
            at: chrono::Utc::now(),
        }),
        ..Default::default()
    }
}

#[test]
fn nothing_is_green() {
    let r = rate(&Services::default(), &Facts::default());
    assert_eq!((r.level, r.parts), (Level::Green, 0));
}

#[test]
fn parts_add_up_across_services() {
    let folder = rule("f-1", TargetKind::Folder, Effect::Include);
    let mut facts = Facts::default();
    facts.drive_owners.insert("f-1".into(), Ownership::Inside);

    // Drive, read-only, owned inside: private data only.
    let s = drive_only(vec![folder.clone()], false);
    let r = rate(&s, &facts);
    assert_eq!((r.level, r.parts), (Level::Green, 1));
    assert_eq!(r.private_data[0].text, "1 Drive folder");

    // With edits: amber.
    let r = rate(&drive_only(vec![folder.clone()], true), &facts);
    assert_eq!(r.level, Level::Amber);
    assert_eq!(r.external_communication[0].text, "Drive edits");

    // Plus a Jira project where outsiders write: red.
    let mut s = drive_only(vec![folder.clone()], true);
    s.jira = Some(jira(&[("10001", "PROD"), ("10002", "SUP")]));
    facts.jira_flags.insert("10001".into(), flags(false));
    facts.jira_flags.insert("10002".into(), flags(true));
    let r = rate(&s, &facts);
    assert_eq!((r.level, r.parts), (Level::Red, 3));
    assert_eq!(
        r.private_data
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>(),
        ["1 Drive folder", "2 Jira projects"]
    );
    assert_eq!(r.untrusted_content[0].text, "outsiders write in SUP");
    assert_eq!(r.untrusted_content[0].service, "jira");
    assert_eq!(
        r.words(),
        "private data (1 Drive folder, 2 Jira projects), untrusted content (outsiders write in SUP) and external communication (Drive edits)"
    );
}

#[test]
fn what_can_t_be_checked_counts() {
    let s = {
        let mut s = drive_only(
            vec![
                rule("f-1", TargetKind::Folder, Effect::Include),
                rule("x-1", TargetKind::File, Effect::Include),
                rule("x-2", TargetKind::File, Effect::Exclude),
                rule("d-1", TargetKind::Drive, Effect::Include),
            ],
            false,
        );
        s.jira = Some(jira(&[("10001", "PROD")]));
        s
    };
    let mut facts = Facts::default();
    facts.drive_owners.insert("f-1".into(), Ownership::Outside);
    let r = rate(&s, &facts);
    let why: Vec<&str> = r
        .untrusted_content
        .iter()
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(
        why,
        [
            "1 Drive item owned outside your organisation",
            "couldn't check who owns 1 Drive item",
            "couldn't check who writes in PROD"
        ]
    );
    // An exclusion is never private data or untrusted content; a whole
    // shared drive belongs to the organisation.
    assert_eq!(r.private_data[0].text, "3 Drive items");
}

async fn rater(drive: FakeDrive, jira: Option<Arc<FakeJira>>) -> (Rater, Core) {
    let core = Core::new();
    core.update(|s| {
        s.google = GoogleStatus::SignedIn {
            email: "me@example.com".into(),
            name: "Me".into(),
        }
    });
    let r = Rater::new(
        core.clone(),
        Arc::new(drive),
        jira.map(|j| j as Arc<dyn JiraApi>),
        Arc::new(OutsiderStore::load(None)),
    );
    (r, core)
}

#[tokio::test]
async fn drive_owners_are_looked_up_once() {
    let drive = FakeDrive::new()
        .folder("f-mine", "Mine", "root")
        .folder("f-colleague", "Colleague's", "root")
        .folder("f-outside", "Partner's", "root")
        .folder("f-none", "Nobody's", "root")
        .owned_by("f-mine", "me@example.com")
        .owned_by("f-colleague", "Colleague@example.com")
        .owned_by("f-outside", "someone@partner.org")
        .drive("d-1", "Team")
        .folder("f-team", "Team folder", "d-1");
    let (r, core) = rater(drive, None).await;
    let rules = ["f-mine", "f-colleague", "f-outside", "f-none", "f-team"]
        .iter()
        .map(|id| rule(id, TargetKind::Folder, Effect::Include))
        .collect();
    let s = drive_only(rules, false);
    let facts = r.facts(&s).await;
    assert_eq!(facts.drive_owners["f-mine"], Ownership::Inside);
    assert_eq!(facts.drive_owners["f-colleague"], Ownership::Inside);
    assert_eq!(facts.drive_owners["f-outside"], Ownership::Outside);
    assert_eq!(facts.drive_owners["f-none"], Ownership::Unknown);
    assert_eq!(facts.drive_owners["f-team"], Ownership::Inside);

    // Known answers are kept; unknown ones aren't.
    let cached = r.rate_cached(&s);
    assert_eq!(cached, r.rate(&s).await);
    assert_eq!(cached.untrusted_content.len(), 2);
    // Signed out, nothing can be checked: every item counts.
    core.update(|s| s.google = GoogleStatus::SignedOut);
    assert_eq!(
        r.rate(&s).await.untrusted_content[0].text,
        "couldn't check who owns 5 Drive items"
    );
    let _ = FOLDER_MIME;
}

#[tokio::test]
async fn jira_projects_are_sampled_when_first_rated() {
    let j = Arc::new(FakeJira::new());
    j.project("10001", "PROD", "software");
    j.project("10002", "SUP", "service_desk");
    *j.search_results.lock().unwrap() = vec![json!({"fields": {
        "reporter": {"accountType": "atlassian"}, "creator": {"accountType": "atlassian"}
    }})];
    let (r, _) = rater(FakeDrive::new(), Some(j.clone())).await;
    let s = Services {
        jira: Some(jira(&[("10001", "PROD"), ("10002", "SUP")])),
        ..Default::default()
    };
    let rating = r.rate(&s).await;
    assert_eq!(rating.level, Level::Amber);
    assert_eq!(rating.untrusted_content[0].text, "outsiders write in SUP");
    assert_eq!(j.queries().len(), 2);
    // Known now: no more sampling until it's stale.
    r.rate(&s).await;
    assert!(!r.refresh([&s]).await);
    assert_eq!(j.queries().len(), 2);

    // The user marks PROD.
    let f = r.mark("cloud-1", "10001", true).await.unwrap();
    assert!(f.outsiders());
    assert_eq!(
        r.rate_cached(&s).untrusted_content[0].text,
        "outsiders write in PROD, SUP"
    );

    // Another site, or no Jira: can't check.
    let mut other = s.clone();
    other.jira.as_mut().unwrap().site.cloud_id = "cloud-2".into();
    assert_eq!(
        r.rate(&other).await.untrusted_content[0].text,
        "couldn't check who writes in PROD, SUP"
    );
}

#[tokio::test]
async fn a_stale_sample_is_taken_again() {
    let j = Arc::new(FakeJira::new());
    j.project("10001", "PROD", "software");
    let (r, _) = rater(FakeDrive::new(), Some(j.clone())).await;
    let s = Services {
        jira: Some(jira(&[("10001", "PROD")])),
        ..Default::default()
    };
    r.outsiders()
        .update("cloud-1", "10001", |f| {
            f.sample = Some(outsiders::Sample {
                outsiders: false,
                reason: "old".into(),
                at: chrono::Utc::now() - chrono::Duration::hours(25),
            })
        })
        .await
        .unwrap();
    // Customers have started writing there.
    *j.search_results.lock().unwrap() = vec![json!({"fields": {
        "reporter": {"accountType": "customer"}
    }})];
    assert!(r.refresh([&s]).await);
    assert_eq!(r.rate_cached(&s).level, Level::Amber);
}

#[test]
fn jira_comments_and_labels_are_a_way_out_only_where_outsiders_write() {
    let desk = ProjectFlags {
        service_desk: true,
        ..Default::default()
    };
    let facts = Facts {
        jira_flags: HashMap::from([
            ("1".into(), flags(false)),
            ("2".into(), desk),
            ("3".into(), flags(true)),
        ]),
        ..Default::default()
    };
    let with = |projects: &[(&str, &str)], comments: bool, set_labels: bool| {
        let mut j = jira(projects);
        for p in &mut j.projects {
            p.comment = comments;
            p.labels = set_labels;
        }
        j.access.labels = vec!["x".into()];
        rate(
            &Services {
                jira: Some(j),
                ..Services::default()
            },
            &facts,
        )
    };
    // Colleagues only: comments and labels stay inside.
    let r = with(&[("1", "PROD")], true, true);
    assert!(r.external_communication.is_empty());
    // A service desk: internal notes stay inside; labels can set off
    // automation that reaches customers.
    let r = with(&[("2", "SUP")], true, false);
    assert!(r.external_communication.is_empty());
    let r = with(&[("2", "SUP")], false, true);
    assert_eq!(
        r.external_communication[0].text,
        "labels in SUP, where outsiders write"
    );
    // Outsiders write in a project that isn't a service desk: both count,
    // and with private data and untrusted content that's red.
    let r = with(&[("3", "BIZ")], true, false);
    assert_eq!(
        r.external_communication[0].text,
        "comments in BIZ, where outsiders write"
    );
    assert_eq!(r.level, Level::Red);
    // A project that couldn't be checked counts.
    let r = with(&[("9", "NEW")], true, false);
    assert_eq!(r.external_communication.len(), 1);
}

#[test]
fn new_issues_are_a_way_out_where_outsiders_write_and_never_in_a_service_desk() {
    let desk = ProjectFlags {
        service_desk: true,
        ..Default::default()
    };
    let facts = Facts {
        jira_flags: HashMap::from([
            ("1".into(), flags(false)),
            ("2".into(), desk),
            ("3".into(), flags(true)),
        ]),
        ..Default::default()
    };
    let r = |id: &str, key: &str| {
        let mut j = jira(&[(id, key)]);
        j.projects[0].create = true;
        rate(
            &Services {
                jira: Some(j),
                ..Services::default()
            },
            &facts,
        )
    };
    assert!(r("1", "PROD").external_communication.is_empty());
    assert!(r("2", "SUP").external_communication.is_empty());
    assert_eq!(
        r("3", "BIZ").external_communication[0].text,
        "new issues in BIZ, where outsiders write"
    );
}

#[tokio::test]
async fn detection_only_ever_adds_a_flag() {
    let j = Arc::new(FakeJira::new());
    // Was a service desk, and customers wrote there, a day ago.
    j.project("10001", "SUP", "software");
    let (r, _) = rater(FakeDrive::new(), Some(j.clone())).await;
    let s = Services {
        jira: Some(jira(&[("10001", "SUP")])),
        ..Default::default()
    };
    let then = chrono::Utc::now() - chrono::Duration::hours(25);
    r.outsiders()
        .update("cloud-1", "10001", |f| {
            f.service_desk = true;
            f.sample = Some(outsiders::Sample {
                outsiders: true,
                reason: "Customers wrote in 3 of the last 50 issues".into(),
                at: then,
            })
        })
        .await
        .unwrap();
    // Today's 50 issues happen to be colleagues only, and the project
    // reads as software: nothing comes off, and the rating holds.
    *j.search_results.lock().unwrap() = vec![json!({"fields": {
        "reporter": {"accountType": "atlassian"}
    }})];
    assert!(!r.refresh([&s]).await);
    let f = r.outsiders().get("cloud-1", "10001").unwrap();
    assert!(f.service_desk);
    let sample = f.sample.unwrap();
    assert!(sample.outsiders);
    assert_eq!(sample.reason, "Customers wrote in 3 of the last 50 issues");
    // Sampled, though: not again for a day.
    assert!(sample.at > then);
    assert_eq!(r.rate(&s).await.level, Level::Amber);
    assert!(!r.refresh([&s]).await);
    assert_eq!(j.queries().len(), 1);
}

#[tokio::test]
async fn drive_owners_are_kept_across_restarts() {
    let tmp = tempfile::tempdir().unwrap();
    let drive = FakeDrive::new()
        .folder("f-outside", "Partner's", "root")
        .owned_by("f-outside", "someone@partner.org");
    let (r, core) = rater(drive, None).await;
    let r = r.with_owners_in(Some(tmp.path()));
    let s = drive_only(
        vec![rule("f-outside", TargetKind::Folder, Effect::Include)],
        false,
    );
    let first = r.rate(&s).await;
    assert_eq!(first.untrusted_content.len(), 1);

    // After a restart, with Drive failing to answer: the same rating, from
    // what was found before, not "couldn't check".
    let again = Rater::new(
        core,
        Arc::new(FakeDrive::new()),
        None,
        Arc::new(OutsiderStore::load(None)),
    )
    .with_owners_in(Some(tmp.path()));
    assert_eq!(again.rate(&s).await, first);
}
