use crate::{Branch, Capability, Error, Forge, ObjectId, PullRequest, Release, Tag};

/// The line that identifies a managed PR. The rest of the body is regenerated.
pub fn managed_marker(base: &Branch) -> String {
    format!(
        "Managed by [bumpthis](https://github.com/kirchDev/bumpthis) for {}.",
        base.as_str()
    )
}

pub fn is_managed_body(body: &str, base: &Branch) -> bool {
    // PRs opened before the link was added carry the plain sentence.
    let plain = format!("Managed by bumpthis for {}.", base.as_str());
    let marker = managed_marker(base);
    body.lines().any(|line| line == marker || line == plain)
}

pub struct MergedPull {
    pub head: ObjectId,
    pub integrated: ObjectId,
}

impl MergedPull {
    pub(super) fn verified(
        pr: PullRequest,
        number: u64,
        base: &Branch,
        integrated: Option<String>,
    ) -> Result<Self, Error> {
        if pr.number != number
            || !pr.merged
            || pr.state != "closed"
            || pr.base != base.as_str()
            || pr.head != format!("bumpthis/release/{}", base.as_str())
            || pr.title != format!("chore: release {}", base.as_str())
            || !is_managed_body(&pr.body, base)
        {
            return Err(Error::Invalid(
                "Expected the merged managed release pull request for this target branch",
            ));
        }
        let sha = integrated.ok_or(Error::Invalid(
            "Forge did not identify an integrated release commit",
        ))?;
        Ok(Self {
            head: pr.head_oid,
            integrated: ObjectId::new(&sha)?,
        })
    }
}

pub(super) trait Publisher: Forge {
    fn published_record(
        &self,
        tag: &Tag,
        target: &ObjectId,
        prerelease: bool,
    ) -> Result<Option<Release>, Error>;
    fn create_release(
        &self,
        tag: &Tag,
        target: &ObjectId,
        body: &str,
        prerelease: bool,
    ) -> Result<(), Error>;
    /// False means absent. A different target is an error.
    fn tag_at(&self, tag: &Tag, target: &ObjectId) -> Result<bool, Error>;
    fn create_annotated_tag(&self, tag: &Tag, target: &ObjectId) -> Result<(), Error>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PublicationMode {
    Publish,
    /// A signed tag has already been created and verified through Git.
    PublishTagged,
    VerifyOnly,
}

pub struct ConfirmedRelease {
    pub draft: bool,
    pub notes_url: Option<String>,
    /// Only the publisher whose create request succeeded owns automatic notifications.
    pub created: bool,
}

pub(super) fn publish<F: Publisher>(
    forge: &F,
    tag: &Tag,
    target: &ObjectId,
    body: &str,
    prerelease: bool,
    mode: PublicationMode,
) -> Result<ConfirmedRelease, Error> {
    let capabilities: &[_] = match mode {
        PublicationMode::Publish | PublicationMode::PublishTagged => {
            &[Capability::ReleaseLookup, Capability::ReleaseCreate]
        }
        PublicationMode::VerifyOnly => &[Capability::ReleaseLookup],
    };
    forge.require(capabilities)?;
    let existing = forge
        .published_record(tag, target, prerelease)?
        .map(|release| compatible(release, tag, body))
        .transpose()?;
    if !forge.tag_at(tag, target)? {
        if mode != PublicationMode::Publish {
            return Err(Error::Invalid("Release tag is missing"));
        }
        let created = forge.create_annotated_tag(tag, target);
        if !forge.tag_at(tag, target)? {
            return Err(created
                .err()
                .unwrap_or(Error::Invalid("Created tag is missing")));
        }
    }
    if let Some(record) = existing {
        return Ok(ConfirmedRelease {
            draft: false,
            notes_url: record.notes_url,
            created: false,
        });
    }
    if mode == PublicationMode::VerifyOnly {
        return Err(Error::Invalid("Expected a published forge release"));
    }
    let created = forge.create_release(tag, target, body, prerelease);
    let succeeded = created.is_ok();
    // A conflict or lost response can mean a concurrent publisher succeeded.
    let record = forge
        .published_record(tag, target, prerelease)?
        .ok_or_else(|| {
            created
                .err()
                .unwrap_or(Error::Invalid("Created release is missing"))
        })?;
    let record = compatible(record, tag, body)?;
    if !forge.tag_at(tag, target)? {
        return Err(Error::Invalid("Published release tag is missing"));
    }
    Ok(ConfirmedRelease {
        draft: false,
        notes_url: record.notes_url,
        created: succeeded,
    })
}

fn compatible(release: Release, tag: &Tag, body: &str) -> Result<Release, Error> {
    if release.tag == *tag && release.name == tag.as_str() && release.body == body {
        Ok(release)
    } else {
        Err(Error::Invalid(
            "Existing forge release differs from the merged release notes or name",
        ))
    }
}

pub(super) fn verify_candidate<F: Publisher>(
    forge: &F,
    tag: &Tag,
    target: &ObjectId,
    body: &str,
) -> Result<(), Error> {
    let release = forge
        .published_record(tag, target, true)?
        .ok_or(Error::Invalid("Candidate release has not been published"))?;
    compatible(release, tag, body)?;
    if !forge.tag_at(tag, target)? {
        return Err(Error::Invalid("Published candidate tag is missing"));
    }
    Ok(())
}
