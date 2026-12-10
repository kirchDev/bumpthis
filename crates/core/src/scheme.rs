//! Built-in version schemes operate on release decisions and caller-supplied context.

use crate::{
    BuildChannel, Bump, CandidateChannel, Diagnostic, StableVersion, UtcDate, VersionStage,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::cmp::Ordering;

mod four_part;

#[cfg_attr(feature = "config-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VersionScheme {
    #[default]
    SemVer,
    CalVer,
    Pep440,
    #[serde(rename = "four-part")]
    FourPart,
    Sequential,
}

impl VersionScheme {
    pub(crate) const ALL: [Self; 5] = [
        Self::SemVer,
        Self::CalVer,
        Self::Pep440,
        Self::FourPart,
        Self::Sequential,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SemVer => "semver",
            Self::CalVer => "calver",
            Self::Pep440 => "pep440",
            Self::FourPart => "four-part",
            Self::Sequential => "sequential",
        }
    }

    pub fn implementation(self) -> &'static dyn ReleaseScheme {
        match self {
            Self::SemVer => &SemVer,
            Self::CalVer => &CalVer,
            Self::Pep440 => &pep440::Pep440,
            Self::FourPart => &four_part::FourPart,
            Self::Sequential => &sequential::Sequential,
        }
    }
}

mod pep440;
mod sequential;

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

    fn parse_initial(&self, text: &str) -> Option<StableVersion> {
        self.parse_stable(text)
    }

    fn default_initial(&self) -> StableVersion {
        StableVersion::parse("0.1.0").unwrap()
    }

    fn zero(&self) -> StableVersion {
        StableVersion::parse("0.0.0").unwrap()
    }

    fn stable_example(&self) -> &'static str {
        "2.0.0"
    }

    /// Keep reachable candidates and previews available to the prerelease counter.
    fn prerelease_tag<'a>(&self, text: &'a str) -> Option<Cow<'a, str>> {
        (crate::ReleaseVersion::parse_semver(text).is_some() || text.contains("-nightly."))
            .then_some(Cow::Borrowed(text))
    }

    fn ignored_tag(&self, _text: &str) -> bool {
        false
    }

    fn candidate_parts<'a>(
        &self,
        text: &'a str,
    ) -> Option<(StableVersion, CandidateChannel, &'a str)> {
        crate::candidate::candidate_parts(text)
    }

    fn validate_prerelease(
        &self,
        _channel: &BuildChannel,
        _base: Option<&StableVersion>,
    ) -> Result<(), Diagnostic> {
        Ok(())
    }

    fn validate_release_as(
        &self,
        _version: &StableVersion,
        _baseline: Option<&StableVersion>,
    ) -> Result<(), Diagnostic> {
        Ok(())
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
