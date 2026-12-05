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
    let mut chains = Vec::<Chain>::new();
    let mut positions = BTreeMap::<Id, Vec<Position>>::new();
    for (i, effect) in effects.into_iter().enumerate() {
        let c = &mut report.commits[i];
        let target = match effect {
            HistoryEffect::Ordinary | HistoryEffect::IgnoredMerge | HistoryEffect::OverrideOnly => {
                if !matches!(effect, HistoryEffect::Ordinary) {
                    c.rule = if matches!(effect, HistoryEffect::OverrideOnly) {
                        Rule::OverrideOnly
                    } else {
                        Rule::IgnoredMerge
                    };
                    c.bump = Bump::None;
                }
                positions.insert(
                    c.id.clone(),
                    vec![Position {
                        chain: chains.len(),
                        depth: 0,
                    }],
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
        let (target, introduced) = match target {
            RevertTarget::Unresolved => {
                c.rule = Rule::UnresolvedRevert;
                continue;
            }
            RevertTarget::Released(id) => {
                positions.entry(id.clone()).or_insert_with(|| {
                    chains.push(Chain::default());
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

        let mut reversed = Vec::new();
        for (index, depth) in depths {
            let chain = &mut chains[index];
            if !chain.active(depth) {
                continue;
            }
            // Reverting an older active action supersedes its restored suffix.
            if chain.original.is_none() && chain.actions.len() % 2 == 1 {
                let patch = chain.actions[0];
                report.commits[patch].rule = Rule::Cancelled;
                report.commits[patch].cancelled_by = Some(report.commits[i].id.clone());
            }
            chain.actions.truncate(depth);
            chain.actions.push(i);
            reversed.push(Position {
                chain: index,
                depth: depth + 1,
            });
        }
        if !reversed.is_empty() {
            report.commits[i].rule = Rule::RevertInRange;
            positions.insert(report.commits[i].id.clone(), reversed);
        }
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
