//! Attribute pending commits while the full release graph is still available.
use std::collections::{HashMap, HashSet};

use crate::Commit;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MergeStrategy {
    Merge,
    Squash,
    Rebase,
    #[default]
    Unknown,
}

impl MergeStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Default)]
struct PullGroup {
    pub title: Option<String>,
    pub strategy: MergeStrategy,
}

#[derive(Debug, Default)]
pub struct PullRequests {
    /// Commit ID to PR number and the evidence for membership.
    members: HashMap<String, (u64, &'static str)>,
    groups: HashMap<u64, PullGroup>,
    /// Nearest merge that first introduced each side commit, before path filtering.
    introduced_by: HashMap<String, String>,
}

fn pr_number(text: &str) -> Option<u64> {
    text.bytes().all(|b| b.is_ascii_digit()).then_some(())?;
    text.parse().ok().filter(|n| *n > 0)
}

fn merge_number(commit: &Commit) -> Option<u64> {
    if commit.parents.len() != 2 {
        return None;
    }
    let marker = commit.subject.strip_prefix("Merge pull request #")?;
    pr_number(marker.split_whitespace().next()?)
}

fn suffix(subject: &str) -> Option<(&str, u64)> {
    let (title, number) = subject.strip_suffix(')')?.rsplit_once(" (#")?;
    Some((title, pr_number(number)?))
}

fn trailer(message: &str) -> Option<u64> {
    let (_, block) = message.trim_end().rsplit_once("\n\n")?;
    let mut number = None;
    for line in block.lines() {
        let (key, value) = line.split_once(':')?;
        if key.eq_ignore_ascii_case("Pull-Request") {
            let value = pr_number(value.trim().strip_prefix('#')?)?;
            if number.is_some_and(|n| n != value) {
                return None;
            }
            number = Some(value);
        }
    }
    number
}

impl PullRequests {
    pub fn entry(&self, id: &str) -> Option<(u64, Option<&str>)> {
        let &(number, _) = self.members.get(id)?;
        Some((number, self.groups[&number].title.as_deref()))
    }

    /// Apply confirmed associations only to attribution, after bump decisions.
    pub fn refine(&mut self, commits: &[Commit], associations: HashMap<String, (u64, String)>) {
        if associations.is_empty() {
            return;
        }
        for (id, (number, title)) in associations {
            self.members.insert(id, (number, "GitHub association"));
            self.groups.entry(number).or_default().title = Some(title);
        }
        self.classify(commits);
    }

    fn classify(&mut self, commits: &[Commit]) {
        // Children precede their parents in this pass. A side inherits the PR
        // of its introducing merge unless it has an independent identity.
        for commit in commits.iter().rev() {
            if let Some(merge) = self.introduced_by.get(&commit.id)
                && let Some(&(number, _)) = self.members.get(merge)
                && self
                    .members
                    .get(&commit.id)
                    .is_none_or(|&(_, source)| source == "merge ancestry")
            {
                self.members
                    .insert(commit.id.clone(), (number, "merge ancestry"));
            }
            if let Some(&(number, _)) = self.members.get(&commit.id)
                && commit.parents.len() > 1
            {
                self.groups.entry(number).or_default().strategy = MergeStrategy::Merge;
            }
        }
        self.classify_linear(commits);
    }

    /// Multiple individually attributed commits on one first-parent chain are
    /// evidence of a rebase. A single association cannot distinguish a rebase
    /// from a squash unless its subject carries a squash marker.
    fn classify_linear(&mut self, commits: &[Commit]) {
        let mut chains = HashMap::<u64, Vec<&Commit>>::new();
        for commit in commits {
            if let Some((number, _)) = self.members.get(&commit.id) {
                chains.entry(*number).or_default().push(commit);
            }
        }
        for (number, members) in chains {
            let group = self.groups.entry(number).or_default();
            if matches!(group.strategy, MergeStrategy::Merge | MergeStrategy::Rebase) {
                continue;
            }
            group.strategy = MergeStrategy::Unknown;
            if let [commit] = members.as_slice() {
                if let Some((title, n)) = suffix(&commit.subject)
                    && n == number
                    && commit.parents.len() <= 1
                {
                    group.title.get_or_insert_with(|| title.to_owned());
                    group.strategy = MergeStrategy::Squash;
                }
            } else if members.iter().all(|c| c.parents.len() <= 1)
                && members
                    .windows(2)
                    .all(|pair| pair[1].parents.first() == Some(&pair[0].id))
            {
                group.strategy = MergeStrategy::Rebase;
            }
        }
    }

    pub fn attribution(&self, commit: &Commit) -> (Option<u64>, MergeStrategy, &'static str) {
        if let Some(&(number, evidence)) = self.members.get(&commit.id) {
            return (Some(number), self.groups[&number].strategy, evidence);
        }
        if commit.parents.len() > 1 {
            (None, MergeStrategy::Merge, "merge parents")
        } else {
            (None, MergeStrategy::Unknown, "none")
        }
    }
}

pub(super) fn detect(commits: &[Commit], head: Option<&str>) -> PullRequests {
    let mut pulls = PullRequests::default();
    let graph: HashMap<_, _> = commits.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut visited = HashSet::new();
    let mut stack = Vec::from_iter(head.map(|id| (id, None)));
    while let Some((id, enclosing)) = stack.pop() {
        let Some(commit) = graph.get(id) else {
            continue;
        };
        if !visited.insert(id) {
            continue;
        }
        if let Some(merge_id) = enclosing {
            pulls
                .introduced_by
                .insert(id.to_owned(), String::from(merge_id));
        }
        let merge = merge_number(commit);
        if let Some(number) = merge {
            pulls.members.insert(id.into(), (number, "merge subject"));
            pulls.groups.insert(
                number,
                PullGroup {
                    title: commit
                        .message
                        .lines()
                        .skip(1)
                        .map(str::trim)
                        .find(|s| !s.is_empty())
                        .map(String::from),
                    strategy: MergeStrategy::Merge,
                },
            );
        } else if let Some((_, number)) = suffix(&commit.subject) {
            pulls.members.insert(id.into(), (number, "subject suffix"));
        } else if let Some(number) = trailer(&commit.message) {
            pulls.members.insert(id.into(), (number, "PR trailer"));
        }

        // Visit the complete first-parent history before claiming newly introduced
        // side ancestry. Shared ancestors keep their original integration's owner.
        for (index, parent) in commit.parents.iter().enumerate().rev() {
            let group = if index == 0 { enclosing } else { Some(id) };
            stack.push((parent, group));
        }
    }
    pulls.classify(commits);
    pulls
}
