use std::collections::BTreeMap;

use crate::{Bump, BumpReport, BumpRules, Commit, NonConventional, Rule, VersionStage, bump};

/// Evidence from the history provider for a recognized revert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RevertTarget<Id> {
    Unresolved,
    InRange(Id),
    /// An unreleased merge and the unreleased commits absent from its selected parent.
    Merge {
        id: Id,
        introduced: Vec<Id>,
    },
    Released(Id),
}

#[derive(Clone)]
pub enum HistoryEffect<Id> {
    Ordinary,
    IgnoredMerge,
    OverrideOnly,
    /// Only the footer of this rollback belongs to the component. Its released
    /// target has no pending contribution for this component to cancel.
    ReleasedRevertOverrideOnly(Id),
    Revert(RevertTarget<Id>),
    /// A revert that also carries its own release instruction for this component.
    RevertWithInstructions(RevertTarget<Id>),
    /// An unresolved revert that cannot contribute through its commit type.
    UnscoredUnresolvedRevert {
        instructions: bool,
    },
    /// Preserve the rollback in the graph and score its corrected release entry separately.
    CorrectedRevert {
        target: RevertTarget<Id>,
        dropped: bool,
    },
}

/// The original contribution and its current chain of successful reversals.
/// Actions at the same depth parity as the tip have an active effect.
struct Chain {
    original: Origin,
    actions: Vec<usize>,
}

enum Origin {
    Change(usize),
    RevertInstructions(usize),
    Released,
}

#[derive(Clone, Copy)]
struct Position {
    chain: usize,
    depth: usize,
}

impl Chain {
    fn contains<Id: PartialEq>(&self, depth: usize, member: &Id, report: &BumpReport<Id>) -> bool {
        depth == 0
            || self
                .actions
                .get(depth - 1)
                .is_some_and(|&j| report.commits[j].id == *member)
    }

    fn active(&self, depth: usize) -> bool {
        depth % 2 == self.actions.len() % 2
    }
}

/// Derive release impact and explanation from commits in parent-before-child order.
pub fn bump_history<Id: Ord + Clone>(
    commits: impl IntoIterator<Item = (Id, Result<Commit, NonConventional>, HistoryEffect<Id>)>,
    stage: VersionStage,
    rules: &BumpRules,
) -> BumpReport<Id> {
    let (messages, effects): (Vec<_>, Vec<_>) = commits
        .into_iter()
        .map(|(id, msg, effect)| ((id, msg), effect))
        .unzip();
    let mut report = bump(messages, stage, rules);
    let mut corrected_entries = Vec::new();
    let mut chains = Vec::<Chain>::new();
    let mut positions = BTreeMap::<Id, Vec<Position>>::new();
    for (i, effect) in effects.into_iter().enumerate() {
        let c = &mut report.commits[i];
        let scored_revert = matches!(
            effect,
            HistoryEffect::Revert(RevertTarget::Unresolved)
                | HistoryEffect::RevertWithInstructions(RevertTarget::Unresolved)
        ) && c.bump != Bump::None
            && rules.revert_type_enabled()
            && c.commit
                .as_ref()
                .is_ok_and(|commit| commit.kind.eq_ignore_ascii_case("revert"));
        let origin = match effect {
            _ if scored_revert => Some(Origin::Change(i)),
            HistoryEffect::Revert(_)
            | HistoryEffect::UnscoredUnresolvedRevert {
                instructions: false,
            } => None,
            HistoryEffect::RevertWithInstructions(_)
            | HistoryEffect::UnscoredUnresolvedRevert { instructions: true }
            | HistoryEffect::CorrectedRevert { .. } => Some(Origin::RevertInstructions(i)),
            _ => Some(Origin::Change(i)),
        };
        // A rollback can both reverse an older contribution and introduce new
        // instructions. Later reverts must be able to reverse each independently.
        if let Some(original) = origin {
            positions.insert(
                c.id.clone(),
                vec![Position {
                    chain: chains.len(),
                    depth: 0,
                }],
            );
            chains.push(Chain {
                original,
                actions: Vec::new(),
            });
        }
        let target = match effect {
            HistoryEffect::Ordinary => continue,
            HistoryEffect::IgnoredMerge
            | HistoryEffect::OverrideOnly
            | HistoryEffect::ReleasedRevertOverrideOnly(_) => {
                c.rule = if matches!(effect, HistoryEffect::IgnoredMerge) {
                    Rule::IgnoredMerge
                } else {
                    Rule::OverrideOnly
                };
                if let HistoryEffect::ReleasedRevertOverrideOnly(target) = effect {
                    c.revert_target = Some(target);
                }
                c.bump = Bump::None;
                continue;
            }
            HistoryEffect::Revert(target) | HistoryEffect::RevertWithInstructions(target) => target,
            HistoryEffect::UnscoredUnresolvedRevert { .. } => RevertTarget::Unresolved,
            HistoryEffect::CorrectedRevert { target, dropped } => {
                let entry = if dropped {
                    (Bump::None, Rule::OverrideOnly)
                } else {
                    (c.bump, c.rule)
                };
                corrected_entries.push((i, entry));
                target
            }
        };

        if scored_revert {
            c.rule = Rule::UnresolvedRevertType;
            continue;
        }
        c.bump = Bump::None;
        let (target, introduced) = match target {
            RevertTarget::Unresolved => {
                c.rule = Rule::UnresolvedRevert;
                continue;
            }
            RevertTarget::Released(id) => {
                positions.entry(id.clone()).or_insert_with(|| {
                    chains.push(Chain {
                        original: Origin::Released,
                        actions: Vec::new(),
                    });
                    vec![Position {
                        chain: chains.len() - 1,
                        depth: 0,
                    }]
                });
                (id, Vec::new())
            }
            RevertTarget::InRange(id) => (id, Vec::new()),
            RevertTarget::Merge { id, introduced } => (id, introduced),
        };
        c.revert_target = Some(target.clone());
        c.rule = Rule::RevertNoEffect;

        // A second rollback of an already cancelled merge changes nothing,
        // even if an individual topic commit has since been restored.
        if !introduced.is_empty()
            && !positions.get(&target).is_some_and(|group| {
                group.iter().any(|p| {
                    let chain = &chains[p.chain];
                    chain.contains(p.depth, &target, &report) && chain.active(p.depth)
                })
            })
        {
            continue;
        }

        // A merge can bring both a contribution and reversals of it. Undo
        // their net effect once, starting at its earliest surviving action.
        let mut depths = BTreeMap::<usize, usize>::new();
        for member in std::iter::once(&target).chain(&introduced) {
            for p in positions.get(member).into_iter().flatten() {
                if chains[p.chain].contains(p.depth, member, &report) {
                    depths
                        .entry(p.chain)
                        .and_modify(|d| *d = (*d).min(p.depth))
                        .or_insert(p.depth);
                }
            }
        }

        for (index, depth) in depths {
            let chain = &mut chains[index];
            if !chain.active(depth) {
                continue;
            }
            // Reverting an older active action supersedes its restored suffix.
            if matches!(chain.original, Origin::Released) && chain.actions.len() % 2 == 1 {
                let patch = chain.actions[0];
                report.commits[patch].rule = Rule::Cancelled;
                report.commits[patch].cancelled_by = Some(report.commits[i].id.clone());
            }
            chain.actions.truncate(depth);
            chain.actions.push(i);
            if !matches!(chain.original, Origin::RevertInstructions(_)) {
                report.commits[i].rule = Rule::RevertInRange;
            }
            positions
                .entry(report.commits[i].id.clone())
                .or_default()
                .push(Position {
                    chain: index,
                    depth: depth + 1,
                });
        }
    }

    for chain in chains {
        if chain.actions.len() % 2 == 0 {
            continue;
        }
        let revert = chain.actions[0];
        match chain.original {
            Origin::Change(original) => {
                report.commits[original].rule = Rule::Cancelled;
                report.commits[original].bump = Bump::None;
                report.commits[original].instructions_active = false;
                report.commits[original].cancelled_by = Some(report.commits[revert].id.clone());
            }
            Origin::RevertInstructions(carrier) => {
                report.commits[carrier].instructions_active = false
            }
            Origin::Released => {
                // Only the surviving rollback of an already released change contributes a patch.
                let patch = &mut report.commits[revert];
                patch.rule = Rule::RevertReleased;
                patch.bump = Bump::Patch;
                patch.cancelled_by = None;
            }
        }
    }
    for (index, entry) in corrected_entries {
        let c = &mut report.commits[index];
        (c.bump, c.rule) = if c.instructions_active {
            entry
        } else {
            (Bump::None, Rule::Cancelled)
        };
    }
    report.bump = report
        .commits
        .iter()
        .map(|c| c.bump)
        .max()
        .unwrap_or_default();
    report
}
