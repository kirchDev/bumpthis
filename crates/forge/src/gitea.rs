use crate::{
    Applied, Branch, Capability, Change, Error, Forge, ObjectId, PullRequest, Release, Repository,
    Tag, Token,
    http::{Rest, encode, validated_base},
    repo_api::PullResponse,
};

use bumpthis_core::StableVersion;
use serde::Deserialize;
use serde_json::json;
use std::cell::OnceCell;

#[cfg(test)]
mod tests;

/// A Gitea or Forgejo personal access token bound to the operator's trusted host.
pub struct GiteaToken(Token);

impl GiteaToken {
    /// Read GITEA_TOKEN for an online operation, including on Codeberg.
    pub fn from_env(trusted_host: &str) -> Result<Self, Error> {
        let secret = std::env::var("GITEA_TOKEN")
            .map_err(|_| Error::Invalid("Set GITEA_TOKEN for this forge operation"))?;
        Token::new(trusted_host, secret).map(Self)
    }
}

/// The shared v1 repository API for Gitea and Forgejo, including Codeberg.
pub struct Gitea {
    api: Rest,
    repository: Repository,
    user_endpoint: String,
    version_endpoint: String,
    supports_make_latest: OnceCell<bool>,
}

impl Gitea {
    pub fn new(
        repository: Repository,
        api_base: Option<&str>,
        token: GiteaToken,
    ) -> Result<Self, Error> {
        if repository.project.split('/').count() != 2 {
            return Err(Error::Invalid("Expected Gitea owner/repository"));
        }
        if token.0.host != repository.host {
            return Err(Error::Invalid("Gitea token belongs to a different host"));
        }
        let default = format!("https://{}/api/v1", repository.host);
        let base = validated_base(api_base.unwrap_or(&default), &repository.host, None)?;
        Ok(Self {
            user_endpoint: format!("{base}/user"),
            version_endpoint: format!("{base}/version"),
            supports_make_latest: OnceCell::new(),
            api: Rest::new(
                format!("{base}/repos/{}", repository.project),
                token.0,
                "Accept: application/json",
                "token",
            ),
            repository,
        })
    }

    fn supports_make_latest(&self) -> bool {
        #[derive(Deserialize)]
        struct ServerVersion {
            version: String,
        }

        *self.supports_make_latest.get_or_init(|| {
            if self.repository.host() == "codeberg.org" {
                return false;
            }
            let Ok(ServerVersion { version }) =
                self.api.request_url("GET", &self.version_endpoint, None)
            else {
                // An unavailable version endpoint must not block publication.
                return false;
            };
            // Forgejo reports its own version with +gitea- compatibility metadata.
            let minimum = StableVersion::parse("29.0.0").unwrap();
            !version.contains("+gitea-")
                && StableVersion::parse(&version).is_some_and(|v| v.precedence(&minimum).is_ge())
        })
    }
}

#[derive(Deserialize)]
struct Project {
    clone_url: Option<String>,
    archived: bool,
    mirror: bool,
    permissions: Option<Permissions>,
    has_pull_requests: bool,
    has_releases: bool,
}

#[derive(Deserialize)]
struct Permissions {
    push: bool,
}

impl Project {
    fn capabilities(&self) -> Vec<Capability> {
        let write =
            !self.archived && !self.mirror && self.permissions.as_ref().is_some_and(|p| p.push);
        let mut available = Vec::new();
        if write {
            available.push(Capability::ManagedBranch);
        }
        if self.has_pull_requests {
            available.push(Capability::PullRequestMetadata);
            if write {
                available.push(Capability::ManagedPullRequest);
            }
        }
        if self.has_releases {
            available.extend([Capability::ReleaseLookup, Capability::DraftAssets]);
            if write {
                available.push(Capability::ReleaseCreate);
            }
        }
        available
    }
}

impl Gitea {
    fn branch(
        &self,
        project: &Project,
        name: &Branch,
        target: &ObjectId,
    ) -> Result<Applied, Error> {
        #[derive(Deserialize)]
        struct BranchResponse {
            name: String,
            commit: Commit,
        }
        #[derive(Deserialize)]
        struct Commit {
            id: String,
        }
        #[derive(Deserialize)]
        struct User {
            login: String,
        }

        let path = format!("/branches/{}", encode(name.as_str()));
        if let Some(current) = self.api.lookup::<BranchResponse>(&path)? {
            if current.name != name.as_str() {
                return Err(Error::InvalidResponse);
            }
            if ObjectId::new(&current.commit.id)? != *target {
                let url = self
                    .repository
                    .checked_clone_url(project.clone_url.as_deref())?;
                let user: User = self.api.request_url("GET", &self.user_endpoint, None)?;
                crate::push::fast_forward(url, name, target, &self.api.token, &user.login)?;
            }
        } else {
            let payload =
                json!({"new_branch_name": name.as_str(), "old_ref_name": target.as_str()});
            let created: BranchResponse = self.api.request("POST", "/branches", Some(&payload))?;
            if created.name != name.as_str() || ObjectId::new(&created.commit.id)? != *target {
                return Err(Error::InvalidResponse);
            }
        }
        Ok(Applied::Branch)
    }

    fn check_tag(&self, tag: &Tag, expected: &ObjectId) -> Result<bool, Error> {
        #[derive(Deserialize)]
        struct TagResponse {
            name: String,
            commit: Commit,
        }
        #[derive(Deserialize)]
        struct Commit {
            sha: String,
        }
        let path = format!("/tags/{}", encode(tag.as_str()));
        let current: TagResponse = match self.api.request("GET", &path, None) {
            Err(Error::Http(404)) => return Ok(false),
            result => result?,
        };
        if current.name != tag.as_str() {
            return Err(Error::InvalidResponse);
        }
        let actual = ObjectId::new(&current.commit.sha)?;
        if actual != *expected {
            return Err(Error::ReleaseTargetMismatch {
                tag: tag.clone(),
                expected: expected.clone(),
                actual,
            });
        }
        Ok(true)
    }

    fn find_pull(&self, head: &Branch, base: &Branch) -> Result<Option<PullResponse>, Error> {
        let mut existing = None;
        for page in 1_u64.. {
            let path = format!("/pulls?state=open&limit=50&page={page}");
            let pulls: Vec<PullResponse> = self.api.request("GET", &path, None)?;
            // Self-hosted instances may cap the requested page size.
            if pulls.is_empty() {
                break;
            }
            for pull in pulls {
                pull.select(&mut existing, &self.repository.project, head, base)?;
            }
        }
        Ok(existing)
    }

    fn managed_pull(
        &self,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<Applied, Error> {
        let existing = self.find_pull(head, base)?;
        self.api.reconcile_pull(existing, head, base, title, body)
    }
}

impl Forge for Gitea {
    fn capabilities(&self) -> Result<Vec<Capability>, Error> {
        Ok(self.api.request::<Project>("GET", "", None)?.capabilities())
    }

    fn apply(&self, changes: &[Change]) -> Result<Vec<Applied>, Error> {
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let project: Project = self.api.request("GET", "", None)?;
        let available = project.capabilities();
        for needed in changes.iter().flat_map(Change::required) {
            if !available.contains(needed) {
                return Err(Error::Unsupported(*needed));
            }
        }
        changes
            .iter()
            .map(|change| match change {
                Change::Tag { .. } => Err(Error::Unsupported(Capability::TagCreate)),
                Change::PullRequest {
                    head,
                    base,
                    title,
                    body,
                } => self.managed_pull(head, base, title, body),
                Change::Release {
                    tag,
                    target,
                    name,
                    body,
                } => self
                    .api
                    .ensure_release(tag, target, name, body, |allow_missing| {
                        if self.check_tag(tag, target)? || allow_missing {
                            Ok(())
                        } else {
                            Err(Error::Http(404))
                        }
                    }),
                Change::Branch { name, target } => self.branch(&project, name, target),
            })
            .collect()
    }

    fn pull_request(&self, number: u64) -> Result<Option<PullRequest>, Error> {
        self.api.pull(number)
    }

    fn release_by_tag(&self, tag: &Tag) -> Result<Option<Release>, Error> {
        self.api.release_by_tag(tag)
    }
}

impl crate::ReleasePulls for Gitea {
    fn discussion(&self, number: u64) -> Result<crate::Discussion<'_>, Error> {
        Ok(crate::Discussion {
            api: &self.api,
            service: crate::discussion::Service::Gitea,
            project: &self.repository.project,
            number,
        })
    }
    fn drafts(&self) -> Result<crate::Drafts<'_>, Error> {
        Ok(crate::Drafts::new(
            &self.api,
            self,
            crate::drafts::Provider::Gitea,
            &self.repository,
        ))
    }

    fn merged_pull(&self, number: u64, base: &Branch) -> Result<crate::MergedPull, Error> {
        self.api
            .merged_pull(number, self.repository.project(), base)
    }
    fn inspect_tag(&self, tag: &Tag, target: &ObjectId) -> Result<bool, Error> {
        crate::publication::Publisher::tag_at(self, tag, target)
    }

    fn inspect_release(
        &self,
        tag: &Tag,
        target: &ObjectId,
        text: crate::ReleaseText<'_>,
        prerelease: bool,
    ) -> Result<Option<Release>, Error> {
        crate::publication::inspect(self, tag, target, text, prerelease)
    }

    fn reconcile_version(
        &self,
        tag: &Tag,
        target: &ObjectId,
        text: crate::ReleaseText<'_>,
        prerelease: bool,
        mode: crate::PublicationMode,
    ) -> Result<crate::ConfirmedRelease, Error> {
        crate::publication::publish(self, tag, target, text, prerelease, mode)
    }
    fn compare_url(&self, from: &Tag, to: &Tag) -> Option<String> {
        let path = crate::publication::compare_path(from, to);
        Some(format!("https://{}/{path}", self.repository))
    }
    fn verify_candidate(
        &self,
        tag: &Tag,
        target: &ObjectId,
        text: crate::ReleaseText<'_>,
    ) -> Result<(), Error> {
        crate::publication::verify_candidate(self, tag, target, text)
    }
    fn git_remote(&self) -> Result<crate::GitRemote<'_>, Error> {
        #[derive(Deserialize)]
        struct User {
            login: String,
        }
        let project: Project = self.api.request("GET", "", None)?;
        let url = self
            .repository
            .checked_clone_url(project.clone_url.as_deref())?;
        let user: User = self.api.request_url("GET", &self.user_endpoint, None)?;
        crate::GitRemote::new(&self.repository, &self.api.token, Some(url), user.login)
    }
    fn open_pull(&self, head: &Branch, base: &Branch) -> Result<Option<PullRequest>, Error> {
        self.find_pull(head, base)?
            .map(PullResponse::metadata)
            .transpose()
    }
    fn create_pull(
        &self,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<PullRequest, Error> {
        self.api.create_pull(head, base, title, body)?.metadata()
    }
    fn close_pull(&self, number: u64) -> Result<(), Error> {
        self.api.request::<serde_json::Value>(
            "PATCH",
            &format!("/pulls/{number}"),
            Some(&json!({"state":"closed"})),
        )?;
        Ok(())
    }
}

impl crate::publication::Publisher for Gitea {
    fn make_latest(&self, requested: Option<bool>, prerelease: bool) -> Option<bool> {
        let latest = requested?;
        self.supports_make_latest().then_some(latest && !prerelease)
    }

    fn create_release(
        &self,
        tag: &Tag,
        target: &ObjectId,
        mut text: crate::ReleaseText<'_>,
        prerelease: bool,
    ) -> Result<Release, Error> {
        text.latest = self.make_latest(text.latest, prerelease);
        self.api.create_release(tag, target, text, prerelease)
    }
    fn published_record(
        &self,
        tag: &Tag,
        _target: &ObjectId,
        prerelease: bool,
    ) -> Result<Option<Release>, Error> {
        self.api.published_record(tag, prerelease)
    }
    fn tag_at(&self, tag: &Tag, target: &ObjectId) -> Result<bool, Error> {
        self.check_tag(tag, target)
    }
    fn create_annotated_tag(&self, tag: &Tag, target: &ObjectId) -> Result<(), Error> {
        self.api.request::<serde_json::Value>(
            "POST",
            "/tags",
            Some(
                &json!({"tag_name":tag.as_str(), "target":target.as_str(), "message":tag.as_str()}),
            ),
        )?;
        Ok(())
    }
}
