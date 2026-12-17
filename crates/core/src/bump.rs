use std::collections::BTreeMap;

use crate::{Commit, NonConventional};

/// Ordered by release impact, so ties never depend on input order.
#[cfg_attr(feature = "config-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bump {
    #[default]
    None,
    Patch,
    Minor,
    Major,
}

impl std::fmt::Display for Bump {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::None => "none",
            Self::Patch => "patch",
            Self::Minor => "minor",
            Self::Major => "major",
        })
    }
}

/// The current version's position relative to 1.0.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionStage {
    BelowOne,
    OneAndAbove,
}

#[derive(Clone, Debug)]
pub struct BumpRules {
    types: BTreeMap<String, Bump>,
    pub breaking: Bump,
    /// Select minor for any breaking change below 1.0.0.
    pub breaking_as_minor_before_one: bool,
    /// Select patch for a non-breaking feat below 1.0.0.
    pub feature_as_patch_before_one: bool,
}

impl Default for BumpRules {
    fn default() -> Self {
        Self {
            breaking: Bump::Major,
            breaking_as_minor_before_one: true,
            feature_as_patch_before_one: false,
            types: [
                ("feat", Bump::Minor),
                ("fix", Bump::Patch),
                ("perf", Bump::Patch),
            ]
            .map(|(kind, bump)| (kind.to_owned(), bump))
            .into(),
        }
    }
}

impl BumpRules {
    /// Add or replace the case-insensitive mapping for a commit type.
    pub fn set_type_bump(&mut self, kind: &str, bump: Bump) {
        self.types.insert(kind.to_lowercase(), bump);
    }

    pub(crate) fn revert_type_enabled(&self) -> bool {
        self.types
            .get("revert")
            .is_some_and(|&bump| bump != Bump::None)
    }

    /// Classify a single prospective commit using the same rules as a release.
    pub fn classify(&self, commit: &Commit, stage: VersionStage) -> (Bump, Rule) {
        let below_one = stage == VersionStage::BelowOne;
        if commit.breaking {
            return if below_one && self.breaking_as_minor_before_one {
                (Bump::Minor, Rule::BreakingBeforeOne)
            } else {
                (self.breaking, Rule::BreakingChange)
            };
        }
        let kind = commit.kind.to_lowercase();
        if below_one && self.feature_as_patch_before_one && kind == "feat" {
            return (Bump::Patch, Rule::FeatureBeforeOne);
        }
        match self.types.get(&kind) {
            Some(&bump) => (bump, Rule::Type),
            None => (Bump::None, Rule::UnmappedType),
        }
    }
}

/// The rule that selected a commit's bump, including a decision to skip it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    BreakingChange,
    BreakingBeforeOne,
    FeatureBeforeOne,
    Type,
    UnmappedType,
    NonConventional,
    PluginIgnored,
    IgnoredMerge,
    OverrideOnly,
    CommitOverride,
    ReplacedByOverride,
    ReplacedByChangeset,
    Cancelled,
    RevertInRange,
    RevertReleased,
    RevertNoEffect,
    UnresolvedRevert,
    UnresolvedRevertType,
}

impl Rule {
    pub fn as_str(self) -> &'static str {
        match self {
            Rule::BreakingChange => "breaking change",
            Rule::BreakingBeforeOne => "breaking change before 1.0.0",
            Rule::FeatureBeforeOne => "feature before 1.0.0",
            Rule::Type => "type mapping",
            Rule::UnmappedType => "unmapped type",
            Rule::PluginIgnored => "ignored by commit rule plugin",
            Rule::NonConventional => "non-conventional",
            Rule::CommitOverride => "commit override",
            Rule::ReplacedByChangeset => "replaced by change file",
            Rule::ReplacedByOverride => "replaced by commit override",
            Rule::OverrideOnly => "release override outside component paths",
            Rule::IgnoredMerge => "ignored merge",
            Rule::Cancelled => "cancelled by revert",
            Rule::RevertInRange => "revert within release range",
            Rule::RevertReleased => "revert of released change",
            Rule::RevertNoEffect => "revert has no effect",
            Rule::UnresolvedRevert => "unresolved revert target",
            Rule::UnresolvedRevertType => "unresolved revert target, type mapping",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDecision<Id> {
    pub id: Id,
    pub plugin: Option<String>,
    pub commit: Result<Commit, NonConventional>,
    pub bump: Bump,
    pub rule: Rule,
    /// Full ID of the resolved target, including an ineffectual revert's target.
    pub revert_target: Option<Id>,
    /// Direct revert that removed this contribution from the pending release.
    pub cancelled_by: Option<Id>,
    /// Whether a release instruction carried by this commit survives later reversals.
    pub instructions_active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BumpReport<Id> {
    pub bump: Bump,
    /// All input commits, in their original order.
    pub commits: Vec<CommitDecision<Id>>,
}

impl<Id> BumpReport<Id> {
    /// Surviving entries, before any presentation-specific type filter.
    pub fn release_commits(&self) -> impl Iterator<Item = &CommitDecision<Id>> {
        self.commits.iter().filter(|c| {
            !matches!(
                c.rule,
                Rule::PluginIgnored
                    | Rule::IgnoredMerge
                    | Rule::OverrideOnly
                    | Rule::ReplacedByChangeset
                    | Rule::ReplacedByOverride
                    | Rule::Cancelled
                    | Rule::RevertInRange
                    | Rule::RevertNoEffect
                    | Rule::UnresolvedRevert
            )
        })
    }
}

/// Derive the highest release impact while retaining the evidence for each decision.
pub fn bump<Id>(
    commits: impl IntoIterator<Item = (Id, Result<Commit, NonConventional>)>,
    stage: VersionStage,
    rules: &BumpRules,
) -> BumpReport<Id> {
    let mut report = BumpReport {
        bump: Bump::None,
        commits: Vec::new(),
    };
    for (id, commit) in commits {
        let (bump, rule) = match &commit {
            Err(_) => (Bump::None, Rule::NonConventional),
            Ok(c) => rules.classify(c, stage),
        };
        report.bump = report.bump.max(bump);
        report.commits.push(CommitDecision {
            id,
            plugin: None,
            commit,
            bump,
            rule,
            revert_target: None,
            cancelled_by: None,
            instructions_active: true,
        });
    }
    report
}
