//! Repository endpoints with the same wire format on GitHub, Gitea and Forgejo.
use crate::{
    Applied, Branch, Error, ObjectId, PullRequest, Release, Tag,
    http::{Rest, encode},
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
pub(super) struct PullResponse {
    number: u64,
    title: String,
    body: Option<String>,
    state: String,
    merged_at: Option<String>,
    merge_commit_sha: Option<String>,
    head: Head,
    base: BranchRef,
}

#[derive(Deserialize)]
struct Head {
    r#ref: String,
    sha: String,
    repo: Option<SourceRepo>,
}
#[derive(Deserialize)]
struct SourceRepo {
    full_name: String,
}
#[derive(Deserialize)]
struct BranchRef {
    repo: Option<SourceRepo>,
    r#ref: String,
}

impl PullResponse {
    pub(super) fn metadata(self) -> Result<PullRequest, Error> {
        Ok(PullRequest {
            number: self.number,
            title: self.title,
            body: self.body.unwrap_or_default(),
            state: self.state,
            merged: self.merged_at.is_some(),
            head: self.head.r#ref,
            head_oid: ObjectId::new(&self.head.sha)?,
            base: self.base.r#ref,
        })
    }

    pub(super) fn select(
        self,
        existing: &mut Option<Self>,
        project: &str,
        head: &Branch,
        base: &Branch,
    ) -> Result<(), Error> {
        if self.head.r#ref == head.as_str()
            && self.base.r#ref == base.as_str()
            && self.state == "open"
            && self
                .head
                .repo
                .as_ref()
                .is_some_and(|r| r.full_name.eq_ignore_ascii_case(project))
            && existing.replace(self).is_some()
        {
            return Err(Error::Invalid("Ambiguous managed pull request"));
        }
        Ok(())
    }
}

impl Rest {
    pub(super) fn pull(&self, number: u64) -> Result<Option<PullRequest>, Error> {
        self.lookup::<PullResponse>(&format!("/pulls/{number}"))?
            .map(PullResponse::metadata)
            .transpose()
    }

    pub(super) fn merged_pull(
        &self,
        number: u64,
        project: &str,
        base: &Branch,
    ) -> Result<crate::MergedPull, Error> {
        let (pr, integrated) = self.local_pull(number, project)?;
        crate::MergedPull::verified(pr, number, base, integrated)
    }

    pub(super) fn local_pull(
        &self,
        number: u64,
        project: &str,
    ) -> Result<(PullRequest, Option<String>), Error> {
        let mut pr: PullResponse = self.request("GET", &format!("/pulls/{number}"), None)?;
        for repo in [&pr.head.repo, &pr.base.repo] {
            if !repo
                .as_ref()
                .is_some_and(|r| r.full_name.eq_ignore_ascii_case(project))
            {
                return Err(Error::Invalid(
                    "Release pull request must belong to this repository",
                ));
            }
        }
        let integrated = pr.merge_commit_sha.take();
        Ok((pr.metadata()?, integrated))
    }

    pub(super) fn create_pull(
        &self,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<PullResponse, Error> {
        self.request(
            "POST",
            "/pulls",
            Some(&json!({"head":head.as_str(),"base":base.as_str(),"title":title,"body":body})),
        )
    }
    pub(super) fn reconcile_pull(
        &self,
        existing: Option<PullResponse>,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<Applied, Error> {
        let pull = match existing {
            Some(pr) if pr.title == title && pr.body.as_deref().unwrap_or_default() == body => pr,
            Some(pr) => self.request(
                "PATCH",
                &format!("/pulls/{}", pr.number),
                Some(&json!({"title":title,"body":body})),
            )?,
            None => self.create_pull(head, base, title, body)?,
        };
        Ok(Applied::PullRequest(pull.metadata()?))
    }
}

#[derive(Deserialize)]
struct ReleaseResponse {
    html_url: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    id: u64,
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
}

impl ReleaseResponse {
    fn metadata(self, expected: &Tag) -> Result<Release, Error> {
        let tag = Tag::new(&self.tag_name)?;
        if tag != *expected {
            return Err(Error::InvalidResponse);
        }
        Ok(Release {
            notes_url: self.html_url,
            id: Some(self.id),
            tag,
            name: self.name.unwrap_or_default(),
            body: self.body.unwrap_or_default(),
        })
    }
}

impl Rest {
    pub(super) fn release_by_tag(&self, tag: &Tag) -> Result<Option<Release>, Error> {
        self.lookup::<ReleaseResponse>(&format!("/releases/tags/{}", encode(tag.as_str())))?
            .map(|r| r.metadata(tag))
            .transpose()
    }

    pub(super) fn published_record(
        &self,
        tag: &Tag,
        prerelease: bool,
    ) -> Result<Option<Release>, Error> {
        self.lookup::<ReleaseResponse>(&format!("/releases/tags/{}", encode(tag.as_str())))?
            .map(|r| {
                if r.draft || r.prerelease != prerelease {
                    return Err(Error::Invalid(
                        "Existing forge release has incompatible draft or prerelease status",
                    ));
                }
                r.metadata(tag)
            })
            .transpose()
    }

    pub(super) fn create_release(
        &self,
        tag: &Tag,
        target: &ObjectId,
        text: crate::ReleaseText<'_>,
        prerelease: bool,
    ) -> Result<Release, Error> {
        let mut payload = json!({
            "tag_name": tag.as_str(),
            "target_commitish": target.as_str(),
            "name": text.title,
            "body": text.body
        });
        if prerelease {
            payload["prerelease"] = true.into();
        }
        if let Some(latest) = text.latest {
            payload["make_latest"] = latest.to_string().into();
        }
        let release: ReleaseResponse = self.request("POST", "/releases", Some(&payload))?;
        release.metadata(tag)
    }

    pub(super) fn ensure_release(
        &self,
        tag: &Tag,
        target: &ObjectId,
        name: &str,
        body: &str,
        verify_target: impl Fn(bool) -> Result<(), Error>,
    ) -> Result<Applied, Error> {
        let existing = self.release_by_tag(tag)?;
        verify_target(existing.is_none())?;
        if let Some(existing) = existing {
            return Ok(Applied::Release(existing));
        }
        let release = {
            let text = crate::ReleaseText {
                title: name,
                body,
                latest: None,
            };
            self.create_release(tag, target, text, false)?
        };
        // A tag created between the lookup and POST takes precedence over target_commitish.
        verify_target(false)?;
        Ok(Applied::Release(release))
    }
}
