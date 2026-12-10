use super::{Prerelease, ReleaseContext, ReleaseScheme, sealed};
use crate::{BuildChannel, Bump, CandidateChannel, Diagnostic, ReleaseVersionError, StableVersion};
use std::{borrow::Cow, cmp::Ordering};

pub(super) struct Pep440;
impl sealed::Sealed for Pep440 {}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Alpha,
    Beta,
    Candidate,
    Final,
    Post,
}

impl Phase {
    fn spelling(self) -> &'static str {
        match self {
            Self::Alpha => "a",
            Self::Beta => "b",
            Self::Candidate => "rc",
            Self::Final => "",
            Self::Post => ".post",
        }
    }
}

struct Parts<'a> {
    release: [&'a str; 3],
    phase: Phase,
    counter: &'a str,
}

fn number(text: &str) -> Option<(&str, &str)> {
    let end = text.bytes().take_while(u8::is_ascii_digit).count();
    (end > 0).then(|| text.split_at(end))
}

fn normalized(number: &str) -> &str {
    let digits = number.trim_start_matches('0');
    if digits.is_empty() { "0" } else { digits }
}

fn numeric_key(number: &str) -> (usize, &str) {
    (number.len(), number)
}

impl<'a> Parts<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let (major, text) = number(text)?;
        let (minor, text) = number(text.strip_prefix('.')?)?;
        let (patch, suffix) = number(text.strip_prefix('.')?)?;
        let release = [major, minor, patch].map(normalized);
        let (phase, counter) = match suffix {
            "" => (Phase::Final, ""),
            suffix => {
                let label = suffix.strip_prefix(['-', '_', '.']).unwrap_or(suffix);
                if suffix.starts_with('-')
                    && label.bytes().all(|b| b.is_ascii_digit())
                    && !label.is_empty()
                {
                    (Phase::Post, normalized(label))
                } else {
                    let end = label.bytes().take_while(u8::is_ascii_alphabetic).count();
                    let (label, counter) = label.split_at(end);
                    let phase = match label.to_ascii_lowercase().as_str() {
                        "a" | "alpha" => Phase::Alpha,
                        "b" | "beta" => Phase::Beta,
                        "rc" | "c" | "pre" | "preview" => Phase::Candidate,
                        "post" | "rev" | "r" => Phase::Post,
                        _ => return None,
                    };
                    let counter = counter.strip_prefix(['-', '_', '.']).unwrap_or(counter);
                    if !counter.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    (phase, normalized(counter))
                }
            }
        };
        Some(Self {
            release,
            phase,
            counter,
        })
    }

    fn canonical(&self) -> String {
        format!(
            "{}{}{}",
            self.release.join("."),
            self.phase.spelling(),
            self.counter
        )
    }

    fn key(&self) -> ([(usize, &str); 3], Phase, (usize, &str)) {
        (
            self.release.map(numeric_key),
            self.phase,
            numeric_key(self.counter),
        )
    }

    fn is_candidate(&self) -> bool {
        self.phase < Phase::Final
    }
}

fn candidate_parts(text: &str) -> Option<(StableVersion, CandidateChannel, &str)> {
    let parts = Parts::parse(text)?;
    parts.is_candidate().then(|| {
        (
            StableVersion(parts.release.join(".")),
            parts.phase.spelling().parse().unwrap(),
            parts.counter,
        )
    })
}

impl ReleaseScheme for Pep440 {
    fn parse_stable(&self, text: &str) -> Option<StableVersion> {
        let parts = Parts::parse(text)?;
        (!parts.is_candidate()).then(|| StableVersion(parts.canonical()))
    }

    fn parse_initial(&self, text: &str) -> Option<StableVersion> {
        (Parts::parse(text)?.phase == Phase::Final).then(|| StableVersion(text.to_owned()))
    }

    fn stable_example(&self) -> &'static str {
        "2.0.0 or 2.0.0.post1"
    }

    fn prerelease_tag<'a>(&self, text: &'a str) -> Option<Cow<'a, str>> {
        let parts = Parts::parse(text)?;
        parts.is_candidate().then(|| Cow::Owned(parts.canonical()))
    }

    fn candidate_parts<'a>(
        &self,
        text: &'a str,
    ) -> Option<(StableVersion, CandidateChannel, &'a str)> {
        candidate_parts(text)
    }

    fn ignored_tag(&self, text: &str) -> bool {
        text.strip_prefix(['v', 'V'])
            .unwrap_or(text)
            .starts_with(|c: char| c.is_ascii_digit())
    }

    fn next_release(
        &self,
        bump: Bump,
        baseline: Option<&StableVersion>,
        initial: &StableVersion,
        _context: ReleaseContext<'_>,
    ) -> Result<Option<StableVersion>, ReleaseVersionError> {
        Ok(match baseline {
            Some(version) => {
                let base = version
                    .as_str()
                    .split_once(".post")
                    .map_or(version.as_str(), |(base, _)| base);
                StableVersion::parse(base).and_then(|base| base.bumped(bump))
            }
            None if bump != Bump::None => self.parse_stable(initial.as_str()),
            None => None,
        })
    }

    fn compare(&self, left: &StableVersion, right: &StableVersion) -> Ordering {
        let parts = |v| Parts::parse(v).expect("validated PEP 440 version or numeric range bound");
        parts(left.as_str()).key().cmp(&parts(right.as_str()).key())
    }

    fn bump_to(&self, current: &StableVersion, target: &StableVersion) -> Bump {
        let parts = |v| Parts::parse(v).expect("validated PEP 440 version").release;
        let [major, minor, _] = parts(current.as_str());
        let [next_major, next_minor, _] = parts(target.as_str());
        if major != next_major {
            Bump::Major
        } else if minor != next_minor {
            Bump::Minor
        } else {
            Bump::Patch
        }
    }

    fn validate_prerelease(
        &self,
        channel: &BuildChannel,
        base: Option<&StableVersion>,
    ) -> Result<(), Diagnostic> {
        if let Some(base) = base
            && base.as_str().contains(".post")
        {
            return Err(Diagnostic::new(
                "release.invalid_channel",
                format!("The pep440 scheme cannot create a candidate for post release {base}."),
                "Omit --prerelease or choose a final version as the candidate base.",
            ));
        }
        if matches!(channel, BuildChannel::Candidate(c) if matches!(c.as_str(), "a" | "b" | "rc")) {
            return Ok(());
        }
        let channel = match channel {
            BuildChannel::Nightly => "nightly",
            BuildChannel::Snapshot => "snapshot",
            BuildChannel::Candidate(channel) => channel.as_str(),
        };
        Err(Diagnostic::new(
            "release.invalid_channel",
            format!("The pep440 scheme does not support the '{channel}' prerelease channel."),
            "Choose --prerelease a, b or rc, or omit --prerelease for a final version.",
        ))
    }

    fn highest_candidate<'a>(
        &self,
        base: &StableVersion,
        channel: &CandidateChannel,
        tags: &'a [(String, String)],
    ) -> Option<(&'a str, &'a str)> {
        tags.iter()
            .filter_map(|(tag, commit)| {
                let (tag_base, tag_channel, counter) = candidate_parts(tag)?;
                (tag_base == *base && tag_channel == *channel).then_some((counter, commit.as_str()))
            })
            .max_by_key(|(counter, _)| numeric_key(counter))
    }

    fn prerelease(&self, base: &StableVersion, prerelease: Prerelease<'_>) -> String {
        let Prerelease::Candidate { channel, previous } = prerelease else {
            unreachable!("validated PEP 440 prerelease channel");
        };
        let counter = crate::candidate::candidate_counter(previous);
        format!("{base}{}{counter}", channel.as_str())
    }
}
