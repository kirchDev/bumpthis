use crate::{
    Applied, Branch, Capability, Change, Error, Forge, ObjectId, PullRequest, Release, Repository,
    Tag, Token,
    http::{Rest, encode, validated_base},
};
use serde::Deserialize;
use serde_json::json;

mod attachments;

#[cfg(test)]
mod tests;

/// A GitLab access token bound independently to a trusted HTTPS host.
pub struct GitLabToken(Token);

impl GitLabToken {
    pub fn from_env(trusted_host: &str) -> Result<Self, Error> {
        let secret = std::env::var("GITLAB_TOKEN")
            .map_err(|_| Error::Invalid("Set GITLAB_TOKEN for this forge operation"))?;
        Token::new(trusted_host, secret).map(Self)
    }
}

/// GitLab.com or self-managed GitLab with the v4 project API.
pub struct GitLab {
    api: Rest,
    token_info: String,
    repository: Repository,
}

impl GitLab {
    pub fn new(
        repository: Repository,
        api_base: Option<&str>,
        token: GitLabToken,
    ) -> Result<Self, Error> {
        if token.0.host != repository.host {
            return Err(Error::Invalid("GitLab token belongs to a different host"));
        }
        let default = format!("https://{}/api/v4", repository.host);
        let base = validated_base(api_base.unwrap_or(&default), &repository.host, None)?;
        Ok(Self {
            token_info: format!("{base}/personal_access_tokens/self"),
            api: Rest::new(
                format!("{base}/projects/{}", encode(&repository.project)),
                token.0,
                "Accept: application/json",
                "Bearer",
            ),
            repository,
        })
    }

    fn lookup_release(&self, tag: &Tag) -> Result<Option<GitLabRelease>, Error> {
        self.api
            .lookup(&format!("/releases/{}", encode(tag.as_str())))
    }

    fn release(
        &self,
        tag: &Tag,
        target: &ObjectId,
        name: &str,
        body: &str,
    ) -> Result<Applied, Error> {
        let release = if let Some(release) = self.lookup_release(tag)? {
            release
        } else {
            // An existing tag wins over the ref supplied to release creation.
            if let Some(existing) = self
                .api
                .lookup::<RepositoryTag>(&format!("/repository/tags/{}", encode(tag.as_str())))?
            {
                if existing.name != tag.as_str() {
                    return Err(Error::InvalidResponse);
                }
                existing.commit.check_target(tag, target)?;
            }
            self.api.request("POST", "/releases", Some(&json!({
                "tag_name": tag.as_str(), "ref": target.as_str(), "name": name, "description": body
            })))?
        };
        // Also checks the resolved commit returned by a racing creation.
        release.commit.check_target(tag, target)?;
        Ok(Applied::Release(release.metadata(tag)?))
    }

    fn branch(
        &self,
        project: &Project,
        name: &Branch,
        target: &ObjectId,
    ) -> Result<Applied, Error> {
        let path = format!("/repository/branches/{}", encode(name.as_str()));
        let current: Option<RepositoryBranch> = self.api.lookup(&path)?;
        if let Some(current) = current {
            if current.name != name.as_str() {
                return Err(Error::InvalidResponse);
            }
            if ObjectId::new(&current.commit.id)? != *target {
                if !current.can_push {
                    return Err(Error::Unsupported(Capability::ManagedBranch));
                }
                // GitLab's branches API creates refs. Advancing an existing ref uses
                // Git's non-forced push, which also checks races on the server.
                let url = self
                    .repository
                    .checked_clone_url(project.http_url_to_repo.as_deref())?;
                crate::push::fast_forward(url, name, target, &self.api.token, "oauth2")?;
            }
        } else {
            let created: RepositoryBranch = self.api.request(
                "POST",
                "/repository/branches",
                Some(&json!({"branch":name.as_str(), "ref":target.as_str()})),
            )?;
            if created.name != name.as_str() || ObjectId::new(&created.commit.id)? != *target {
                return Err(Error::InvalidResponse);
            }
        }
        Ok(Applied::Branch)
    }

    fn create_managed_pull(
        &self,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<MergeRequest, Error> {
        self.api.request("POST", "/merge_requests", Some(&json!({
                "source_branch":head.as_str(), "target_branch":base.as_str(), "title":title,"description":body
            })))
    }
    fn find_pull(
        &self,
        project: u64,
        head: &Branch,
        base: &Branch,
    ) -> Result<Option<MergeRequest>, Error> {
        let filter = format!(
            "/merge_requests?scope=all&state=opened&source_branch={}&target_branch={}&per_page=100",
            encode(head.as_str()),
            encode(base.as_str())
        );
        let mut existing = None;
        for page in 1_u64.. {
            let entries: Vec<MergeRequest> =
                self.api
                    .request("GET", &format!("{filter}&page={page}"), None)?;
            let last = entries.len() < 100;
            for mr in entries {
                if mr.source_project_id == Some(project)
                    && mr.target_project_id == project
                    && mr.state == "opened"
                    && mr.source_branch == head.as_str()
                    && mr.target_branch == base.as_str()
                    && existing.replace(mr).is_some()
                {
                    return Err(Error::Invalid("Ambiguous managed merge request"));
                }
            }
            if last {
                break;
            }
        }
        Ok(existing)
    }

    fn managed_mr(
        &self,
        project: u64,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<Applied, Error> {
        let existing = self.find_pull(project, head, base)?;
        let mr = match existing {
            Some(mr)
                if mr.title == title && mr.description.as_deref().unwrap_or_default() == body =>
            {
                mr
            }
            Some(mr) => self.api.request(
                "PUT",
                &format!("/merge_requests/{}", mr.iid),
                Some(&json!({"title":title,"description":body})),
            )?,
            None => self.create_managed_pull(head, base, title, body)?,
        };
        Ok(Applied::PullRequest(mr.metadata()?))
    }

    fn project(&self) -> Result<Project, Error> {
        self.api.request("GET", "", None)
    }

    fn has_write_scope(&self) -> Result<bool, Error> {
        #[derive(Deserialize)]
        struct AccessToken {
            active: bool,
            scopes: Vec<String>,
        }
        let info: AccessToken = match self.api.request_url("GET", &self.token_info, None) {
            Err(Error::Http(401 | 403 | 404)) => return Ok(false),
            result => result?,
        };
        Ok(info.active && info.scopes.iter().any(|scope| scope == "api"))
    }
}

#[derive(Deserialize)]
struct Access {
    access_level: u32,
}

#[derive(Deserialize)]
struct Permissions {
    project_access: Option<Access>,
    group_access: Option<Access>,
}

#[derive(Deserialize)]
struct Project {
    id: u64,
    archived: bool,
    permissions: Option<Permissions>,
    repository_access_level: Option<String>,
    merge_requests_access_level: Option<String>,
    releases_access_level: Option<String>,
    http_url_to_repo: Option<String>,
}

impl Project {
    fn can_write(&self) -> bool {
        !self.archived
            && self.permissions.as_ref().is_some_and(|p| {
                [&p.project_access, &p.group_access]
                    .into_iter()
                    .flatten()
                    .any(|a| a.access_level >= 30)
            })
    }

    fn capabilities(&self, write: bool) -> Vec<Capability> {
        let enabled = |level: Option<&str>| matches!(level, Some("enabled" | "private" | "public"));
        let repo = enabled(self.repository_access_level.as_deref());
        let merges = enabled(self.merge_requests_access_level.as_deref());
        let releases = repo
            && self
                .releases_access_level
                .as_deref()
                .is_none_or(|level| enabled(Some(level)));
        let mut caps = Vec::new();
        if merges {
            caps.push(Capability::PullRequestMetadata);
        }
        if releases {
            caps.push(Capability::ReleaseLookup);
        }
        if write && self.can_write() {
            if repo {
                caps.push(Capability::ManagedBranch);
            }
            if repo && merges {
                caps.push(Capability::ManagedPullRequest);
            }
            if releases {
                caps.push(Capability::ReleaseCreate);
            }
        }
        caps
    }
}

impl Forge for GitLab {
    fn capabilities(&self) -> Result<Vec<Capability>, Error> {
        let project = self.project()?;
        Ok(project.capabilities(project.can_write() && self.has_write_scope()?))
    }

    fn apply(&self, changes: &[Change]) -> Result<Vec<Applied>, Error> {
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let project = self.project()?;
        let available = project.capabilities(true);
        for needed in changes.iter().flat_map(Change::required) {
            if !available.contains(needed) {
                return Err(Error::Unsupported(*needed));
            }
        }
        if !self.has_write_scope()? {
            return Err(Error::Invalid(
                "GitLab writes require an active token with api scope",
            ));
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
                } => self.managed_mr(project.id, head, base, title, body),
                Change::Branch { name, target } => self.branch(&project, name, target),
                Change::Release {
                    tag,
                    target,
                    name,
                    body,
                } => self.release(tag, target, name, body),
            })
            .collect()
    }

    fn release_by_tag(&self, tag: &Tag) -> Result<Option<Release>, Error> {
        self.lookup_release(tag)?
            .map(|release| release.metadata(tag))
            .transpose()
    }

    fn pull_request(&self, number: u64) -> Result<Option<PullRequest>, Error> {
        self.api
            .lookup::<MergeRequest>(&format!("/merge_requests/{number}"))?
            .map(MergeRequest::metadata)
            .transpose()
    }
}

#[derive(Deserialize)]
struct MergeRequest {
    merged_commit_sha: Option<String>,
    merge_commit_sha: Option<String>,
    squash_commit_sha: Option<String>,
    iid: u64,
    source_project_id: Option<u64>,
    target_project_id: u64,
    title: String,
    description: Option<String>,
    state: String,
    source_branch: String,
    target_branch: String,
    sha: String,
}

impl MergeRequest {
    fn metadata(self) -> Result<PullRequest, Error> {
        let (state, merged) = match self.state.as_str() {
            "opened" | "locked" => ("open", false),
            "closed" => ("closed", false),
            "merged" => ("closed", true),
            _ => return Err(Error::InvalidResponse),
        };
        Ok(PullRequest {
            number: self.iid,
            title: self.title,
            body: self.description.unwrap_or_default(),
            state: state.into(),
            merged,
            head: self.source_branch,
            base: self.target_branch,
            head_oid: ObjectId::new(&self.sha)?,
        })
    }
}

#[derive(Deserialize)]
struct GitLabCommit {
    id: String,
}

impl GitLabCommit {
    fn check_target(&self, tag: &Tag, expected: &ObjectId) -> Result<(), Error> {
        let actual = ObjectId::new(&self.id)?;
        if actual != *expected {
            return Err(Error::ReleaseTargetMismatch {
                tag: tag.clone(),
                expected: expected.clone(),
                actual,
            });
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct RepositoryTag {
    name: String,
    commit: GitLabCommit,
}

#[derive(Deserialize)]
struct ReleaseLinks {
    #[serde(rename = "self")]
    page: Option<String>,
}

#[derive(Deserialize)]
struct GitLabRelease {
    #[serde(default)]
    assets: attachments::Assets,
    #[serde(rename = "_links")]
    links: Option<ReleaseLinks>,
    tag_name: String,
    name: String,
    description: Option<String>,
    commit: GitLabCommit,
}

impl GitLabRelease {
    fn metadata(self, tag: &Tag) -> Result<Release, Error> {
        if self.tag_name != tag.as_str() {
            return Err(Error::InvalidResponse);
        }
        Ok(Release {
            notes_url: self.links.and_then(|links| links.page),
            id: None,
            tag: tag.clone(),
            name: self.name,
            body: self.description.unwrap_or_default(),
        })
    }
}

#[derive(Deserialize)]
struct RepositoryBranch {
    name: String,
    commit: GitLabCommit,
    can_push: bool,
}

impl crate::ReleasePulls for GitLab {
    fn closes_issues(&self) -> bool {
        true
    }
    fn release_comments(&self) -> Result<crate::ReleaseComments<'_>, Error> {
        Ok(crate::ReleaseComments::GitLab(self, self.project()?.id))
    }
    fn package_registry(&self) -> Option<&GitLab> {
        Some(self)
    }
    fn discussion(&self, number: u64) -> Result<crate::Discussion<'_>, Error> {
        Ok(crate::Discussion {
            api: &self.api,
            service: crate::discussion::Service::Gitlab,
            project: &self.repository.project,
            number,
        })
    }
    fn merged_pull(&self, number: u64, base: &Branch) -> Result<crate::MergedPull, Error> {
        let mut mr: MergeRequest =
            self.api
                .request("GET", &format!("/merge_requests/{number}"), None)?;
        if mr.source_project_id != Some(mr.target_project_id)
            || mr.target_project_id != self.project()?.id
        {
            return Err(Error::Invalid(
                "Release merge request must belong to this project",
            ));
        }
        // A fast-forward without squash integrates the MR head itself.
        let integrated = mr
            .merged_commit_sha
            .take()
            .or(mr.merge_commit_sha.take())
            .or(mr.squash_commit_sha.take())
            .unwrap_or_else(|| mr.sha.clone());
        crate::MergedPull::verified(mr.metadata()?, number, base, Some(integrated))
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
        Some(format!("https://{}/-/{path}", self.repository))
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
        let project = self.project()?;
        let url = self
            .repository
            .checked_clone_url(project.http_url_to_repo.as_deref())?;
        crate::GitRemote::new(
            &self.repository,
            &self.api.token,
            Some(url),
            "oauth2".into(),
        )
    }
    fn open_pull(&self, head: &Branch, base: &Branch) -> Result<Option<PullRequest>, Error> {
        self.find_pull(self.project()?.id, head, base)?
            .map(MergeRequest::metadata)
            .transpose()
    }
    fn create_pull(
        &self,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<PullRequest, Error> {
        self.create_managed_pull(head, base, title, body)?
            .metadata()
    }
    fn close_pull(&self, number: u64) -> Result<(), Error> {
        self.api.request::<serde_json::Value>(
            "PUT",
            &format!("/merge_requests/{number}"),
            Some(&json!({"state_event":"close"})),
        )?;
        Ok(())
    }
}

impl crate::publication::Publisher for GitLab {
    fn create_release(
        &self,
        tag: &Tag,
        target: &ObjectId,
        text: crate::ReleaseText<'_>,
        _prerelease: bool,
    ) -> Result<Release, Error> {
        // Omitting ref requires the previously verified tag to exist.
        let record: GitLabRelease = self.api.request(
            "POST",
            "/releases",
            Some(&json!({
                "tag_name": tag.as_str(), "name": text.title, "description": text.body
            })),
        )?;
        record.commit.check_target(tag, target)?;
        record.metadata(tag)
    }
    fn published_record(
        &self,
        tag: &Tag,
        target: &ObjectId,
        _prerelease: bool,
    ) -> Result<Option<Release>, Error> {
        self.lookup_release(tag)?
            .map(|record| {
                record.commit.check_target(tag, target)?;
                record.metadata(tag)
            })
            .transpose()
    }
    fn tag_at(&self, tag: &Tag, target: &ObjectId) -> Result<bool, Error> {
        let Some(record) = self
            .api
            .lookup::<RepositoryTag>(&format!("/repository/tags/{}", encode(tag.as_str())))?
        else {
            return Ok(false);
        };
        if record.name != tag.as_str() {
            return Err(Error::InvalidResponse);
        }
        record.commit.check_target(tag, target)?;
        Ok(true)
    }
    fn create_annotated_tag(&self, tag: &Tag, target: &ObjectId) -> Result<(), Error> {
        self.api.request::<serde_json::Value>(
            "POST",
            "/repository/tags",
            Some(&json!({"tag_name":tag.as_str(), "ref":target.as_str(), "message":tag.as_str()})),
        )?;
        Ok(())
    }
}
