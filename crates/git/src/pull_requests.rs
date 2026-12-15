//! Attribute pending commits while the full release graph is still available.
use std::collections::{HashMap, HashSet};

use crate::Commit;
use bumpthis_core::pull_request::{pr_number, pull_request_trailer, squash_suffix};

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

#[derive(Clone, Debug, Default)]
struct PullGroup {
    body: String,
    login: Option<String>,
    pub title: Option<String>,
    pub strategy: MergeStrategy,
}

#[derive(Clone, Debug, Default)]
pub struct PullRequests {
    parents: HashMap<String, Vec<String>>,
    order: Vec<String>,
    merge_branches: HashMap<String, String>,
    /// Commit ID to PR number and the evidence for membership.
    members: HashMap<String, (u64, &'static str)>,
    groups: HashMap<u64, PullGroup>,
    /// Nearest merge that first introduced each side commit, before path filtering.
    introduced_by: HashMap<String, String>,
    promotion_merges: HashSet<String>,
    promotion_numbers: HashSet<u64>,
}

fn merge_number(commit: &Commit) -> Option<u64> {
    if commit.parents.len() != 2 {
        return None;
    }
    let marker = commit.subject.strip_prefix("Merge pull request #")?;
    pr_number(marker.split_whitespace().next()?)
}

fn merge_branch(subject: &str) -> Option<&str> {
    if let Some(marker) = subject.strip_prefix("Merge pull request #") {
        let (_, source) = marker.split_once(" from ")?;
        return source
            .split_whitespace()
            .next()?
            .split_once('/')
            .map(|(_, branch)| branch);
    }
    if let Some(branch) = subject.strip_prefix("Merge branch '") {
        return branch.split_once('\'').map(|(branch, _)| branch);
    }
    let (source, _) = subject
        .strip_prefix("chore: merge ")?
        .split_once(" into ")?;
    Some(source)
}

pub(super) fn linear_marker(subject: &str, message: &str) -> Option<(u64, &'static str)> {
    squash_suffix(subject)
        .map(|(_, n)| (n, "subject suffix"))
        .or_else(|| pull_request_trailer(message).map(|n| (n, "PR trailer")))
}

impl PullRequests {
    pub(super) fn add_proposal(&mut self, number: u64, evidence: &'static str) {
        self.members.insert(String::new(), (number, evidence));
        self.groups.entry(number).or_default();
    }

    pub fn pending(&self, id: &str) -> bool {
        self.parents.contains_key(id)
    }

    /// Git proves a group through a classified PR or a merge's side ancestry
    /// minus everything already reachable from its first parent.
    pub fn proven_members<'a>(&'a self, id: &'a str) -> Option<HashSet<&'a str>> {
        let parents = self.parents.get(id)?;
        let number = self.members.get(id).and_then(|(number, _)| {
            (self.groups[number].strategy != MergeStrategy::Unknown).then_some(*number)
        });
        if number.is_none() && parents.len() < 2 {
            return None;
        }
        let mut members = HashSet::from([id]);
        if let Some(number) = number {
            members.extend(
                self.members
                    .iter()
                    .filter(|(_, (n, _))| *n == number)
                    .map(|(id, _)| id.as_str()),
            );
        }
        if parents.len() > 1 {
            let reachable = |roots: &'a [String]| {
                let mut seen = HashSet::new();
                let mut stack: Vec<_> = roots.iter().collect();
                while let Some(node) = stack.pop() {
                    if let Some(parents) = self.parents.get(node)
                        && seen.insert(node.as_str())
                    {
                        stack.extend(parents);
                    }
                }
                seen
            };
            let base = reachable(&parents[..1]);
            members.extend(reachable(&parents[1..]).difference(&base).copied());
        }
        Some(members)
    }

    pub fn introducing_merge(&self, id: &str) -> Option<&str> {
        self.introduced_by.get(id).map(String::as_str)
    }

    pub fn entry(&self, id: &str) -> Option<(u64, Option<&str>)> {
        let &(number, _) = self.members.get(id)?;
        Some((number, self.groups[&number].title.as_deref()))
    }

    pub fn body(&self, id: &str) -> Option<&str> {
        let (number, _) = self.members.get(id)?;
        Some(&self.groups.get(number)?.body)
    }

    pub fn login(&self, id: &str) -> Option<&str> {
        let (number, _) = self.members.get(id)?;
        self.groups.get(number)?.login.as_deref()
    }

    pub fn set_details(&mut self, number: u64, body: String, login: Option<String>) {
        let group = self.groups.entry(number).or_default();
        group.body = body;
        group.login = login.map(|login| format!("@{login}"));
    }

    pub fn merge_commits(&self) -> impl Iterator<Item = &str> {
        self.order
            .iter()
            .filter_map(|id| (self.parents[id].len() == 2).then_some(id.as_str()))
    }

    pub fn is_promotion_merge(&self, id: &str) -> bool {
        self.promotion_merges.contains(id)
    }

    pub fn is_promotion_number(&self, number: u64) -> bool {
        self.promotion_numbers.contains(&number)
    }

    /// Leave the membership used by corrections and version decisions intact.
    pub fn for_release_notes<'a>(
        &self,
        branches: &[String],
        heads: impl IntoIterator<Item = (&'a str, u64, &'a str)>,
    ) -> Option<Self> {
        if branches.is_empty() {
            return None;
        }
        let mut observed = HashMap::new();
        for (id, number, branch) in heads {
            let head = Some((number, branch));
            observed
                .entry(id)
                .and_modify(|previous| {
                    if *previous != head {
                        *previous = None;
                    }
                })
                .or_insert(head);
        }
        let promotions: Vec<_> = self
            .merge_commits()
            .filter_map(|id| {
                let head = observed.get(id).and_then(Option::as_ref);
                let branch = head
                    .map(|&(_, branch)| branch)
                    .or_else(|| self.merge_branches.get(id).map(String::as_str))?;
                if !branches.iter().any(|name| name == branch) {
                    return None;
                }
                let number = head.map(|&(number, _)| number).or_else(|| {
                    self.members.get(id).and_then(|&(number, source)| {
                        (source != "merge ancestry").then_some(number)
                    })
                })?;
                Some((id, number))
            })
            .collect();
        if promotions.is_empty() {
            return None;
        }
        let mut notes = self.clone();
        for (id, number) in promotions {
            notes.promotion_merges.insert(id.to_owned());
            notes.promotion_numbers.insert(number);
            notes.groups.entry(number).or_default();
            notes
                .members
                .insert(id.to_owned(), (number, "promotion merge"));
        }
        notes.inherit_release_notes();
        Some(notes)
    }

    pub fn refine_release_notes(&mut self, associations: HashMap<String, (u64, String)>) {
        for (id, (number, title)) in associations {
            if !self.is_promotion_merge(&id) && !self.is_promotion_number(number) {
                self.members.insert(id, (number, "GitHub association"));
                self.groups.entry(number).or_default().title = Some(title);
            }
        }
        self.inherit_release_notes();
    }

    fn inherit_release_notes(&mut self) {
        self.members
            .retain(|_, (_, source)| *source != "merge ancestry");
        for id in self.order.iter().rev() {
            if !self.promotion_merges.contains(id)
                && let Some(merge) = self.introduced_by.get(id)
                && let Some(&(number, _)) = self.members.get(merge)
            {
                self.members
                    .entry(id.clone())
                    .or_insert((number, "merge ancestry"));
            }
        }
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
                if let Some((title, n)) = squash_suffix(&commit.subject)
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
    let mut pulls = PullRequests {
        parents: commits
            .iter()
            .map(|c| (c.id.clone(), c.parents.clone()))
            .collect(),
        order: commits.iter().map(|c| c.id.clone()).collect(),
        ..Default::default()
    };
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
        if commit.parents.len() == 2
            && let Some(branch) = merge_branch(&commit.subject)
        {
            pulls
                .merge_branches
                .insert(id.to_owned(), branch.to_owned());
        }
        let merge = merge_number(commit);
        if let Some(number) = merge {
            pulls.members.insert(id.into(), (number, "merge subject"));
            pulls.groups.insert(
                number,
                PullGroup {
                    body: commit.message.clone(),
                    login: None,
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
        } else if let Some(marker) = linear_marker(&commit.subject, &commit.message) {
            pulls.members.insert(id.into(), marker);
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
