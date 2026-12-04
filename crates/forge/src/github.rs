use crate::{
    Applied, Branch, Capability, Change, Error, Forge, ObjectId, PullRequest, Release, Repository,
    Tag, Token,
    http::{Rest, encode, validated_base},
};
use serde::Deserialize;
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

/// A GitHub REST client scoped to one repository.
pub struct GitHub {
    api: Rest,
    repository: Repository,
}

impl GitHub {
    pub fn new(
        repository: Repository,
        api_base: Option<&str>,
        token: Token,
    ) -> Result<Self, Error> {
        if repository.project.split('/').count() != 2 {
            return Err(Error::Invalid("Expected GitHub owner/repository"));
        }
        if token.host != repository.host {
            return Err(Error::Invalid("GitHub token belongs to a different host"));
        }
        let default = if repository.host == "github.com" {
            "https://api.github.com".to_owned()
        } else {
            format!("https://{}/api/v3", repository.host)
        };
        let alternate_host = (repository.host == "github.com").then_some("api.github.com");
        let base = validated_base(
            api_base.unwrap_or(&default),
            &repository.host,
            alternate_host,
        )?;
        let endpoint = format!("{base}/repos/{}", repository.project);
        Ok(Self {
            api: Rest::new(endpoint, token, "Accept: application/vnd.github+json"),
            repository,
        })
    }
}

#[derive(Deserialize)]
struct GitHubPull {
    number: u64,
    title: String,
    body: Option<String>,
    state: String,
    merged_at: Option<String>,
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
    r#ref: String,
}

impl GitHubPull {
    fn metadata(self) -> Result<PullRequest, Error> {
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
}

fn ref_path(name: &str) -> String {
    name.split('/').map(encode).collect::<Vec<_>>().join("/")
}

#[derive(Deserialize)]
struct GitObjectTarget {
    object: GitObject,
}

#[derive(Deserialize)]
struct GitObject {
    r#type: String,
    sha: String,
}

impl GitHub {
    fn verify_release_target(
        &self,
        tag: &Tag,
        target: &ObjectId,
        allow_missing: bool,
    ) -> Result<(), Error> {
        let path = format!("/git/ref/tags/{}", ref_path(tag.as_str()));
        let mut entry: GitObjectTarget = match self.api.request("GET", &path, None) {
            Err(Error::Http(404)) if allow_missing => return Ok(()),
            result => result?,
        };
        let mut seen = std::collections::HashSet::new();
        loop {
            let id = ObjectId::new(&entry.object.sha)?;
            match entry.object.r#type.as_str() {
                "commit" if id == *target => return Ok(()),
                "commit" => {
                    return Err(Error::ReleaseTargetMismatch {
                        tag: tag.clone(),
                        expected: target.clone(),
                        actual: id,
                    });
                }
                "tag" if seen.insert(id.as_str().to_owned()) => {
                    entry = self
                        .api
                        .request("GET", &format!("/git/tags/{}", id.as_str()), None)?;
                }
                _ => return Err(Error::InvalidResponse),
            }
        }
    }

    fn release(
        &self,
        tag: &Tag,
        target: &ObjectId,
        name: &str,
        body: &str,
    ) -> Result<Applied, Error> {
        let existing = self.release_by_tag(tag)?;
        self.verify_release_target(tag, target, existing.is_none())?;
        if let Some(existing) = existing {
            return Ok(Applied::Release(existing));
        }
        let payload = json!({
            "tag_name": tag.as_str(),
            "target_commitish": target.as_str(),
            "name": name,
            "body": body
        });
        let release: GitHubRelease = self.api.request("POST", "/releases", Some(&payload))?;
        let release = release.metadata(tag)?;
        // A tag created between the lookup and POST takes precedence over target_commitish.
        self.verify_release_target(tag, target, false)?;
        Ok(Applied::Release(release))
    }

    fn managed_pull(
        &self,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<Applied, Error> {
        let owner = self.repository.project.split_once('/').unwrap().0;
        let filter = encode(&format!("{owner}:{}", head.as_str()));
        let path = format!(
            "/pulls?state=open&head={filter}&base={}",
            encode(base.as_str())
        );
        let pulls: Vec<GitHubPull> = self.api.request("GET", &path, None)?;
        let mut matching = pulls.into_iter().filter(|pr| {
            pr.head.r#ref == head.as_str()
                && pr.base.r#ref == base.as_str()
                && pr.state == "open"
                && pr
                    .head
                    .repo
                    .as_ref()
                    .is_some_and(|r| r.full_name.eq_ignore_ascii_case(&self.repository.project))
        });
        let pull = match matching.next() {
            Some(_) if matching.next().is_some() => {
                return Err(Error::Invalid("Ambiguous managed pull request"));
            }
            Some(pr) if pr.title == title && pr.body.as_deref().unwrap_or_default() == body => pr,
            Some(pr) => self.api.request(
                "PATCH",
                &format!("/pulls/{}", pr.number),
                Some(&json!({"title":title,"body":body})),
            )?,
            None => self.api.request(
                "POST",
                "/pulls",
                Some(&json!({"head":head.as_str(),"base":base.as_str(),"title":title,"body":body})),
            )?,
        };
        Ok(Applied::PullRequest(pull.metadata()?))
    }

    fn branch(&self, name: &Branch, target: &ObjectId) -> Result<Applied, Error> {
        let path = ref_path(name.as_str());
        let current = self
            .api
            .lookup::<Value>(&format!("/git/ref/heads/{path}"))?;
        match current {
            None => {
                self.api.request::<Value>(
                    "POST",
                    "/git/refs",
                    Some(&json!({
                        "ref":format!("refs/heads/{}",name.as_str()), "sha":target.as_str()
                    })),
                )?;
            }
            Some(current) => {
                let sha = current
                    .pointer("/object/sha")
                    .and_then(Value::as_str)
                    .ok_or(Error::InvalidResponse)?;
                if ObjectId::new(sha)? != *target {
                    self.api.request::<Value>(
                        "PATCH",
                        &format!("/git/refs/heads/{path}"),
                        Some(&json!({"sha":target.as_str(), "force":false})),
                    )?;
                }
            }
        }
        Ok(Applied::Branch)
    }
}

#[derive(Deserialize)]
struct GitHubRelease {
    id: u64,
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
}

impl GitHubRelease {
    fn metadata(self, expected: &Tag) -> Result<Release, Error> {
        let tag = Tag::new(&self.tag_name)?;
        if tag != *expected {
            return Err(Error::InvalidResponse);
        }
        Ok(Release {
            id: Some(self.id),
            tag,
            name: self.name.unwrap_or_default(),
            body: self.body.unwrap_or_default(),
        })
    }
}

impl Forge for GitHub {
    fn capabilities(&self) -> Result<Vec<Capability>, Error> {
        #[derive(Deserialize)]
        struct Access {
            #[serde(default)]
            archived: bool,
            #[serde(default)]
            disabled: bool,
            permissions: Option<Permissions>,
            has_pull_requests: Option<bool>,
        }
        #[derive(Deserialize)]
        struct Permissions {
            push: bool,
        }

        let access: Access = self.api.request("GET", "", None)?;
        let mut available = vec![Capability::ReleaseLookup];
        let pulls = access.has_pull_requests != Some(false);
        if pulls {
            available.push(Capability::PullRequestMetadata);
        }
        // Installation tokens may omit permissions. GitHub authorizes each write.
        if !access.archived && !access.disabled && access.permissions.is_none_or(|p| p.push) {
            available.extend([Capability::ManagedBranch, Capability::ReleaseCreate]);
            if pulls {
                available.push(Capability::ManagedPullRequest);
            }
        }
        Ok(available)
    }

    fn apply(&self, changes: &[Change]) -> Result<Vec<Applied>, Error> {
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let required = changes
            .iter()
            .flat_map(Change::required)
            .copied()
            .collect::<Vec<_>>();
        self.require(&required)?;
        changes
            .iter()
            .map(|change| match change {
                Change::Tag { .. } => Err(Error::Unsupported(Capability::TagCreate)),
                Change::Release {
                    tag,
                    target,
                    name,
                    body,
                } => self.release(tag, target, name, body),
                Change::Branch { name, target } => self.branch(name, target),
                Change::PullRequest {
                    head,
                    base,
                    title,
                    body,
                } => self.managed_pull(head, base, title, body),
            })
            .collect()
    }

    fn release_by_tag(&self, tag: &Tag) -> Result<Option<Release>, Error> {
        self.api
            .lookup::<GitHubRelease>(&format!("/releases/tags/{}", encode(tag.as_str())))?
            .map(|r| r.metadata(tag))
            .transpose()
    }

    fn pull_request(&self, number: u64) -> Result<Option<PullRequest>, Error> {
        self.api
            .lookup::<GitHubPull>(&format!("/pulls/{number}"))?
            .map(GitHubPull::metadata)
            .transpose()
    }
}
