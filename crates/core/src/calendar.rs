//! Calendar releases use the UTC date supplied by the caller.

use crate::{Bump, CalVerPattern, Prerelease, StableVersion, VersionScheme};
use std::str::FromStr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildChannel {
    Nightly,
    Snapshot,
    Candidate(crate::CandidateChannel),
}

impl FromStr for BuildChannel {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "nightly" => Ok(Self::Nightly),
            "snapshot" => Ok(Self::Snapshot),
            _ => text.parse().map(Self::Candidate),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UtcDate {
    pub(crate) year: u16,
    pub(crate) month: u8,
    pub(crate) day: u8,
}

impl std::fmt::Display for UtcDate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl FromStr for UtcDate {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = "expected a valid UTC date in YYYY-MM-DD format";
        let bytes = text.as_bytes();
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !bytes
                .iter()
                .enumerate()
                .all(|(i, b)| matches!(i, 4 | 7) || b.is_ascii_digit())
        {
            return Err(invalid);
        }
        let year: u16 = text[..4].parse().map_err(|_| invalid)?;
        let month: u8 = text[5..7].parse().map_err(|_| invalid)?;
        let day: u8 = text[8..].parse().map_err(|_| invalid)?;
        let last = match month {
            2 if leap(year) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => return Err(invalid),
        };
        if year < 1000 || day == 0 || day > last {
            return Err(invalid);
        }
        Ok(Self { year, month, day })
    }
}

impl UtcDate {
    pub(crate) fn iso_week(self) -> (u16, u8) {
        // The first ISO week contains January 4. Day zero is a Monday.
        fn year_start(year: u16) -> u32 {
            let previous = u32::from(year) - 1;
            365 * previous + previous / 4 - previous / 100 + previous / 400
        }
        fn first_monday(year: u16) -> u32 {
            let january_fourth = year_start(year) + 3;
            january_fourth - january_fourth % 7
        }
        let before_month = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        let day = year_start(self.year)
            + before_month[usize::from(self.month - 1)]
            + u32::from(self.month > 2 && leap(self.year))
            + u32::from(self.day - 1);
        let year = if day < first_monday(self.year) {
            self.year - 1
        } else if day >= first_monday(self.year + 1) {
            self.year + 1
        } else {
            self.year
        };
        (year, ((day - first_monday(year)) / 7 + 1) as u8)
    }

    /// Increment the highest released MICRO in this month, or start it at zero.
    pub fn next_calver(self, versions: impl Iterator<Item = impl AsRef<str>>) -> StableVersion {
        CalVerPattern::default()
            .advance(self, Bump::Patch, versions)
            .expect("a full year is always supported")
    }

    /// Reuse a nightly tagged at the target, otherwise advance the day's highest counter.
    pub fn nightly(self, base: &StableVersion, target: &str, tags: &[(String, String)]) -> String {
        VersionScheme::SemVer.implementation().prerelease(
            base,
            Prerelease::Nightly {
                date: self,
                target,
                tags,
            },
        )
    }

    pub(crate) fn spell_nightly(
        self,
        base: &StableVersion,
        target: &str,
        tags: &[(String, String)],
    ) -> String {
        let (number, metadata) = split_metadata(base.as_str());
        let prefix = format!(
            "{number}-nightly.{:04}{:02}{:02}.",
            self.year, self.month, self.day
        );
        let mut highest = None;
        let mut at_target = None;
        for (version, commit) in tags {
            let (version, build) = split_metadata(version);
            if let Some(metadata) = build.strip_prefix('+')
                && !crate::version::valid_build_metadata(metadata)
            {
                continue;
            }
            let Some(counter) = version.strip_prefix(&prefix) else {
                continue;
            };
            if counter.is_empty()
                || counter.starts_with('0')
                || !counter.bytes().all(|b| b.is_ascii_digit())
            {
                continue;
            }
            // Canonical positive decimal strings sort numerically by length, then digits.
            let priority = (counter.len(), counter);
            highest = highest.max(Some(priority));
            if commit == target {
                at_target = at_target.max(Some(priority));
            }
        }
        let counter = match (at_target, highest) {
            (Some((_, counter)), _) => counter.into(),
            (None, Some((_, counter))) => crate::version::increment(counter),
            (None, None) => "1".into(),
        };
        format!("{prefix}{counter}{metadata}")
    }
}

fn leap(year: u16) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

/// Compose a snapshot with the full Git object ID before any build metadata.
pub fn snapshot(base: &StableVersion, target: &str) -> String {
    VersionScheme::SemVer
        .implementation()
        .prerelease(base, Prerelease::Snapshot { target })
}

pub(crate) fn spell_snapshot(base: &StableVersion, target: &str) -> String {
    let (version, metadata) = split_metadata(base.as_str());
    format!("{version}-snapshot.g{target}{metadata}")
}

fn split_metadata(version: &str) -> (&str, &str) {
    version.split_at(version.find('+').unwrap_or(version.len()))
}
