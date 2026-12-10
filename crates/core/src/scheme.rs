//! Built-in version schemes operate on release decisions and caller-supplied context.

mod sequential;

use crate::{
    BuildChannel, Bump, CandidateChannel, ReleaseVersion, StableVersion, UtcDate, VersionStage,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[cfg_attr(feature = "config-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VersionScheme {
    #[default]
    SemVer,
    CalVer,
    Sequential,
}

impl VersionScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SemVer => "semver",
            Self::CalVer => "calver",
            Self::Sequential => "sequential",
        }
    }

    pub fn implementation(self) -> &'static dyn ReleaseScheme {
        match self {
            Self::SemVer => &SemVer,
            Self::CalVer => &CalVer,
            Self::Sequential => &sequential::Sequential,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct ReleaseContext<'a> {
    pub date: Option<UtcDate>,
    pub tags: &'a [(String, String)],
}

#[derive(Debug)]
pub struct MissingReleaseDate;

pub enum Prerelease<'a> {
    Candidate {
        channel: &'a CandidateChannel,
        previous: Option<(&'a str, bool)>,
    },
    Nightly {
        date: UtcDate,
        target: &'a str,
        tags: &'a [(String, String)],
    },
    Snapshot {
        target: &'a str,
    },
}

/// A built-in scheme's arithmetic, precedence and version text.
pub trait ReleaseScheme: sealed::Sealed {
    fn parse_stable(&self, text: &str) -> Option<StableVersion> {
        StableVersion::parse(text)
    }

    fn parse_release(&self, text: &str) -> Option<ReleaseVersion> {
        ReleaseVersion::parse(text)
    }

    fn default_initial(&self) -> &'static str {
        "0.1.0"
    }

    fn unreleased_version(&self) -> &'static str {
        "0.0.0"
    }

    fn supports_prerelease(&self, _channel: &BuildChannel) -> bool {
        true
    }

    fn explains_incompatible_tags(&self) -> bool {
        false
    }

    /// Does a nonempty stable release decision need a date?
    fn needs_date(&self) -> bool {
        false
    }

    fn next_release(
        &self,
        bump: Bump,
        baseline: Option<&StableVersion>,
        initial: &StableVersion,
        context: ReleaseContext<'_>,
    ) -> Result<Option<StableVersion>, MissingReleaseDate>;

    fn compare(&self, left: &StableVersion, right: &StableVersion) -> Ordering {
        left.compare_numbers(right)
    }

    fn version_text<'a>(&self, version: &'a StableVersion) -> &'a str {
        version.as_str()
    }

    fn major_identifier<'a>(&self, version: &'a StableVersion) -> &'a str {
        version.as_str().split('.').next().unwrap()
    }

    fn stage(&self, version: &StableVersion) -> VersionStage {
        if self.major_identifier(version) == "0" {
            VersionStage::BelowOne
        } else {
            VersionStage::OneAndAbove
        }
    }

    fn bump_to(&self, current: &StableVersion, target: &StableVersion) -> Bump {
        let mut current = current.as_str().split(['.', '+']);
        let mut target = target.as_str().split(['.', '+']);
        if current.next() != target.next() {
            Bump::Major
        } else if current.next() != target.next() {
            Bump::Minor
        } else {
            Bump::Patch
        }
    }

    fn highest_candidate<'a>(
        &self,
        base: &StableVersion,
        channel: &CandidateChannel,
        tags: &'a [(String, String)],
    ) -> Option<(&'a str, &'a str)> {
        crate::candidate::find_candidate(base, channel, tags)
    }

    fn prerelease(&self, base: &StableVersion, prerelease: Prerelease<'_>) -> String {
        match prerelease {
            Prerelease::Candidate { channel, previous } => {
                crate::candidate::spell_candidate(base, channel, previous)
            }
            Prerelease::Nightly { date, target, tags } => date.spell_nightly(base, target, tags),
            Prerelease::Snapshot { target } => crate::calendar::spell_snapshot(base, target),
        }
    }
}

mod sealed {
    pub trait Sealed {}
}

struct SemVer;
impl sealed::Sealed for SemVer {}

impl ReleaseScheme for SemVer {
    fn next_release(
        &self,
        bump: Bump,
        baseline: Option<&StableVersion>,
        initial: &StableVersion,
        _context: ReleaseContext<'_>,
    ) -> Result<Option<StableVersion>, MissingReleaseDate> {
        Ok(match baseline {
            Some(version) => version.bumped(bump),
            None => (bump != Bump::None).then(|| initial.clone()),
        })
    }
}

pub(crate) struct CalVer;
impl sealed::Sealed for CalVer {}

impl CalVer {
    pub(crate) fn next_in_month(
        date: UtcDate,
        versions: impl Iterator<Item = impl AsRef<str>>,
    ) -> StableVersion {
        let month = format!("{}.{}.", date.year, date.month);
        versions
            .filter(|v| v.as_ref().starts_with(&month))
            .filter_map(|v| StableVersion::parse(v.as_ref()))
            .max_by(|a, b| Self.compare(a, b))
            .and_then(|v| v.bumped(Bump::Patch))
            .unwrap_or_else(|| StableVersion::parse(&format!("{month}0")).unwrap())
    }
}

impl ReleaseScheme for CalVer {
    fn needs_date(&self) -> bool {
        true
    }

    fn next_release(
        &self,
        bump: Bump,
        _baseline: Option<&StableVersion>,
        _initial: &StableVersion,
        context: ReleaseContext<'_>,
    ) -> Result<Option<StableVersion>, MissingReleaseDate> {
        if bump == Bump::None {
            return Ok(None);
        }
        let date = context.date.ok_or(MissingReleaseDate)?;
        Ok(Some(Self::next_in_month(
            date,
            context.tags.iter().map(|(version, _)| version),
        )))
    }
}
