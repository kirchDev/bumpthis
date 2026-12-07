//! Numbered release candidates keep the stable baseline separate from the published version.
use crate::StableVersion;
use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CandidateChannel(String);

impl std::str::FromStr for CandidateChannel {
    type Err = &'static str;
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.is_empty()
            || matches!(text, "nightly" | "snapshot")
            || !text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || (text.len() > 1 && text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("expected a SemVer channel identifier such as rc or beta");
        }
        Ok(Self(text.into()))
    }
}

impl CandidateChannel {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The versions the managed release writer can put in manifests and dated notes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseVersion(String);

impl From<StableVersion> for ReleaseVersion {
    fn from(version: StableVersion) -> Self {
        Self(version.as_str().into())
    }
}

impl ReleaseVersion {
    pub fn parse(text: &str) -> Option<Self> {
        if StableVersion::parse(text).is_none() {
            candidate_parts(text)?;
        }
        Some(Self(text.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn candidate_channel(&self) -> Option<CandidateChannel> {
        Some(candidate_parts(&self.0)?.1)
    }

    pub fn candidate_base(&self) -> Option<StableVersion> {
        Some(candidate_parts(&self.0)?.0)
    }
}

impl AsRef<str> for ReleaseVersion {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ReleaseVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn candidate_parts(text: &str) -> Option<(StableVersion, CandidateChannel, &str)> {
    let (version, metadata) = text.split_at(text.find('+').unwrap_or(text.len()));
    let (base, pre) = version.split_once('-')?;
    let (channel, counter) = pre.split_once('.')?;
    if counter.is_empty()
        || counter.starts_with('0')
        || !counter.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((
        StableVersion::parse(&format!("{base}{metadata}"))?,
        channel.parse().ok()?,
        counter,
    ))
}

/// Match the component's reachable tags, comparing decimal counters at arbitrary precision.
pub fn highest_candidate<'a>(
    base: &StableVersion,
    channel: &CandidateChannel,
    tags: &'a [(String, String)],
) -> Option<(&'a str, &'a str)> {
    tags.iter()
        .filter_map(|(tag, commit)| {
            let (tag_base, tag_channel, counter) = candidate_parts(tag)?;
            (tag_base == *base && tag_channel == *channel).then_some((counter, commit.as_str()))
        })
        .max_by_key(|(counter, _)| (counter.len(), *counter))
}

pub fn candidate_version(
    base: &StableVersion,
    channel: &CandidateChannel,
    previous: Option<(&str, bool)>,
) -> String {
    let base = base.as_str();
    let (core, metadata) = base.split_at(base.find('+').unwrap_or(base.len()));
    let counter = match previous {
        Some((counter, true)) => crate::version::increment(counter),
        Some((counter, false)) => counter.to_owned(),
        None => "1".into(),
    };
    format!("{core}-{}.{counter}{metadata}", channel.as_str())
}
