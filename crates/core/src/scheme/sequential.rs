use super::{ReleaseContext, ReleaseScheme, sealed};
use crate::{
    BuildChannel, Bump, MissingReleaseDate, ReleaseVersion, StableVersion, version::increment,
};

pub(super) struct Sequential;
impl sealed::Sealed for Sequential {}

impl ReleaseScheme for Sequential {
    fn parse_stable(&self, text: &str) -> Option<StableVersion> {
        StableVersion::parse_sequential(text)
    }

    fn parse_release(&self, text: &str) -> Option<ReleaseVersion> {
        self.parse_stable(text).map(ReleaseVersion::from)
    }

    fn default_initial(&self) -> &'static str {
        "1"
    }

    fn unreleased_version(&self) -> &'static str {
        "0"
    }

    fn supports_prerelease(&self, _channel: &BuildChannel) -> bool {
        false
    }

    fn explains_incompatible_tags(&self) -> bool {
        true
    }

    fn next_release(
        &self,
        bump: Bump,
        baseline: Option<&StableVersion>,
        initial: &StableVersion,
        _context: ReleaseContext<'_>,
    ) -> Result<Option<StableVersion>, MissingReleaseDate> {
        Ok((bump != Bump::None).then(|| match baseline {
            Some(version) => self.parse_stable(&increment(version.as_str())).unwrap(),
            None => initial.clone(),
        }))
    }

    fn bump_to(&self, _current: &StableVersion, _target: &StableVersion) -> Bump {
        Bump::Patch
    }
}
