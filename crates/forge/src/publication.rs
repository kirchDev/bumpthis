use crate::{Branch, Capability, Error, Forge, ObjectId, PullRequest, Release, Tag};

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
            || pr.body != format!("Managed by bumpthis for {}.", base.as_str())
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

pub(super) fn publish<F: Publisher>(
    forge: &F,
    tag: &Tag,
    target: &ObjectId,
    body: &str,
    prerelease: bool,
) -> Result<(), Error> {
    forge.require(&[Capability::ReleaseLookup, Capability::ReleaseCreate])?;
    let exists = forge
        .published_record(tag, target, prerelease)?
        .map(|release| compatible(release, tag, body))
        .transpose()?
        .is_some();
    if !forge.tag_at(tag, target)? {
        let created = forge.create_annotated_tag(tag, target);
        if !forge.tag_at(tag, target)? {
            return Err(created
                .err()
                .unwrap_or(Error::Invalid("Created tag is missing")));
        }
    }
    if !exists {
        let created = forge.create_release(tag, target, body, prerelease);
        // A conflict or lost response can mean a concurrent publisher succeeded.
        match forge.published_record(tag, target, prerelease)? {
            Some(release) => compatible(release, tag, body)?,
            None => {
                return Err(created
                    .err()
                    .unwrap_or(Error::Invalid("Created release is missing")));
            }
        }
        if !forge.tag_at(tag, target)? {
            return Err(Error::Invalid("Published release tag is missing"));
        }
    }
    Ok(())
}

fn compatible(release: Release, tag: &Tag, body: &str) -> Result<(), Error> {
    if release.tag == *tag && release.name == tag.as_str() && release.body == body {
        Ok(())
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
