use super::{ReleaseContext, ReleaseScheme, sealed};
use crate::{
    BuildChannel, Bump, CandidateChannel, Diagnostic, ReleaseVersionError, StableVersion,
    version::increment,
};
use std::borrow::Cow;

pub(super) struct Sequential;
impl sealed::Sealed for Sequential {}

impl ReleaseScheme for Sequential {
    fn parse_stable(&self, text: &str) -> Option<StableVersion> {
        (!text.is_empty()
            && text.bytes().all(|b| b.is_ascii_digit())
            && (text == "0" || !text.starts_with('0')))
        .then(|| StableVersion(text.to_owned()))
    }

    fn default_initial(&self) -> StableVersion {
        StableVersion("1".into())
    }

    fn zero(&self) -> StableVersion {
        StableVersion("0".into())
    }

    fn stable_example(&self) -> &'static str {
        "2"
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

    fn ignored_tag(&self, _text: &str) -> bool {
        true
    }

    fn validate_prerelease(
        &self,
        _channel: &BuildChannel,
        _base: Option<&StableVersion>,
    ) -> Result<(), Diagnostic> {
        Err(Diagnostic::new(
            "release.invalid_channel",
            "The sequential version scheme does not support prereleases.",
            "Remove --prerelease or the configured prerelease instruction, or choose a version scheme that supports this channel.",
        ))
    }

    fn next_release(
        &self,
        bump: Bump,
        baseline: Option<&StableVersion>,
        initial: &StableVersion,
        _context: ReleaseContext<'_>,
    ) -> Result<Option<StableVersion>, ReleaseVersionError> {
        Ok((bump != Bump::None).then(|| match baseline {
            Some(version) => StableVersion(increment(version.as_str())),
            None => initial.clone(),
        }))
    }

    fn bump_to(&self, _current: &StableVersion, _target: &StableVersion) -> Bump {
        Bump::Patch
    }
}
