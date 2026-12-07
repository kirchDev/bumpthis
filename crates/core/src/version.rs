//! Stable release versions and maintenance ranges.

use crate::{Bump, VersionStage};
use std::{cmp::Ordering, fmt};

/// A stable SemVer version, preserving build metadata and arbitrary-length numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StableVersion(String);

impl StableVersion {
    pub fn parse(text: &str) -> Option<Self> {
        let (core, build) = text
            .split_once('+')
            .map_or((text, None), |(c, b)| (c, Some(b)));
        if let Some(build) = build
            && !valid_build_metadata(build)
        {
            return None;
        }
        let numbers = core.split('.');
        (numbers.clone().count() == 3
            && numbers.into_iter().all(|n| {
                !n.is_empty()
                    && n.bytes().all(|b| b.is_ascii_digit())
                    && (n == "0" || !n.starts_with('0'))
            }))
        .then(|| Self(text.to_owned()))
    }

    /// Compare versions ignoring build metadata.
    pub fn precedence(&self, other: &Self) -> Ordering {
        fn numbers(version: &str) -> impl Iterator<Item = (usize, &str)> {
            version
                .split('+')
                .next()
                .unwrap()
                .split('.')
                .map(|n| (n.len(), n))
        }
        numbers(&self.0).cmp(numbers(&other.0))
    }

    /// Release impact of advancing to a known stable target.
    pub fn bump_to(&self, target: &Self) -> Bump {
        let mut current = self.as_str().split(['.', '+']);
        let mut next = target.as_str().split(['.', '+']);
        if current.next() != next.next() {
            Bump::Major
        } else if current.next() != next.next() {
            Bump::Minor
        } else {
            Bump::Patch
        }
    }

    pub fn stage(&self) -> VersionStage {
        if self.0.starts_with("0.") {
            VersionStage::BelowOne
        } else {
            VersionStage::OneAndAbove
        }
    }

    /// Increment the chosen field at any precision, dropping build metadata.
    pub fn bumped(&self, bump: Bump) -> Option<Self> {
        let field = match bump {
            Bump::None => return None,
            Bump::Major => 0,
            Bump::Minor => 1,
            Bump::Patch => 2,
        };
        let core = self.0.split('+').next().unwrap();
        let mut parts: Vec<_> = core.split('.').collect();
        let number = parts[field];
        let next = increment(number);
        parts[field] = &next;
        parts[field + 1..].fill("0");
        Some(Self(parts.join(".")))
    }

    /// Select the first release version or increment the released baseline.
    pub fn next_release(baseline: Option<&Self>, initial: &Self, bump: Bump) -> Option<Self> {
        match baseline {
            Some(version) => version.bumped(bump),
            None => (bump != Bump::None).then(|| initial.clone()),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for StableVersion {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for StableVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Half-open interval of stable releases, compared by SemVer precedence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionLine {
    lower: StableVersion,
    upper: StableVersion,
}

impl VersionLine {
    pub fn parse(text: &str) -> Option<Self> {
        let (lower, upper) = text
            .trim()
            .strip_prefix('[')?
            .strip_suffix(')')?
            .split_once(',')?;
        let bound = |text: &str| {
            let mut version = StableVersion::parse(text.trim())?;
            // Build metadata has no effect on interval membership or equality.
            if let Some(end) = version.0.find('+') {
                version.0.truncate(end);
            }
            Some(version)
        };
        let lower = bound(lower)?;
        let upper = bound(upper)?;
        lower
            .precedence(&upper)
            .is_lt()
            .then_some(Self { lower, upper })
    }

    pub fn contains(&self, version: &StableVersion) -> bool {
        !version.precedence(&self.lower).is_lt() && version.precedence(&self.upper).is_lt()
    }
}

impl fmt::Display for VersionLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}, {})", self.lower, self.upper)
    }
}

pub(crate) fn increment(number: &str) -> String {
    let prefix = number.trim_end_matches('9');
    let mut next = String::new();
    if let Some((last, rest)) = prefix.as_bytes().split_last() {
        next.push_str(str::from_utf8(rest).unwrap());
        next.push(char::from(last + 1));
    } else {
        next.push('1');
    }
    next.extend(std::iter::repeat_n('0', number.len() - prefix.len()));
    next
}

pub(crate) fn valid_build_metadata(build: &str) -> bool {
    build
        .split('.')
        .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}
