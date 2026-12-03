//! Building an item's ancestor chain and deciding on it (spec 5.3).
//!
//! - The item itself is always fetched fresh. Only the folders above it come
//!   from the cache (10 minutes), which is cleared when the session or the
//!   live profile changes.
//! - A shortcut is decided on its target, and the answer is the target.
//! - No visible parent (none listed, or the parent is a 404): decide on the
//!   part of the chain that can be seen, so an explicit rule there counts
//!   (Q2). With no rule it's `orphan`.
//! - Any other error during the walk is `lookup_failed`. Default deny.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::auth::AuthError;
use crate::drive::{DriveApi, DriveError, DriveFile};
use crate::policy::{self, AllowedBy, Decision, DenyReason, Rule};

pub const FOLDER_TTL: Duration = Duration::from_secs(10 * 60);
pub const MAX_DEPTH: usize = 50;

/// What the active profile says, for one call.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub rules: &'a [Rule],
    pub unrestricted: bool,
}

/// Short-lived; boxing the file would buy nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// `file` is the item decided on: the target, for a shortcut.
    Allowed {
        file: DriveFile,
        by: AllowedBy,
    },
    Denied(DenyReason),
}

impl Outcome {
    pub fn allowed(&self) -> Option<&DriveFile> {
        match self {
            Self::Allowed { file, .. } => Some(file),
            Self::Denied(_) => None,
        }
    }
}

pub struct Resolver {
    api: Arc<dyn DriveApi>,
    folders: Mutex<HashMap<String, (DriveFile, Instant)>>,
    root: Mutex<Option<String>>,
    ttl: Duration,
}

/// Errors that stop a call outright rather than deny it: the user has to
/// sign in.
fn auth_error(e: DriveError) -> Result<DriveError, AuthError> {
    match e {
        DriveError::Auth(a) => Err(a),
        other => Ok(other),
    }
}

impl Resolver {
    pub fn new(api: Arc<dyn DriveApi>) -> Self {
        Self {
            api,
            folders: Mutex::new(HashMap::new()),
            root: Mutex::new(None),
            ttl: FOLDER_TTL,
        }
    }

    pub fn api(&self) -> &Arc<dyn DriveApi> {
        &self.api
    }

    /// Forgets cached folders and the My Drive root. Called when the session
    /// or the live profile changes.
    pub fn clear(&self) {
        self.folders
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        *self.root.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Fetches `id` fresh and decides on it.
    pub async fn resolve(&self, scope: Scope<'_>, id: &str) -> Result<Outcome, AuthError> {
        match self.api.get_file(id).await {
            Ok(meta) => self.resolve_meta(scope, meta).await,
            Err(e) => {
                auth_error(e)?;
                Ok(Outcome::Denied(DenyReason::LookupFailed))
            }
        }
    }

    /// Decides on metadata fetched moments ago (a search result).
    pub async fn resolve_meta(
        &self,
        scope: Scope<'_>,
        meta: DriveFile,
    ) -> Result<Outcome, AuthError> {
        if meta.trashed {
            return Ok(Outcome::Denied(DenyReason::Trashed));
        }
        let meta = if meta.is_shortcut() {
            let Some(target) = meta.shortcut_details.and_then(|s| s.target_id) else {
                return Ok(Outcome::Denied(DenyReason::ShortcutUnresolvable));
            };
            match self.api.get_file(&target).await {
                // A shortcut to a shortcut isn't followed.
                Ok(t) if t.is_shortcut() => {
                    return Ok(Outcome::Denied(DenyReason::ShortcutUnresolvable));
                }
                Ok(t) if t.trashed => return Ok(Outcome::Denied(DenyReason::Trashed)),
                Ok(t) => t,
                Err(e) => {
                    auth_error(e)?;
                    return Ok(Outcome::Denied(DenyReason::ShortcutUnresolvable));
                }
            }
        } else {
            meta
        };
        if scope.unrestricted {
            return Ok(Outcome::Allowed {
                file: meta,
                by: AllowedBy::Unrestricted,
            });
        }

        let decision = match self.walk(scope, &meta).await? {
            Ok(d) => d,
            Err(reason) => Decision::Deny(reason),
        };
        Ok(match decision {
            Decision::Allow(by) => Outcome::Allowed { file: meta, by },
            Decision::Deny(r) => Outcome::Denied(r),
        })
    }

    /// The walk up from `meta`. The outer `Result` is for sign-in errors,
    /// the inner one for a chain that couldn't be built.
    async fn walk(
        &self,
        scope: Scope<'_>,
        meta: &DriveFile,
    ) -> Result<Result<Decision, DenyReason>, AuthError> {
        let root = match self.root_id().await {
            Ok(r) => r,
            Err(e) => {
                auth_error(e)?;
                return Ok(Err(DenyReason::LookupFailed));
            }
        };
        let mut chain = vec![meta.id.clone()];
        let mut node = meta.clone();
        for _ in 0..MAX_DEPTH {
            if node.is_shared_drive_root() || node.id == root {
                return Ok(Ok(policy::decide(scope.rules, false, &chain)));
            }
            let parent = match node.parents.as_slice() {
                [] => return Ok(Ok(orphan(scope, &chain))),
                [one] => one.clone(),
                _ => return Ok(Err(DenyReason::AmbiguousAncestry)),
            };
            node = match self.folder(&parent).await {
                Ok(f) => f,
                Err(DriveError::NotFound) => return Ok(Ok(orphan(scope, &chain))),
                Err(e) => {
                    auth_error(e)?;
                    return Ok(Err(DenyReason::LookupFailed));
                }
            };
            chain.push(node.id.clone());
        }
        Ok(Err(DenyReason::AncestryTooDeep))
    }

    async fn root_id(&self) -> Result<String, DriveError> {
        if let Some(r) = self.root.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            return Ok(r);
        }
        let r = self.api.root_id().await?;
        *self.root.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.clone());
        Ok(r)
    }

    /// A folder above the item, from the cache if it's fresh enough.
    async fn folder(&self, id: &str) -> Result<DriveFile, DriveError> {
        {
            let cache = self.folders.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((f, at)) = cache.get(id)
                && at.elapsed() < self.ttl
            {
                return Ok(f.clone());
            }
        }
        let f = self.api.get_file(id).await?;
        self.folders
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_owned(), (f.clone(), Instant::now()));
        Ok(f)
    }
}

/// Q2: decide on what can be seen; no rule there means `orphan`.
fn orphan(scope: Scope<'_>, chain: &[String]) -> Decision {
    match policy::decide(scope.rules, false, chain) {
        Decision::Deny(DenyReason::NoMatchingRule) => Decision::Deny(DenyReason::Orphan),
        d => d,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::fake::{self, DOC, FakeDrive};
    use crate::policy::{Effect, TargetKind};

    /// Product (shared drive)
    ///   Roadmap/          Q1 themes (doc), Pricing/ → Price book (doc)
    ///   Old plan (trashed)
    ///   Link to specs → Specs (shortcut)
    /// Sales (shared drive)
    ///   Specs/            Spec (doc)
    /// My Drive
    ///   Notes (doc), Two homes (doc in My Drive and Roadmap)
    /// Shared with me
    ///   Orphan (doc, no parents), Loose (doc whose parent is hidden)
    fn drive() -> FakeDrive {
        FakeDrive::new()
            .drive("d-product", "Product")
            .drive("d-sales", "Sales")
            .folder("f-roadmap", "Roadmap", "d-product")
            .doc("x-q1", "Q1 themes", "f-roadmap", "themes")
            .folder("f-pricing", "Pricing", "f-roadmap")
            .doc("x-price", "Price book", "f-pricing", "prices")
            .doc("x-old", "Old plan", "d-product", "old")
            .trash("x-old")
            .folder("f-specs", "Specs", "d-sales")
            .doc("x-spec", "Spec", "f-specs", "spec")
            .shortcut(
                "s-specs",
                "Link to specs",
                "d-product",
                "f-specs",
                crate::drive::FOLDER_MIME,
            )
            .shortcut("s-spec", "Link to spec", "d-product", "x-spec", DOC)
            .shortcut("s-gone", "Broken link", "d-product", "nope", DOC)
            .doc("x-notes", "Notes", fake::ROOT, "notes")
            .file(
                "x-two",
                "Two homes",
                DOC,
                &[fake::ROOT, "f-roadmap"],
                Some("two"),
            )
            .file("x-orphan", "Orphan", DOC, &[], Some("o"))
            .folder("f-hidden", "Hidden", fake::ROOT)
            .hide("f-hidden")
            .file("x-loose", "Loose", DOC, &["f-hidden"], Some("l"))
    }

    fn rule(target: &str, effect: Effect) -> Rule {
        Rule {
            id: format!("r-{target}"),
            target_id: target.into(),
            target_kind: TargetKind::Folder,
            effect,
            display_path: String::new(),
            drive_id: None,
            ancestor_ids: Vec::new(),
        }
    }

    fn scope(rules: &[Rule]) -> Scope<'_> {
        Scope {
            rules,
            unrestricted: false,
        }
    }

    async fn check(r: &Resolver, rules: &[Rule], id: &str) -> Outcome {
        r.resolve(scope(rules), id).await.unwrap()
    }

    fn by(rule: &str) -> AllowedBy {
        AllowedBy::Rule {
            rule_id: format!("r-{rule}"),
        }
    }

    fn denied(reason: DenyReason) -> Outcome {
        Outcome::Denied(reason)
    }

    fn resolver() -> (Arc<FakeDrive>, Resolver) {
        let d = Arc::new(drive());
        (d.clone(), Resolver::new(d))
    }

    #[tokio::test]
    async fn walks_up_to_the_drive_root() {
        let (_, r) = resolver();
        let rules = [
            rule("d-product", Effect::Include),
            rule("f-pricing", Effect::Exclude),
        ];
        let out = check(&r, &rules, "x-q1").await;
        assert_eq!(out.allowed().unwrap().id, "x-q1");
        assert!(matches!(out, Outcome::Allowed { by: b, .. } if b == by("d-product")));
        assert_eq!(
            check(&r, &rules, "x-price").await,
            denied(DenyReason::ExcludedBy {
                rule_id: "r-f-pricing".into()
            })
        );
        assert_eq!(
            check(&r, &rules, "x-spec").await,
            denied(DenyReason::NoMatchingRule)
        );
        // A drive root itself.
        assert!(check(&r, &rules, "d-product").await.allowed().is_some());
    }

    #[tokio::test]
    async fn my_drive_items_stop_at_the_root() {
        let (_, r) = resolver();
        assert_eq!(
            check(&r, &[], "x-notes").await,
            denied(DenyReason::NoMatchingRule)
        );
        let rules = [rule("x-notes", Effect::Include)];
        assert!(check(&r, &rules, "x-notes").await.allowed().is_some());
    }

    #[tokio::test]
    async fn the_item_is_always_fetched_fresh_but_folders_are_cached() {
        let (d, r) = resolver();
        let rules = [rule("d-product", Effect::Include)];
        for _ in 0..3 {
            check(&r, &rules, "x-price").await;
        }
        assert_eq!(d.gets("x-price"), 3);
        assert_eq!(d.gets("f-pricing"), 1);
        assert_eq!(d.gets("f-roadmap"), 1);
        r.clear();
        check(&r, &rules, "x-price").await;
        assert_eq!(d.gets("f-roadmap"), 2);
    }

    #[tokio::test]
    async fn cached_folders_expire() {
        let (d, mut r) = resolver();
        r.ttl = Duration::ZERO;
        let rules = [rule("d-product", Effect::Include)];
        check(&r, &rules, "x-q1").await;
        check(&r, &rules, "x-q1").await;
        assert_eq!(d.gets("f-roadmap"), 2);
    }

    #[tokio::test]
    async fn a_moved_item_is_decided_where_it_is_now() {
        let (d, r) = resolver();
        let rules = [rule("f-roadmap", Effect::Include)];
        assert!(check(&r, &rules, "x-q1").await.allowed().is_some());
        d.move_to("x-q1", "f-specs");
        assert_eq!(
            check(&r, &rules, "x-q1").await,
            denied(DenyReason::NoMatchingRule)
        );
    }

    #[tokio::test]
    async fn trashed_items_are_refused_even_when_included() {
        let (_, r) = resolver();
        let rules = [rule("d-product", Effect::Include)];
        assert_eq!(
            check(&r, &rules, "x-old").await,
            denied(DenyReason::Trashed)
        );
    }

    #[tokio::test]
    async fn shortcuts_are_decided_on_their_target() {
        let (_, r) = resolver();
        // The shortcut sits in an included drive, but its target doesn't.
        let rules = [rule("d-product", Effect::Include)];
        assert_eq!(
            check(&r, &rules, "s-spec").await,
            denied(DenyReason::NoMatchingRule)
        );
        // Include the target's drive and the shortcut resolves to it.
        let rules = [rule("d-sales", Effect::Include)];
        let out = check(&r, &rules, "s-spec").await;
        assert_eq!(out.allowed().unwrap().id, "x-spec");
        assert_eq!(
            check(&r, &rules, "s-gone").await,
            denied(DenyReason::ShortcutUnresolvable)
        );
    }

    #[tokio::test]
    async fn multiple_parents_are_ambiguous() {
        let (_, r) = resolver();
        let rules = [rule("d-product", Effect::Include)];
        assert_eq!(
            check(&r, &rules, "x-two").await,
            denied(DenyReason::AmbiguousAncestry)
        );
    }

    #[tokio::test]
    async fn orphans_need_an_explicit_rule() {
        let (_, r) = resolver();
        assert_eq!(check(&r, &[], "x-orphan").await, denied(DenyReason::Orphan));
        let rules = [rule("x-orphan", Effect::Include)];
        assert!(check(&r, &rules, "x-orphan").await.allowed().is_some());
        // A hidden parent counts as no parent.
        assert_eq!(check(&r, &[], "x-loose").await, denied(DenyReason::Orphan));
        let rules = [rule("x-loose", Effect::Include)];
        assert!(check(&r, &rules, "x-loose").await.allowed().is_some());
        // An exclude on what can be seen still wins.
        let rules = [rule("x-loose", Effect::Exclude)];
        assert!(matches!(
            check(&r, &rules, "x-loose").await,
            Outcome::Denied(DenyReason::ExcludedBy { .. })
        ));
    }

    #[tokio::test]
    async fn lookup_errors_deny() {
        let (d, r) = resolver();
        let rules = [rule("d-product", Effect::Include)];
        assert_eq!(
            check(&r, &rules, "no-such").await,
            denied(DenyReason::LookupFailed)
        );
        d.failing.lock().unwrap().push("f-pricing".into());
        assert_eq!(
            check(&r, &rules, "x-price").await,
            denied(DenyReason::LookupFailed)
        );
        assert_eq!(
            check(&r, &rules, "../etc").await,
            denied(DenyReason::LookupFailed)
        );
    }

    #[tokio::test]
    async fn deep_chains_are_refused() {
        let mut d = FakeDrive::new().drive("d", "D");
        let mut parent = "d".to_owned();
        for i in 0..60 {
            let id = format!("f{i}");
            d = d.folder(&id, &id, &parent);
            parent = id;
        }
        let r = Resolver::new(Arc::new(d));
        let rules = [rule("d", Effect::Include)];
        assert!(check(&r, &rules, "f40").await.allowed().is_some());
        assert_eq!(
            check(&r, &rules, "f59").await,
            denied(DenyReason::AncestryTooDeep)
        );
    }

    #[tokio::test]
    async fn unrestricted_allows_what_the_user_can_open() {
        let (_, r) = resolver();
        let s = Scope {
            rules: &[],
            unrestricted: true,
        };
        let out = r.resolve(s, "x-two").await.unwrap();
        assert!(matches!(
            out,
            Outcome::Allowed {
                by: AllowedBy::Unrestricted,
                ..
            }
        ));
        // ...but not trashed items, and shortcuts still go to the target.
        assert_eq!(
            r.resolve(s, "x-old").await.unwrap(),
            denied(DenyReason::Trashed)
        );
        assert_eq!(
            r.resolve(s, "s-spec").await.unwrap().allowed().unwrap().id,
            "x-spec"
        );
        assert_eq!(
            r.resolve(s, "no-such").await.unwrap(),
            denied(DenyReason::LookupFailed)
        );
    }
}
