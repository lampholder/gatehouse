//! The policy engine (spec 5.2) and the profile editor's tree logic
//! (spec 9.2). Pure: no I/O, no clock, no randomness except through the
//! id generator passed in.
//!
//! Two halves share the rule model:
//! - [`decide`] is enforcement. It takes an item's **fresh** ancestor chain
//!   from Drive (M3) and returns allow or deny. Default deny.
//! - [`effective`], [`row`], [`toggle`], [`remove_rule`] and [`normalise`]
//!   drive the editor's tri-state checkboxes. They use the ancestry each
//!   rule recorded when it was ticked ([`Rule::ancestor_ids`]), because the
//!   editor has no Drive calls of its own. That ancestry only shapes what
//!   the editor shows and which rules it tidies away; it never decides
//!   access.
//!
//! Ported from the reference script in `docs/design/source/Main.dc.html`
//! (`effOf`, `descHas`, `normalise`, `toggle`, `row`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Include,
    Exclude,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Drive,
    Folder,
    File,
}

/// One rule in a profile (spec 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    /// The drive, folder or file the rule is for. For a shortcut, its
    /// target: access is always decided on the target (spec 5.3).
    pub target_id: String,
    pub target_kind: TargetKind,
    pub effect: Effect,
    /// "Product › Roadmap 2027", for display only.
    pub display_path: String,
    pub drive_id: Option<String>,
    /// The ids above the target, outermost first, as the tree showed them
    /// when the rule was made. Editor only; see the module docs.
    #[serde(default)]
    pub ancestor_ids: Vec<String>,
    /// Ticked through a shortcut, so `display_path` is where the shortcut
    /// is, not where the item is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub via_shortcut: bool,
}

/// Why something was allowed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum AllowedBy {
    Rule { rule_id: String },
}

/// Why something was refused. [`DenyReason::code`] is the stable code the
/// audit log records (spec 7.2). Only the first two come from [`decide`];
/// the rest come from resolving the ancestor chain (spec 5.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum DenyReason {
    NoMatchingRule,
    ExcludedBy {
        rule_id: String,
    },
    Trashed,
    ShortcutUnresolvable,
    /// No visible parent and no rule on what can be seen (Q2).
    Orphan,
    AmbiguousAncestry,
    AncestryTooDeep,
    LookupFailed,
}

impl DenyReason {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoMatchingRule => "no_matching_rule",
            Self::ExcludedBy { .. } => "excluded_by_rule",
            Self::Trashed => "trashed",
            Self::ShortcutUnresolvable => "shortcut_unresolvable",
            Self::Orphan => "orphan",
            Self::AmbiguousAncestry => "ambiguous_ancestry",
            Self::AncestryTooDeep => "ancestry_too_deep",
            Self::LookupFailed => "lookup_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Allow(AllowedBy),
    Deny(DenyReason),
}

/// Spec 5.2. `chain` is the item first, then its parent, up to the root.
/// The nearest rule wins; no rule means deny.
pub fn decide<S: AsRef<str>>(rules: &[Rule], chain: &[S]) -> Decision {
    for node in chain {
        if let Some(rule) = rules.iter().find(|r| r.target_id == node.as_ref()) {
            return match rule.effect {
                Effect::Include => Decision::Allow(AllowedBy::Rule {
                    rule_id: rule.id.clone(),
                }),
                Effect::Exclude => Decision::Deny(DenyReason::ExcludedBy {
                    rule_id: rule.id.clone(),
                }),
            };
        }
    }
    Decision::Deny(DenyReason::NoMatchingRule)
}

// ---------------------------------------------------------------------------
// The editor

/// A row in the editor's tree, as the UI describes it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EditorNode {
    /// For a shortcut, the target's id.
    pub id: String,
    pub kind: TargetKind,
    /// The rows above it, outermost first. Below a shortcut, the chain
    /// starts again at the shortcut's target.
    pub ancestor_ids: Vec<String>,
    pub display_path: String,
    pub drive_id: Option<String>,
    /// A shortcut's row, or a row below one.
    #[serde(default)]
    pub via_shortcut: bool,
}

/// The rule that applies to a node, and whether it's the node's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effective {
    pub effect: Option<Effect>,
    pub own: bool,
}

/// `effOf`: the nearest rule at or above `id`.
pub fn effective(rules: &[Rule], id: &str, ancestor_ids: &[String]) -> Effective {
    if let Some(r) = rule_for(rules, id) {
        return Effective {
            effect: Some(r.effect),
            own: true,
        };
    }
    Effective {
        effect: inherited(rules, ancestor_ids),
        own: false,
    }
}

/// The nearest rule among `ancestor_ids` (outermost first).
fn inherited(rules: &[Rule], ancestor_ids: &[String]) -> Option<Effect> {
    ancestor_ids
        .iter()
        .rev()
        .find_map(|a| rule_for(rules, a))
        .map(|r| r.effect)
}

fn rule_for<'a>(rules: &'a [Rule], id: &str) -> Option<&'a Rule> {
    rules.iter().find(|r| r.target_id == id)
}

/// `descHas`: is there a rule with `effect` anywhere below `id`?
pub fn has_below(rules: &[Rule], id: &str, effect: Effect) -> bool {
    rules
        .iter()
        .any(|r| r.effect == effect && r.ancestor_ids.iter().any(|a| a == id))
}

/// The six checkbox looks in spec 9.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    Included,
    Inherited,
    Excluded,
    ExcludedWithParent,
    Partly,
    Off,
}

/// The "Claude can see" label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowStatus {
    Included,
    IncludedWithExceptions,
    Inherited,
    Excluded,
    ExcludedWithExceptions,
    ExcludedWithParent,
    Partly,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RowView {
    pub check: Check,
    pub status: RowStatus,
}

/// What one row shows.
pub fn row(rules: &[Rule], node: &EditorNode) -> RowView {
    let e = effective(rules, &node.id, &node.ancestor_ids);
    let (check, status) = match (e.effect, e.own) {
        (Some(Effect::Include), true) => (
            Check::Included,
            if has_below(rules, &node.id, Effect::Exclude) {
                RowStatus::IncludedWithExceptions
            } else {
                RowStatus::Included
            },
        ),
        (Some(Effect::Include), false) => (Check::Inherited, RowStatus::Inherited),
        (Some(Effect::Exclude), own) => (
            if own {
                Check::Excluded
            } else {
                Check::ExcludedWithParent
            },
            if has_below(rules, &node.id, Effect::Include) {
                RowStatus::ExcludedWithExceptions
            } else if own {
                RowStatus::Excluded
            } else {
                RowStatus::ExcludedWithParent
            },
        ),
        (None, _) if has_below(rules, &node.id, Effect::Include) => {
            (Check::Partly, RowStatus::Partly)
        }
        (None, _) => (Check::Off, RowStatus::Off),
    };
    RowView { check, status }
}

/// A click on a row's checkbox (spec 9.2): off → include; included →
/// remove the rule; inherited → exclude; excluded → remove the rule;
/// excluded with parent → include. Then [`normalise`].
pub fn toggle(rules: &[Rule], node: &EditorNode, new_id: impl FnOnce() -> String) -> Vec<Rule> {
    let e = effective(rules, &node.id, &node.ancestor_ids);
    let mut out: Vec<Rule> = rules.to_vec();
    let set = |out: &mut Vec<Rule>, effect| {
        out.retain(|r| r.target_id != node.id);
        out.push(Rule {
            id: new_id(),
            target_id: node.id.clone(),
            target_kind: node.kind,
            effect,
            display_path: node.display_path.clone(),
            drive_id: node.drive_id.clone(),
            ancestor_ids: node.ancestor_ids.clone(),
            via_shortcut: node.via_shortcut,
        });
    };
    match (e.effect, e.own) {
        (Some(_), true) => out.retain(|r| r.target_id != node.id),
        (Some(Effect::Include), false) => set(&mut out, Effect::Exclude),
        (Some(Effect::Exclude), false) | (None, _) => set(&mut out, Effect::Include),
    }
    normalise(out)
}

/// The rules list's remove button.
pub fn remove_rule(rules: &[Rule], rule_id: &str) -> Vec<Rule> {
    normalise(rules.iter().filter(|r| r.id != rule_id).cloned().collect())
}

/// Drops rules that change nothing: one that matches what it would inherit
/// anyway, or an exclude with nothing included above it. Repeats until
/// nothing more goes. Also drops all but the first rule for a target.
pub fn normalise(mut rules: Vec<Rule>) -> Vec<Rule> {
    let mut seen = std::collections::HashSet::new();
    rules.retain(|r| seen.insert(r.target_id.clone()));
    loop {
        let redundant = rules
            .iter()
            .position(|r| match inherited(&rules, &r.ancestor_ids) {
                Some(above) => above == r.effect,
                None => r.effect == Effect::Exclude,
            });
        match redundant {
            Some(i) => {
                rules.remove(i);
            }
            None => return rules,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree from the design reference (Main.dc.html), trimmed.
    const TREE: &[(&str, Option<&str>, TargetKind)] = &[
        ("d-product", None, TargetKind::Drive),
        ("f-roadmap", Some("d-product"), TargetKind::Folder),
        ("x-q1", Some("f-roadmap"), TargetKind::File),
        ("f-pricing", Some("f-roadmap"), TargetKind::Folder),
        ("x-price", Some("f-pricing"), TargetKind::File),
        ("f-specs", Some("d-product"), TargetKind::Folder),
        ("x-mig", Some("f-specs"), TargetKind::File),
        ("f-arch", Some("f-specs"), TargetKind::Folder),
        ("d-cs", None, TargetKind::Drive),
        ("f-play", Some("d-cs"), TargetKind::Folder),
        ("d-sales", None, TargetKind::Drive),
        ("f-battle", Some("d-sales"), TargetKind::Folder),
        ("x-comp", Some("f-battle"), TargetKind::File),
    ];

    fn parent(id: &str) -> Option<&'static str> {
        TREE.iter().find(|n| n.0 == id).unwrap().1
    }

    fn node(id: &str) -> EditorNode {
        let mut ancestors = Vec::new();
        let mut p = parent(id);
        while let Some(a) = p {
            ancestors.insert(0, a.to_owned());
            p = parent(a);
        }
        let kind = TREE.iter().find(|n| n.0 == id).unwrap().2;
        EditorNode {
            id: id.into(),
            kind,
            drive_id: ancestors.first().cloned().or(Some(id.into())),
            display_path: format!("path of {id}"),
            ancestor_ids: ancestors,
            via_shortcut: false,
        }
    }

    fn click(rules: &[Rule], id: &str) -> Vec<Rule> {
        let n = rules.len();
        toggle(rules, &node(id), || format!("r{n}-{id}"))
    }

    fn clicks(ids: &[&str]) -> Vec<Rule> {
        ids.iter().fold(Vec::new(), |r, id| click(&r, id))
    }

    type Shape = std::collections::HashSet<(String, Effect)>;

    /// Rules as (target, effect) pairs, in no order, for comparing.
    fn shape(rules: &[Rule]) -> Shape {
        rules
            .iter()
            .map(|r| (r.target_id.clone(), r.effect))
            .collect()
    }

    fn set<const N: usize>(v: [(String, Effect); N]) -> Shape {
        v.into_iter().collect()
    }

    fn inc(id: &str) -> (String, Effect) {
        (id.into(), Effect::Include)
    }
    fn exc(id: &str) -> (String, Effect) {
        (id.into(), Effect::Exclude)
    }

    fn view(rules: &[Rule], id: &str) -> (Check, RowStatus) {
        let v = row(rules, &node(id));
        (v.check, v.status)
    }

    // -- Each transition in spec 9.2 ----------------------------------------

    #[test]
    fn off_becomes_included() {
        let r = clicks(&["f-roadmap"]);
        assert_eq!(shape(&r), set([inc("f-roadmap")]));
        assert_eq!(
            view(&r, "f-roadmap"),
            (Check::Included, RowStatus::Included)
        );
        let rule = &r[0];
        assert_eq!(rule.target_kind, TargetKind::Folder);
        assert_eq!(rule.ancestor_ids, vec!["d-product".to_owned()]);
        assert_eq!(rule.drive_id.as_deref(), Some("d-product"));
    }

    #[test]
    fn a_rule_remembers_it_came_through_a_shortcut() {
        let mut n = node("f-roadmap");
        n.via_shortcut = true;
        let r = toggle(&[], &n, || "r".into());
        assert!(r[0].via_shortcut);
        // Stored only when true, and old rules read as false.
        let plain = clicks(&["f-roadmap"]);
        let json = serde_json::to_value(&plain[0]).unwrap();
        assert!(json.get("via_shortcut").is_none());
        let back: Rule = serde_json::from_value(json).unwrap();
        assert!(!back.via_shortcut);
        assert_eq!(serde_json::to_value(&r[0]).unwrap()["via_shortcut"], true);
    }

    #[test]
    fn included_explicit_removes_the_rule() {
        let r = clicks(&["f-roadmap", "f-roadmap"]);
        assert!(r.is_empty());
        assert_eq!(view(&r, "f-roadmap"), (Check::Off, RowStatus::Off));
    }

    #[test]
    fn inherited_becomes_excluded() {
        let r = clicks(&["f-roadmap", "f-pricing"]);
        assert_eq!(shape(&r), set([inc("f-roadmap"), exc("f-pricing")]));
        assert_eq!(
            view(&r, "f-pricing"),
            (Check::Excluded, RowStatus::Excluded)
        );
    }

    #[test]
    fn excluded_explicit_removes_the_rule() {
        let r = clicks(&["f-roadmap", "f-pricing", "f-pricing"]);
        assert_eq!(shape(&r), set([inc("f-roadmap")]));
        assert_eq!(
            view(&r, "f-pricing"),
            (Check::Inherited, RowStatus::Inherited)
        );
    }

    #[test]
    fn excluded_with_parent_becomes_included() {
        let r = clicks(&["f-roadmap", "f-pricing", "x-price"]);
        assert_eq!(
            shape(&r),
            set([inc("f-roadmap"), exc("f-pricing"), inc("x-price")])
        );
        assert_eq!(view(&r, "x-price"), (Check::Included, RowStatus::Included));
    }

    #[test]
    fn partly_becomes_included_and_absorbs_the_rule_below() {
        let r = clicks(&["x-mig"]);
        assert_eq!(view(&r, "f-specs"), (Check::Partly, RowStatus::Partly));
        assert_eq!(view(&r, "d-product"), (Check::Partly, RowStatus::Partly));
        let r = click(&r, "f-specs");
        // x-mig's include now matches what it inherits, so it goes.
        assert_eq!(shape(&r), set([inc("f-specs")]));
    }

    // -- Every row look ------------------------------------------------------

    #[test]
    fn every_status_label() {
        // The design's own example: Roadmap in, Pricing out, Matrix spec in,
        // Customer Success in, battlecards in.
        let r = clicks(&["d-cs", "f-roadmap", "f-pricing", "x-mig", "x-comp"]);
        assert_eq!(r.len(), 5);
        assert_eq!(view(&r, "d-product"), (Check::Partly, RowStatus::Partly));
        assert_eq!(
            view(&r, "f-roadmap"),
            (Check::Included, RowStatus::IncludedWithExceptions)
        );
        assert_eq!(view(&r, "x-q1"), (Check::Inherited, RowStatus::Inherited));
        assert_eq!(
            view(&r, "f-pricing"),
            (Check::Excluded, RowStatus::Excluded)
        );
        assert_eq!(
            view(&r, "x-price"),
            (Check::ExcludedWithParent, RowStatus::ExcludedWithParent)
        );
        assert_eq!(view(&r, "f-specs"), (Check::Partly, RowStatus::Partly));
        assert_eq!(view(&r, "x-mig"), (Check::Included, RowStatus::Included));
        assert_eq!(view(&r, "f-arch"), (Check::Off, RowStatus::Off));
        assert_eq!(view(&r, "d-cs"), (Check::Included, RowStatus::Included));
        assert_eq!(view(&r, "f-play"), (Check::Inherited, RowStatus::Inherited));
        assert_eq!(view(&r, "d-sales"), (Check::Partly, RowStatus::Partly));

        // Excluded, with exceptions: an include under an exclude.
        let r = click(&r, "x-price");
        assert_eq!(
            view(&r, "f-pricing"),
            (Check::Excluded, RowStatus::ExcludedWithExceptions)
        );
    }

    // -- Tidying -------------------------------------------------------------

    #[test]
    fn redundant_include_under_include_goes() {
        let r = clicks(&["x-q1", "f-roadmap"]);
        assert_eq!(shape(&r), set([inc("f-roadmap")]));
    }

    #[test]
    fn exclude_with_nothing_included_above_goes() {
        // Remove the include above an exclude: the exclude now does nothing.
        let r = clicks(&["f-roadmap", "f-pricing"]);
        let roadmap = r.iter().find(|x| x.target_id == "f-roadmap").unwrap();
        let r = remove_rule(&r, &roadmap.id);
        assert!(r.is_empty());
    }

    #[test]
    fn tidying_cascades() {
        // d-product in, f-pricing out, x-price in (include under exclude).
        // Unticking the drive leaves the exclude pointless, and then x-price
        // stands on its own.
        let r = clicks(&["d-product", "f-pricing", "x-price"]);
        assert_eq!(
            shape(&r),
            set([inc("d-product"), exc("f-pricing"), inc("x-price")])
        );
        let r = click(&r, "d-product");
        assert_eq!(shape(&r), set([inc("x-price")]));
    }

    #[test]
    fn nested_include_exclude_include() {
        let r = clicks(&["d-product", "f-roadmap", "f-pricing"]);
        // f-roadmap inherited → exclude; f-pricing excluded with parent →
        // include.
        assert_eq!(
            shape(&r),
            set([inc("d-product"), exc("f-roadmap"), inc("f-pricing")])
        );
        assert_eq!(
            view(&r, "x-q1"),
            (Check::ExcludedWithParent, RowStatus::ExcludedWithParent)
        );
        assert_eq!(
            view(&r, "x-price"),
            (Check::Inherited, RowStatus::Inherited)
        );
        assert_eq!(
            view(&r, "f-roadmap"),
            (Check::Excluded, RowStatus::ExcludedWithExceptions)
        );
    }

    #[test]
    fn remove_rule_by_id() {
        let r = clicks(&["d-cs", "x-comp"]);
        let cs = r.iter().find(|x| x.target_id == "d-cs").unwrap().id.clone();
        assert_eq!(shape(&remove_rule(&r, &cs)), set([inc("x-comp")]));
        assert_eq!(remove_rule(&r, "no-such-id").len(), 2);
    }

    #[test]
    fn duplicate_targets_keep_the_first() {
        let mut r = clicks(&["d-cs"]);
        let mut dup = r[0].clone();
        dup.id = "other".into();
        dup.effect = Effect::Exclude;
        r.push(dup);
        assert_eq!(shape(&normalise(r)), set([inc("d-cs")]));
    }

    // -- decide ---------------------------------------------------------------

    fn chain(id: &str) -> Vec<String> {
        let n = node(id);
        std::iter::once(n.id)
            .chain(n.ancestor_ids.into_iter().rev())
            .collect()
    }

    fn decide_for(rules: &[Rule], id: &str) -> Decision {
        decide(rules, &chain(id))
    }

    fn allowed_by(rules: &[Rule], target: &str) -> Decision {
        Decision::Allow(AllowedBy::Rule {
            rule_id: rules
                .iter()
                .find(|r| r.target_id == target)
                .unwrap()
                .id
                .clone(),
        })
    }

    #[test]
    fn empty_rules_deny_everything() {
        for (id, _, _) in TREE {
            assert_eq!(
                decide_for(&[], id),
                Decision::Deny(DenyReason::NoMatchingRule)
            );
        }
    }

    #[test]
    fn nearest_rule_wins() {
        let r = clicks(&["d-product", "f-roadmap", "f-pricing"]);
        assert_eq!(decide_for(&r, "f-specs"), allowed_by(&r, "d-product"));
        assert_eq!(decide_for(&r, "x-mig"), allowed_by(&r, "d-product"));
        let roadmap = r.iter().find(|x| x.target_id == "f-roadmap").unwrap();
        assert_eq!(
            decide_for(&r, "x-q1"),
            Decision::Deny(DenyReason::ExcludedBy {
                rule_id: roadmap.id.clone()
            })
        );
        assert_eq!(decide_for(&r, "x-price"), allowed_by(&r, "f-pricing"));
        assert_eq!(
            decide_for(&r, "d-cs"),
            Decision::Deny(DenyReason::NoMatchingRule)
        );
    }

    #[test]
    fn a_rule_on_a_drive_root_covers_the_drive() {
        let r = clicks(&["d-sales"]);
        assert_eq!(decide_for(&r, "d-sales"), allowed_by(&r, "d-sales"));
        assert_eq!(decide_for(&r, "x-comp"), allowed_by(&r, "d-sales"));
        assert_eq!(
            decide_for(&r, "x-mig"),
            Decision::Deny(DenyReason::NoMatchingRule)
        );
    }

    #[test]
    fn a_file_rule_covers_only_that_file() {
        let r = clicks(&["x-mig"]);
        assert_eq!(decide_for(&r, "x-mig"), allowed_by(&r, "x-mig"));
        assert!(matches!(decide_for(&r, "f-specs"), Decision::Deny(_)));
        assert!(matches!(decide_for(&r, "f-arch"), Decision::Deny(_)));
    }

    #[test]
    fn no_rules_allow_nothing() {
        assert_eq!(
            decide::<&str>(&[], &["anything"]),
            Decision::Deny(DenyReason::NoMatchingRule)
        );
    }

    #[test]
    fn an_empty_chain_is_denied() {
        let r = clicks(&["d-cs"]);
        assert_eq!(
            decide::<&str>(&r, &[]),
            Decision::Deny(DenyReason::NoMatchingRule)
        );
    }

    #[test]
    fn decide_ignores_recorded_ancestry() {
        // The rule says it sat under d-product, but the fresh chain says the
        // file now lives in d-sales: only the fresh chain counts.
        let r = clicks(&["d-product"]);
        assert_eq!(
            decide(&r, &["x-q1", "d-sales"]),
            Decision::Deny(DenyReason::NoMatchingRule)
        );
    }

    #[test]
    fn deny_codes_are_stable() {
        let codes: Vec<_> = [
            DenyReason::NoMatchingRule,
            DenyReason::ExcludedBy {
                rule_id: "x".into(),
            },
            DenyReason::Trashed,
            DenyReason::ShortcutUnresolvable,
            DenyReason::Orphan,
            DenyReason::AmbiguousAncestry,
            DenyReason::AncestryTooDeep,
            DenyReason::LookupFailed,
        ]
        .iter()
        .map(DenyReason::code)
        .collect();
        assert_eq!(
            codes,
            [
                "no_matching_rule",
                "excluded_by_rule",
                "trashed",
                "shortcut_unresolvable",
                "orphan",
                "ambiguous_ancestry",
                "ancestry_too_deep",
                "lookup_failed"
            ]
        );
    }

    // -- Properties ------------------------------------------------------------

    mod props {
        use super::*;
        use proptest::prelude::*;

        fn ids() -> impl Strategy<Value = String> {
            prop::sample::select(TREE.iter().map(|n| n.0.to_owned()).collect::<Vec<_>>())
        }

        fn arb_rules() -> impl Strategy<Value = Vec<Rule>> {
            prop::collection::vec((ids(), any::<bool>()), 0..8).prop_map(|v| {
                v.into_iter()
                    .enumerate()
                    .map(|(i, (id, include))| {
                        let n = node(&id);
                        Rule {
                            id: format!("r{i}"),
                            target_id: n.id,
                            target_kind: n.kind,
                            effect: if include {
                                Effect::Include
                            } else {
                                Effect::Exclude
                            },
                            display_path: String::new(),
                            drive_id: n.drive_id,
                            ancestor_ids: n.ancestor_ids,
                            via_shortcut: false,
                        }
                    })
                    .collect()
            })
        }

        proptest! {
            /// Spec 12: with no include rule in the chain, always deny.
            #[test]
            fn no_include_in_chain_means_deny(rules in arb_rules(), id in ids()) {
                let c = chain(&id);
                let include_in_chain = rules
                    .iter()
                    .any(|r| r.effect == Effect::Include && c.contains(&r.target_id));
                if !include_in_chain {
                    prop_assert!(matches!(decide(&rules, &c), Decision::Deny(_)));
                }
            }

            /// Arbitrary chains of unknown ids, with only excludes: deny.
            #[test]
            fn excludes_alone_never_allow(
                rules in arb_rules(),
                c in prop::collection::vec("[a-z]{1,4}", 0..6),
            ) {
                let excludes: Vec<Rule> = rules
                    .into_iter()
                    .map(|mut r| { r.effect = Effect::Exclude; r })
                    .collect();
                prop_assert!(matches!(decide(&excludes, &c), Decision::Deny(_)));
            }

            /// Tidying never changes what Claude can see.
            #[test]
            fn normalise_keeps_every_decision(rules in arb_rules()) {
                let mut dedup = std::collections::HashSet::new();
                let rules: Vec<Rule> =
                    rules.into_iter().filter(|r| dedup.insert(r.target_id.clone())).collect();
                let tidy = normalise(rules.clone());
                for (id, _, _) in TREE {
                    let before = decide(&rules, &chain(id));
                    let after = decide(&tidy, &chain(id));
                    prop_assert_eq!(
                        matches!(before, Decision::Allow(_)),
                        matches!(after, Decision::Allow(_)),
                        "{}", id
                    );
                }
            }

            /// After any clicks, the rules are already tidy, there's at most
            /// one per target, and each row's checkbox agrees with decide.
            #[test]
            fn clicks_leave_tidy_consistent_rules(seq in prop::collection::vec(ids(), 0..12)) {
                let mut rules = Vec::new();
                for (i, id) in seq.iter().enumerate() {
                    rules = toggle(&rules, &node(id), || format!("r{i}"));
                }
                prop_assert_eq!(normalise(rules.clone()), rules.clone());
                let mut targets: Vec<_> = rules.iter().map(|r| &r.target_id).collect();
                targets.sort();
                targets.dedup();
                prop_assert_eq!(targets.len(), rules.len());
                for (id, _, _) in TREE {
                    let ticked = matches!(row(&rules, &node(id)).check, Check::Included | Check::Inherited);
                    let allowed = matches!(decide(&rules, &chain(id)), Decision::Allow(_));
                    prop_assert_eq!(ticked, allowed, "{}", id);
                }
            }

            /// Every click changes what the clicked row shows.
            #[test]
            fn every_click_changes_the_row(seq in prop::collection::vec(ids(), 0..8), id in ids()) {
                let mut rules = Vec::new();
                for (i, s) in seq.iter().enumerate() {
                    rules = toggle(&rules, &node(s), || format!("r{i}"));
                }
                let before = row(&rules, &node(&id)).check;
                let after = row(&toggle(&rules, &node(&id), || "x".into()), &node(&id)).check;
                prop_assert_ne!(before, after);
            }
        }
    }

    /// The owner's My Drive tree (2026-12-06): ticking a folder should show
    /// every loaded row below it as ticked, files or not.
    #[test]
    fn ticking_a_folder_ticks_every_row_below() {
        let mk = |id: &str, kind: TargetKind, anc: &[&str]| EditorNode {
            id: id.into(),
            kind,
            ancestor_ids: anc.iter().map(|s| s.to_string()).collect(),
            display_path: id.into(),
            drive_id: None,
            via_shortcut: false,
        };
        use TargetKind::*;
        let tree = [
            mk("res", Folder, &[]),
            mk("ps", Folder, &["res"]),
            mk("arch", Folder, &["res", "ps"]),
            mk("lg", Folder, &["res", "ps", "arch"]),
            mk("lgca", Folder, &["res", "ps", "arch", "lg"]),
            mk("quotes", Folder, &["res", "ps", "arch", "lg"]),
            mk("004", Folder, &["res", "ps", "arch", "lg", "quotes"]),
            mk("q1", File, &["res", "ps", "arch", "lg", "quotes", "004"]),
        ];
        let mut n = 0;
        let rules = toggle(&[], &tree[0], || {
            n += 1;
            format!("r{n}")
        });
        let checks: Vec<_> = tree.iter().map(|t| row(&rules, t).check).collect();
        assert_eq!(checks[0], Check::Included);
        assert!(
            checks[1..].iter().all(|c| *c == Check::Inherited),
            "{checks:?}"
        );
        // Starting from "01 PS Customers" instead.
        let rules = toggle(&[], &tree[1], || "r".into());
        let checks: Vec<_> = tree.iter().map(|t| row(&rules, t).check).collect();
        assert_eq!(checks[..2], [Check::Partly, Check::Included]);
        assert!(
            checks[2..].iter().all(|c| *c == Check::Inherited),
            "{checks:?}"
        );
    }
}
