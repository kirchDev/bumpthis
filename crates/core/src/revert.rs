use std::collections::BTreeMap;

use crate::{Bump, BumpReport, BumpRules, Commit, NonConventional, Rule, VersionStage, bump};

/// Evidence from the history provider for a recognized revert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RevertTarget<Id> {
    Unresolved,
    InRange(Id),
    Released(Id),
}

pub enum HistoryEffect<Id> {
    Ordinary,
    IgnoredMerge,
    Revert(RevertTarget<Id>),
}

/// The original contribution and its current chain of successful reversals.
/// Actions at the same depth parity as the tip have an active effect.
#[derive(Default)]
struct Chain {
    original: Option<usize>,
    actions: Vec<usize>,
}

#[derive(Clone, Copy)]
struct Position {
    chain: usize,
    depth: usize,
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
    let mut chains = Vec::<Chain>::new();
    let mut positions = BTreeMap::<Id, Position>::new();
    for (i, effect) in effects.into_iter().enumerate() {
        let c = &mut report.commits[i];
        let target = match effect {
            HistoryEffect::Ordinary | HistoryEffect::IgnoredMerge => {
                if matches!(effect, HistoryEffect::IgnoredMerge) {
                    c.rule = Rule::IgnoredMerge;
                    c.bump = Bump::None;
                }
                positions.insert(
                    c.id.clone(),
                    Position {
                        chain: chains.len(),
                        depth: 0,
                    },
                );
                chains.push(Chain {
                    original: Some(i),
                    actions: Vec::new(),
                });
                continue;
            }
            HistoryEffect::Revert(target) => target,
        };

        c.bump = Bump::None;
        let (id, position) = match target {
            RevertTarget::Unresolved => {
                c.rule = Rule::UnresolvedRevert;
                continue;
            }
            RevertTarget::Released(id) => {
                let position = *positions.entry(id.clone()).or_insert_with(|| {
                    chains.push(Chain::default());
                    Position {
                        chain: chains.len() - 1,
                        depth: 0,
                    }
                });
                (id, Some(position))
            }
            RevertTarget::InRange(id) => {
                let position = positions.get(&id).copied();
                (id, position)
            }
        };
        c.revert_target = Some(id.clone());
        c.rule = Rule::RevertNoEffect;
        let Some(position) = position else { continue };
        let chain = &mut chains[position.chain];
        let depth = position.depth;
        if depth % 2 != chain.actions.len() % 2
            || (depth > 0
                && !chain
                    .actions
                    .get(depth - 1)
                    .is_some_and(|&j| report.commits[j].id == id))
        {
            continue;
        }

        // Reverting an older, active action replaces the suffix that had
        // restored it. A reference to that obsolete suffix can no longer act.
        if chain.original.is_none() && chain.actions.len() % 2 == 1 {
            let patch = chain.actions[0];
            report.commits[patch].rule = Rule::Cancelled;
            report.commits[patch].cancelled_by = Some(report.commits[i].id.clone());
        }
        chain.actions.truncate(depth);
        chain.actions.push(i);
        report.commits[i].rule = Rule::RevertInRange;
        positions.insert(
            report.commits[i].id.clone(),
            Position {
                chain: position.chain,
                depth: depth + 1,
            },
        );
    }

    for chain in chains {
        if chain.actions.len() % 2 == 0 {
            continue;
        }
        let revert = chain.actions[0];
        if let Some(original) = chain.original {
            report.commits[original].rule = Rule::Cancelled;
            report.commits[original].bump = Bump::None;
            report.commits[original].cancelled_by = Some(report.commits[revert].id.clone());
        } else {
            // The original was already released. Only its surviving rollback
            // contributes a new patch and an entry in this release.
            let patch = &mut report.commits[revert];
            patch.rule = Rule::RevertReleased;
            patch.bump = Bump::Patch;
            patch.cancelled_by = None;
        }
    }
    report.bump = report
        .commits
        .iter()
        .map(|c| c.bump)
        .max()
        .unwrap_or_default();
    report
}
