use crate::{Branch, Capability, Error, Forge, ObjectId, PullRequest, Release, Tag};

/// The line that identifies a managed PR. The rest of the body is regenerated.
pub const MANAGED_MARKER: &str = "Managed by [bumpthis](https://github.com/kirchDev/bumpthis).";

pub fn is_managed_body(body: &str, base: &Branch) -> bool {
    // Earlier PRs named the target branch, with and without the link.
    let named = format!(" for {}.", base.as_str());
    body.lines().any(|line| {
        line == MANAGED_MARKER
            || line.strip_suffix(&named).is_some_and(|start| {
                start == "Managed by bumpthis" || MANAGED_MARKER.strip_suffix('.') == Some(start)
            })
    })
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

/// What a forge release shows besides its tag.
#[derive(Clone, Copy)]
pub struct ReleaseText<'a> {
    pub title: &'a str,
    pub body: &'a str,
    /// The "Latest" label on GitHub and Gitea 29 or later. None leaves the choice to the forge.
    pub latest: Option<bool>,
}

impl ReleaseText<'_> {
    /// Earlier versions used the tag as the title.
    pub(super) fn matches(&self, tag: &Tag, title: &str, body: &str) -> bool {
        (title == self.title || title == tag.as_str()) && body == self.body
    }
}

/// Escape a tag for a compare page, keeping the separators forges show themselves.
pub(super) fn compare_path(from: &Tag, to: &Tag) -> String {
    let tag = |tag: &Tag| {
        crate::http::encode(tag.as_str())
            .replace("%2F", "/")
            .replace("%40", "@")
    };
    format!("compare/{}...{}", tag(from), tag(to))
}

pub(super) trait Publisher: Forge {
    fn require_tagged_release(&self) -> Result<(), Error> {
        self.require(&[Capability::ReleaseLookup, Capability::ReleaseCreate])
    }

    /// Select the make_latest value for the GitHub-compatible release endpoints.
    fn make_latest(&self, requested: Option<bool>, _prerelease: bool) -> Option<bool> {
        requested
    }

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
        text: ReleaseText<'_>,
        prerelease: bool,
    ) -> Result<Release, Error>;
    /// False means absent. A different target is an error.
    fn tag_at(&self, tag: &Tag, target: &ObjectId) -> Result<bool, Error>;
    fn create_annotated_tag(&self, tag: &Tag, target: &ObjectId) -> Result<(), Error>;
}

pub(super) fn create_and_verify_tag(
    forge: &dyn Publisher,
    tag: &Tag,
    target: &ObjectId,
) -> Result<(), Error> {
    // GitHub can show the ref before the tag object it points to.
    let visible = || match forge.tag_at(tag, target) {
        Err(Error::Http(404)) => Ok(false),
        result => result,
    };
    let created = forge.create_annotated_tag(tag, target);
    // A concurrent publisher may have created the tag even if our write failed.
    if visible()? {
        return Ok(());
    }
    created?;

    for delay_ms in [250, 500, 1000, 2000] {
        if !cfg!(test) {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        if visible()? {
            return Ok(());
        }
    }
    Err(Error::Invalid(
        "Created tag is still missing after retrying. Rerun the release.",
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PublicationMode {
    Publish,
    /// The tag already exists. Publication must not create it through the API.
    PublishTagged,
    VerifyOnly,
}

pub struct ConfirmedRelease {
    pub attachment_urls: Vec<String>,
    pub draft: bool,
    pub notes_url: Option<String>,
    /// Only the publisher whose create request succeeded owns automatic notifications.
    pub created: bool,
}

pub(super) fn inspect<F: Publisher>(
    forge: &F,
    tag: &Tag,
    target: &ObjectId,
    text: ReleaseText<'_>,
    prerelease: bool,
) -> Result<Option<Release>, Error> {
    forge
        .published_record(tag, target, prerelease)?
        .map(|release| compatible(release, tag, text))
        .transpose()
}

pub(super) fn publish<F: Publisher>(
    forge: &F,
    tag: &Tag,
    target: &ObjectId,
    text: ReleaseText<'_>,
    prerelease: bool,
    mode: PublicationMode,
) -> Result<ConfirmedRelease, Error> {
    publish_with(forge, tag, target, text, prerelease, mode, || {
        forge.create_release(tag, target, text, prerelease)
    })
}

pub(super) fn publish_with<F: Publisher>(
    forge: &F,
    tag: &Tag,
    target: &ObjectId,
    text: ReleaseText<'_>,
    prerelease: bool,
    mode: PublicationMode,
    create: impl FnOnce() -> Result<Release, Error>,
) -> Result<ConfirmedRelease, Error> {
    match mode {
        PublicationMode::Publish => {
            forge.require(&[Capability::ReleaseLookup, Capability::ReleaseCreate])?
        }
        PublicationMode::PublishTagged => forge.require_tagged_release()?,
        PublicationMode::VerifyOnly => forge.require(&[Capability::ReleaseLookup])?,
    }
    let existing = inspect(forge, tag, target, text, prerelease)?;
    if !forge.tag_at(tag, target)? {
        if mode != PublicationMode::Publish {
            return Err(Error::Invalid("Release tag is missing"));
        }
        create_and_verify_tag(forge, tag, target)?;
    }
    if let Some(record) = existing {
        return Ok(ConfirmedRelease {
            attachment_urls: Vec::new(),
            draft: false,
            notes_url: record.notes_url,
            created: false,
        });
    }
    if mode == PublicationMode::VerifyOnly {
        return Err(Error::Invalid("Expected a published forge release"));
    }
    let created = create();
    let succeeded = created.is_ok();
    // A conflict or lost response can mean a concurrent publisher succeeded. The
    // lookup can also lag behind a successful create response.
    let record = match forge.published_record(tag, target, prerelease)? {
        Some(record) => record,
        None => created?,
    };
    let record = compatible(record, tag, text)?;
    if !forge.tag_at(tag, target)? {
        return Err(Error::Invalid("Published release tag is missing"));
    }
    Ok(ConfirmedRelease {
        attachment_urls: Vec::new(),
        draft: false,
        notes_url: record.notes_url,
        created: succeeded,
    })
}

fn compatible(release: Release, tag: &Tag, text: ReleaseText<'_>) -> Result<Release, Error> {
    if release.tag == *tag && text.matches(tag, &release.name, &release.body) {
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
    text: ReleaseText<'_>,
) -> Result<(), Error> {
    let release = forge
        .published_record(tag, target, true)?
        .ok_or(Error::Invalid("Candidate release has not been published"))?;
    compatible(release, tag, text)?;
    if !forge.tag_at(tag, target)? {
        return Err(Error::Invalid("Published candidate tag is missing"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_paths_escape_tags_but_keep_readable_separators() {
        for (from, to, path) in [
            ("web@v1.0.0", "web@v1.1.0", "web@v1.0.0...web@v1.1.0"),
            ("a/1.0.0", "a/1.1.0+b(1)", "a/1.0.0...a/1.1.0%2Bb%281%29"),
        ] {
            let path = format!("compare/{path}");
            assert_eq!(
                compare_path(&Tag::new(from).unwrap(), &Tag::new(to).unwrap()),
                path
            );
        }
    }
}
