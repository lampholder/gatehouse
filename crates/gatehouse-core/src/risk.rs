//! The lethal trifecta rating (Jira handoff 6, rework handoff 3).
//!
//! A profile is rated on three parts, counted across all its services, and
//! only from what Gatehouse grants:
//!
//! | Part | Drive | Jira |
//! |---|---|---|
//! | Private data | any include rule | any project |
//! | Untrusted content | an explicitly included item owned outside the organisation | a project where outsiders write |
//! | External communication | edits on | (comments, from J4) |
//!
//! 0 or 1 parts: green; 2: amber; 3: red. Red can't be saved or started,
//! and a live session that turns red is ended.
//!
//! When Gatehouse can't check a fact (an owner it can't read, a project it
//! couldn't sample), the part counts as present, with a reason saying so.
//!
//! Known limits: items in a shared drive count as inside the organisation
//! (Drive gives no owner for them), and only explicitly included items are
//! checked, not what's inside included folders (Jira handoff Q5).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::drive::DriveApi;
use crate::jira::JiraApi;
use crate::jira::outsiders::{self, OutsiderStore, ProjectFlags};
use crate::policy::{Effect, TargetKind};
use crate::profiles::Services;
use crate::state::{Core, GoogleStatus};

/// Flags older than this are sampled again by [`Rater::refresh`].
pub const SAMPLE_MAX_AGE: chrono::Duration = chrono::Duration::hours(24);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Green,
    Amber,
    Red,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Self::Green => "Green",
            Self::Amber => "Amber",
            Self::Red => "Red",
        }
    }
}

/// One reason a part is present, and the service it comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reason {
    pub service: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rating {
    pub level: Level,
    /// How many of the three parts are present.
    pub parts: u8,
    /// Each part is present when it has a reason.
    pub private_data: Vec<Reason>,
    pub untrusted_content: Vec<Reason>,
    pub external_communication: Vec<Reason>,
}

impl Rating {
    fn new(
        private_data: Vec<Reason>,
        untrusted_content: Vec<Reason>,
        external_communication: Vec<Reason>,
    ) -> Self {
        let parts = [&private_data, &untrusted_content, &external_communication]
            .iter()
            .filter(|r| !r.is_empty())
            .count() as u8;
        Self {
            level: match parts {
                0 | 1 => Level::Green,
                2 => Level::Amber,
                _ => Level::Red,
            },
            parts,
            private_data,
            untrusted_content,
            external_communication,
        }
    }

    /// "Private data (Drive), untrusted content (outsiders write in SUP)
    /// and external communication (Drive edits)", for refusals.
    pub fn words(&self) -> String {
        let part = |name: &str, r: &[Reason]| {
            let why: Vec<&str> = r.iter().map(|r| r.text.as_str()).collect();
            format!("{name} ({})", why.join(", "))
        };
        format!(
            "{}, {} and {}",
            part("private data", &self.private_data),
            part("untrusted content", &self.untrusted_content),
            part("external communication", &self.external_communication)
        )
    }
}

/// Who owns an explicitly included Drive item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
    Inside,
    Outside,
    /// Couldn't tell: counts as outside.
    Unknown,
}

/// What the rating needs to know beyond the profile.
#[derive(Debug, Default, Clone)]
pub struct Facts {
    /// By rule target id.
    pub drive_owners: HashMap<String, Ownership>,
    /// By project id, on the profile's site. Missing means unknown.
    pub jira_flags: HashMap<String, ProjectFlags>,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Rates `services` from `facts`. No I/O.
pub fn rate(services: &Services, facts: &Facts) -> Rating {
    let (mut private, mut untrusted, mut external) = (Vec::new(), Vec::new(), Vec::new());
    let reason = |service, text: String| Reason { service, text };

    // Drive.
    let drive = &services.drive;
    let includes: Vec<_> = drive
        .rules
        .iter()
        .filter(|r| r.effect == Effect::Include)
        .collect();
    if !includes.is_empty() {
        let text = match includes.as_slice() {
            [one] => format!(
                "1 Drive {}",
                match one.target_kind {
                    TargetKind::Drive => "shared drive",
                    TargetKind::Folder => "folder",
                    TargetKind::File => "file",
                }
            ),
            many => plural(many.len(), "Drive item", "Drive items"),
        };
        private.push(reason("drive", text));
        let count = |o: Ownership| {
            includes
                .iter()
                .filter(|r| {
                    r.target_kind != TargetKind::Drive
                        && facts
                            .drive_owners
                            .get(&r.target_id)
                            .copied()
                            .unwrap_or(Ownership::Unknown)
                            == o
                })
                .count()
        };
        let (outside, unknown) = (count(Ownership::Outside), count(Ownership::Unknown));
        if outside > 0 {
            untrusted.push(reason(
                "drive",
                format!(
                    "{} owned outside your organisation",
                    plural(outside, "Drive item", "Drive items")
                ),
            ));
        }
        if unknown > 0 {
            untrusted.push(reason(
                "drive",
                format!(
                    "couldn't check who owns {}",
                    plural(unknown, "Drive item", "Drive items")
                ),
            ));
        }
        if drive.access.edits {
            external.push(reason("drive", "Drive edits".to_owned()));
        }
    }

    // Jira.
    if let Some(j) = services.jira.as_ref().filter(|j| !j.projects.is_empty()) {
        private.push(reason(
            "jira",
            plural(j.projects.len(), "Jira project", "Jira projects"),
        ));
        let mut flagged = Vec::new();
        let mut unknown = Vec::new();
        for p in &j.projects {
            match facts.jira_flags.get(&p.id) {
                Some(f) if f.outsiders() => flagged.push(p.key.as_str()),
                Some(_) => {}
                None => unknown.push(p.key.as_str()),
            }
        }
        if !flagged.is_empty() {
            untrusted.push(reason(
                "jira",
                format!("outsiders write in {}", flagged.join(", ")),
            ));
        }
        if !unknown.is_empty() {
            untrusted.push(reason(
                "jira",
                format!("couldn't check who writes in {}", unknown.join(", ")),
            ));
        }
        // A way out (Jira handoff 6, rework handoff 4.2). A service desk's
        // internal notes reach only agents; elsewhere, where outsiders
        // write, a comment can reach them, or a sync can carry it out. Any
        // label in such a project can set off automation Gatehouse can't
        // see. A project that couldn't be checked counts as one of those.
        let a = &j.access;
        if a.comments {
            let out: Vec<&str> = j
                .projects
                .iter()
                .filter(|p| match facts.jira_flags.get(&p.id) {
                    Some(f) => f.outsiders() && !f.service_desk,
                    None => true,
                })
                .map(|p| p.key.as_str())
                .collect();
            if !out.is_empty() {
                external.push(reason(
                    "jira",
                    format!("comments in {}, where outsiders write", out.join(", ")),
                ));
            }
        }
        if a.set_labels {
            let out: Vec<&str> = j
                .projects
                .iter()
                .filter(|p| facts.jira_flags.get(&p.id).is_none_or(|f| f.outsiders()))
                .map(|p| p.key.as_str())
                .collect();
            if !out.is_empty() {
                external.push(reason(
                    "jira",
                    format!("labels in {}, where outsiders write", out.join(", ")),
                ));
            }
        }
    }

    Rating::new(private, untrusted, external)
}

/// Gathers the facts, caching what's slow to find out.
pub struct Rater {
    core: Core,
    drive: Arc<dyn DriveApi>,
    jira: Option<Arc<dyn JiraApi>>,
    outsiders: Arc<OutsiderStore>,
    /// Ownership found this run, by (signed-in email, target id): "inside"
    /// depends on who's asking. Owners rarely change.
    owners: Mutex<HashMap<(String, String), Ownership>>,
}

impl Rater {
    pub fn new(
        core: Core,
        drive: Arc<dyn DriveApi>,
        jira: Option<Arc<dyn JiraApi>>,
        outsiders: Arc<OutsiderStore>,
    ) -> Self {
        Self {
            core,
            drive,
            jira,
            outsiders,
            owners: Mutex::new(HashMap::new()),
        }
    }

    pub fn outsiders(&self) -> &Arc<OutsiderStore> {
        &self.outsiders
    }

    fn email(&self) -> Option<String> {
        match self.core.snapshot().google {
            GoogleStatus::SignedIn { email, .. } => Some(email),
            _ => None,
        }
    }

    fn cached_owner(&self, email: &str, id: &str) -> Option<Ownership> {
        self.owners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(email.to_owned(), id.to_owned()))
            .copied()
    }

    async fn owner(&self, id: &str) -> Ownership {
        let Some(email) = self.email() else {
            return Ownership::Unknown;
        };
        if let Some(o) = self.cached_owner(&email, id) {
            return o;
        }
        let Ok(f) = self.drive.get_file(id).await else {
            return Ownership::Unknown;
        };
        let o = if f.drive_id.is_some() {
            Ownership::Inside
        } else {
            let emails: Vec<&str> = f
                .owners
                .iter()
                .filter_map(|o| o.email_address.as_deref())
                .collect();
            if emails.is_empty() {
                Ownership::Unknown
            } else if emails.iter().all(|e| crate::sharing::is_inside(e, &email)) {
                Ownership::Inside
            } else {
                Ownership::Outside
            }
        };
        if o != Ownership::Unknown {
            self.owners
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert((email, id.to_owned()), o);
        }
        o
    }

    /// Samples one project now and stores the result. `None` if Jira
    /// couldn't be asked.
    pub async fn sample(&self, cloud_id: &str, project_id: &str) -> Option<ProjectFlags> {
        let api = self.jira.as_ref()?;
        if api.site().map(|s| s.cloud_id).as_deref() != Some(cloud_id) {
            return None;
        }
        let project = api.project(project_id).await.ok()?;
        let sample = outsiders::sample(api.as_ref(), project_id, chrono::Utc::now())
            .await
            .inspect_err(|e| tracing::info!(error = %e, "couldn't sample a Jira project"))
            .ok()?;
        self.outsiders
            .update(cloud_id, project_id, |f| {
                f.service_desk = project.type_key == "service_desk";
                f.sample = Some(sample);
            })
            .await
            .inspect_err(|e| tracing::warn!(error = %e, "couldn't save Jira project flags"))
            .ok()
    }

    /// The facts for `services`: cached where known, looked up where not.
    pub async fn facts(&self, services: &Services) -> Facts {
        let mut facts = Facts::default();
        for r in services
            .drive
            .rules
            .iter()
            .filter(|r| r.effect == Effect::Include && r.target_kind != TargetKind::Drive)
        {
            let o = self.owner(&r.target_id).await;
            facts.drive_owners.insert(r.target_id.clone(), o);
        }
        if let Some(j) = &services.jira {
            for p in &j.projects {
                let flags = match self.outsiders.get(&j.site.cloud_id, &p.id) {
                    Some(f) if f.sample.is_some() || f.marked || f.service_desk => Some(f),
                    _ => self.sample(&j.site.cloud_id, &p.id).await,
                };
                if let Some(f) = flags {
                    facts.jira_flags.insert(p.id.clone(), f);
                }
            }
        }
        facts
    }

    /// Rates `services`, looking up what isn't known yet.
    pub async fn rate(&self, services: &Services) -> Rating {
        rate(services, &self.facts(services).await)
    }

    /// `rate`, as if the user's own outsider marks were `marks` (project id
    /// to marked): the edit screen's preview before they're saved.
    pub async fn rate_with_marks(
        &self,
        services: &Services,
        marks: &std::collections::HashMap<String, bool>,
    ) -> Rating {
        let mut facts = self.facts(services).await;
        for (id, marked) in marks {
            if let Some(f) = facts.jira_flags.get_mut(id) {
                f.marked = *marked;
            } else if *marked {
                facts.jira_flags.insert(
                    id.clone(),
                    ProjectFlags {
                        marked: true,
                        ..Default::default()
                    },
                );
            }
        }
        rate(services, &facts)
    }

    /// Rates `services` from what's already known, with no lookups: for
    /// lists, where waiting on Drive or Jira isn't worth it.
    pub fn rate_cached(&self, services: &Services) -> Rating {
        let mut facts = Facts::default();
        if let Some(email) = self.email() {
            for r in &services.drive.rules {
                if let Some(o) = self.cached_owner(&email, &r.target_id) {
                    facts.drive_owners.insert(r.target_id.clone(), o);
                }
            }
        }
        if let Some(j) = &services.jira {
            for p in &j.projects {
                if let Some(f) = self.outsiders.get(&j.site.cloud_id, &p.id) {
                    facts.jira_flags.insert(p.id.clone(), f);
                }
            }
        }
        rate(services, &facts)
    }

    /// Samples again every project in `scopes` whose sample is older than
    /// [`SAMPLE_MAX_AGE`]. Returns whether any project's flag changed.
    pub async fn refresh<'a>(&self, scopes: impl IntoIterator<Item = &'a Services>) -> bool {
        let now = chrono::Utc::now();
        let mut changed = false;
        for s in scopes {
            let Some(j) = &s.jira else { continue };
            for p in &j.projects {
                let old = self.outsiders.get(&j.site.cloud_id, &p.id);
                let stale = old
                    .as_ref()
                    .and_then(|f| f.sample.as_ref())
                    .is_none_or(|s| now - s.at > SAMPLE_MAX_AGE);
                if !stale {
                    continue;
                }
                if let Some(new) = self.sample(&j.site.cloud_id, &p.id).await
                    && old.as_ref().map(ProjectFlags::outsiders) != Some(new.outsiders())
                {
                    changed = true;
                }
            }
        }
        changed
    }

    /// The user marks a project as one where outsiders write, or undoes it.
    pub async fn mark(
        &self,
        cloud_id: &str,
        project_id: &str,
        marked: bool,
    ) -> std::io::Result<ProjectFlags> {
        self.outsiders
            .update(cloud_id, project_id, |f| f.marked = marked)
            .await
    }
}

#[cfg(test)]
mod tests;
