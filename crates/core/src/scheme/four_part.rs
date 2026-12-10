use super::{ReleaseContext, ReleaseScheme, ReleaseVersionError, sealed};
use crate::{BuildChannel, Bump, CandidateChannel, Diagnostic, StableVersion, version::increment};
use std::borrow::Cow;

pub(super) struct FourPart;
impl sealed::Sealed for FourPart {}

fn split(version: &StableVersion) -> (&str, &str) {
    version.as_str().rsplit_once('.').unwrap()
}

impl ReleaseScheme for FourPart {
    fn parse_stable(&self, text: &str) -> Option<StableVersion> {
        StableVersion::parse_four_part(text)
    }

    fn ignored_tag(&self, text: &str) -> bool {
        self.parse_stable(text).is_none() && StableVersion::parse_release(text).is_some()
    }

    fn default_initial(&self) -> StableVersion {
        self.parse_stable("0.1.0.1").unwrap()
    }

    fn zero(&self) -> StableVersion {
        self.parse_stable("0.0.0.0").unwrap()
    }

    fn stable_example(&self) -> &'static str {
        "2.0.0.1"
    }

    fn prerelease_tag<'a>(&self, _text: &'a str) -> Option<Cow<'a, str>> {
        None
    }

    fn candidate_parts<'a>(
        &self,
        _text: &'a str,
    ) -> Option<(StableVersion, CandidateChannel, &'a str)> {
        None
    }

    fn next_release(
        &self,
        bump: Bump,
        baseline: Option<&StableVersion>,
        initial: &StableVersion,
        _context: ReleaseContext<'_>,
    ) -> Result<Option<StableVersion>, ReleaseVersionError> {
        if bump == Bump::None {
            return Ok(None);
        }
        let Some(baseline) = baseline else {
            return Ok(Some(initial.clone()));
        };
        let (base, revision) = split(baseline);
        let base = StableVersion::parse(base).unwrap().bumped(bump).unwrap();
        Ok(self.parse_stable(&format!("{base}.{}", increment(revision))))
    }

    fn validate_prerelease(
        &self,
        _channel: &BuildChannel,
        _base: Option<&StableVersion>,
    ) -> Result<(), Diagnostic> {
        Err(Diagnostic::new(
            "release.unsupported_prerelease",
            "The four-part version scheme does not support prereleases.",
            "Remove --prerelease or turn off the prerelease release instruction.",
        ))
    }

    fn validate_release_as(
        &self,
        version: &StableVersion,
        baseline: Option<&StableVersion>,
    ) -> Result<(), Diagnostic> {
        if let Some(baseline) = baseline {
            let revision = increment(split(baseline).1);
            if split(version).1 != revision {
                return Err(Diagnostic::new(
                    "release.invalid_override",
                    format!("Release-As {version} must increment the fourth part of {baseline}."),
                    format!("Set the fourth part to {revision}."),
                ));
            }
        }
        Ok(())
    }
}
