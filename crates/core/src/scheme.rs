//! Built-in version schemes operate on release decisions and caller-supplied context.

use crate::{Bump, CalVerPattern, CandidateChannel, StableVersion, UtcDate, VersionStage};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[cfg_attr(feature = "config-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VersionScheme {
    #[default]
    SemVer,
    CalVer,
}

impl VersionScheme {
    pub fn with_pattern(self, pattern: &CalVerPattern) -> &dyn ReleaseScheme {
        match self {
            Self::SemVer => &SemVer,
            Self::CalVer => pattern,
        }
    }

    pub fn implementation(self) -> &'static dyn ReleaseScheme {
        self.with_pattern(&CalVerPattern::DEFAULT)
    }
}

#[derive(Clone, Copy, Default)]
pub struct ReleaseContext<'a> {
    pub date: Option<UtcDate>,
    pub tags: &'a [(String, String)],
}

#[derive(Debug)]
pub enum ReleaseVersionError {
    MissingDate,
    ShortYear(UtcDate),
}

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
    /// Does a nonempty stable release decision need a date?
    fn needs_date(&self) -> bool {
        false
    }

    fn parse_stable(&self, text: &str) -> Option<StableVersion> {
        StableVersion::parse(text)
    }

    fn next_release(
        &self,
        bump: Bump,
        baseline: Option<&StableVersion>,
        initial: &StableVersion,
        context: ReleaseContext<'_>,
    ) -> Result<Option<StableVersion>, ReleaseVersionError>;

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
        crate::candidate::find_candidate(base, channel, tags, |text| self.parse_stable(text))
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

pub(crate) mod sealed {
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
    ) -> Result<Option<StableVersion>, ReleaseVersionError> {
        Ok(match baseline {
            Some(version) => version.bumped(bump),
            None => (bump != Bump::None).then(|| initial.clone()),
        })
    }
}
