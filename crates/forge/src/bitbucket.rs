use crate::{
    Applied, Branch, Capability, Change, Error, Forge, ObjectId, PullRequest, Release, Repository,
    Tag, Token,
    http::{Rest, encode},
};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;

mod downloads;
#[cfg(test)]
mod tests;

const REPOSITORIES: &str = "https://api.bitbucket.org/2.0/repositories";

/// A Bitbucket Cloud bearer access token, scoped to the fixed Cloud API host.
pub struct BitbucketToken(Token);

impl BitbucketToken {
    pub fn from_env() -> Result<Self, Error> {
        let secret = std::env::var("BITBUCKET_TOKEN")
            .map_err(|_| Error::Invalid("Set BITBUCKET_TOKEN for this forge operation"))?;
        Token::new("bitbucket.org", secret).map(Self)
    }
}

/// Bitbucket Cloud's v2 API for one workspace/repository.
pub struct BitbucketCloud {
    api: Rest,
    repository: Repository,
}

impl BitbucketCloud {
    pub fn new(repository: Repository, token: BitbucketToken) -> Result<Self, Error> {
        if repository.host != "bitbucket.org" || repository.project.split('/').count() != 2 {
            return Err(Error::Invalid(
                "Expected bitbucket.org/workspace/repository",
            ));
        }
        let endpoint = format!("{REPOSITORIES}/{}", repository.project);
        Ok(Self {
            api: Rest::new(endpoint, token.0, "Accept: application/json", "Bearer"),
            repository,
        })
    }
}

#[derive(Deserialize)]
struct CloudRef {
    name: String,
    target: Commit,
}

impl BitbucketCloud {
    fn lookup_ref(&self, collection: &str, name: &str) -> Result<Option<CloudRef>, Error> {
        self.api
            .lookup(&format!("/refs/{collection}/{}", encode(name)))
    }

    fn create_ref(
        &self,
        collection: &str,
        name: &str,
        target: &ObjectId,
    ) -> Result<CloudRef, Error> {
        self.api.request(
            "POST",
            &format!("/refs/{collection}"),
            Some(&json!({"name": name, "target": {"hash": target.as_str()}})),
        )
    }

    fn branch(&self, name: &Branch, target: &ObjectId) -> Result<Applied, Error> {
        match self.lookup_ref("branches", name.as_str())? {
            Some(found) if found.commit(name.as_str())? != *target => {
                let url = format!("https://bitbucket.org/{}.git", self.repository.project);
                crate::push::fast_forward(&url, name, target, &self.api.token, "x-token-auth")?;
            }
            Some(_) => {}
            None => {
                let created = self.create_ref("branches", name.as_str(), target)?;
                if created.commit(name.as_str())? != *target {
                    return Err(Error::InvalidResponse);
                }
            }
        }
        Ok(Applied::Branch)
    }

    fn tag(&self, tag: &Tag, target: &ObjectId) -> Result<Applied, Error> {
        let reference = match self.lookup_ref("tags", tag.as_str())? {
            Some(found) => found,
            None => self.create_ref("tags", tag.as_str(), target)?,
        };
        let actual = reference.commit(tag.as_str())?;
        if actual != *target {
            return Err(Error::ReleaseTargetMismatch {
                tag: tag.clone(),
                expected: target.clone(),
                actual,
            });
        }
        Ok(Applied::Tag)
    }
}

impl CloudRef {
    fn commit(&self, name: &str) -> Result<ObjectId, Error> {
        if self.name != name {
            return Err(Error::InvalidResponse);
        }
        ObjectId::new(&self.target.hash)
    }
}

#[derive(Deserialize)]
struct NamedBranch {
    name: String,
}

#[derive(Deserialize)]
struct Commit {
    hash: String,
}

#[derive(Deserialize)]
struct CloudRepository {
    full_name: String,
}

#[derive(Deserialize)]
struct Source {
    repository: Option<CloudRepository>,
    branch: NamedBranch,
    commit: Commit,
}

impl Commit {
    fn object_id(
        &self,
        api: &Rest,
        repository: Option<&CloudRepository>,
    ) -> Result<ObjectId, Error> {
        let hash = &self.hash;
        if let Ok(oid) = ObjectId::new(hash) {
            return Ok(oid);
        }
        // PRs can embed an abbreviated hash, including for commits in a fork.
        if !(7..40).contains(&hash.len()) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::InvalidResponse);
        }
        let source = repository.ok_or(Error::InvalidResponse)?;
        let repo = Repository::new("bitbucket.org", &source.full_name)?;
        if repo.project.split('/').count() != 2 {
            return Err(Error::InvalidResponse);
        }
        let url = format!("{REPOSITORIES}/{}/commit/{hash}", repo.project);
        let full: Commit = api.request_url("GET", &url, None)?;
        let oid = ObjectId::new(&full.hash)?;
        if !oid.as_str().starts_with(&hash.to_ascii_lowercase()) {
            return Err(Error::InvalidResponse);
        }
        Ok(oid)
    }
}

#[derive(Deserialize)]
struct Destination {
    repository: Option<CloudRepository>,
    branch: NamedBranch,
}

#[derive(Deserialize)]
struct CloudPull {
    id: u64,
    title: String,
    description: Option<String>,
    state: String,
    merge_commit: Option<Commit>,
    source: Source,
    destination: Destination,
}

impl CloudPull {
    fn matches(&self, repository: &Repository, head: &Branch, base: &Branch) -> bool {
        self.state == "OPEN"
            && self.source.branch.name == head.as_str()
            && self.destination.branch.name == base.as_str()
            && self.same_repository(repository)
    }

    fn same_repository(&self, repository: &Repository) -> bool {
        [
            self.source.repository.as_ref(),
            self.destination.repository.as_ref(),
        ]
        .into_iter()
        .all(|side| side.is_some_and(|r| r.full_name.eq_ignore_ascii_case(repository.project())))
    }

    fn metadata(self, api: &Rest) -> Result<PullRequest, Error> {
        let (state, merged) = match self.state.as_str() {
            "OPEN" => ("open", false),
            "MERGED" => ("closed", true),
            "DECLINED" | "SUPERSEDED" => ("closed", false),
            _ => return Err(Error::InvalidResponse),
        };
        Ok(PullRequest {
            number: self.id,
            title: self.title,
            body: self.description.unwrap_or_default(),
            state: state.into(),
            merged,
            head_oid: self
                .source
                .commit
                .object_id(api, self.source.repository.as_ref())?,
            head: self.source.branch.name,
            base: self.destination.branch.name,
        })
    }
}

impl BitbucketCloud {
    pub fn changelog_url(&self, commit: &ObjectId, path: &str) -> String {
        let path = path.split('/').map(encode).collect::<Vec<_>>().join("/");
        format!("https://{}/src/{}/{path}", self.repository, commit.as_str())
    }

    fn create_managed_pull(
        &self,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<CloudPull, Error> {
        self.api.request(
            "POST",
            "/pullrequests",
            Some(&json!({
                "title":title, "description":body, "source":{"branch":{"name":head.as_str()}},
                "destination":{"branch":{"name":base.as_str()}}
            })),
        )
    }
    fn pulls(&self, path: &str, query: &str) -> Result<Vec<CloudPull>, Error> {
        #[derive(Deserialize)]
        struct Page {
            values: Vec<CloudPull>,
            next: Option<String>,
        }
        let collection = format!("{}{path}?", self.api.endpoint);
        let mut next = Some(format!("{collection}{query}"));
        let mut seen = HashSet::new();
        let mut pulls = Vec::new();
        while let Some(url) = next {
            if !url.starts_with(&collection) || !seen.insert(url.clone()) {
                return Err(Error::InvalidResponse);
            }
            let page: Page = self.api.request_url("GET", &url, None)?;
            pulls.extend(page.values);
            next = page.next;
        }
        Ok(pulls)
    }

    fn find_pull(&self, head: &Branch, base: &Branch) -> Result<Option<CloudPull>, Error> {
        let mut pulls = self
            .pulls("/pullrequests", "state=OPEN&pagelen=50")?
            .into_iter()
            .filter(|pr| pr.matches(&self.repository, head, base));
        let found = pulls.next();
        if pulls.next().is_some() {
            return Err(Error::Invalid("Ambiguous managed pull request"));
        }
        Ok(found)
    }

    pub(crate) fn released_pull(&self, commit: &ObjectId) -> Result<Option<u64>, Error> {
        let path = format!("/commit/{}/pullrequests", commit.as_str());
        let mut merged =
            self.pulls(&path, "pagelen=50")?.into_iter().filter(|pr| {
                pr.state == "MERGED"
                    && pr.destination.repository.as_ref().is_some_and(|r| {
                        r.full_name.eq_ignore_ascii_case(self.repository.project())
                    })
            });
        let found = merged.next();
        Ok(found.filter(|_| merged.next().is_none()).map(|pr| pr.id))
    }

    fn managed_pull(
        &self,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<Applied, Error> {
        let existing = self.find_pull(head, base)?;
        let pr: CloudPull = match existing {
            Some(pr)
                if pr.title == title && pr.description.as_deref().unwrap_or_default() == body =>
            {
                pr
            }
            Some(pr) => self.api.request(
                "PUT",
                &format!("/pullrequests/{}", pr.id),
                Some(&json!({"title":title,"description":body})),
            )?,
            None => self.create_managed_pull(head, base, title, body)?,
        };
        if !pr.matches(&self.repository, head, base) {
            return Err(Error::InvalidResponse);
        }
        Ok(Applied::PullRequest(pr.metadata(&self.api)?))
    }
}

impl Forge for BitbucketCloud {
    fn capabilities(&self) -> Result<Vec<Capability>, Error> {
        Ok(vec![
            Capability::PullRequestMetadata,
            Capability::ManagedPullRequest,
            Capability::ManagedBranch,
            Capability::TagCreate,
        ])
    }

    fn apply(&self, changes: &[Change]) -> Result<Vec<Applied>, Error> {
        for change in changes {
            self.require(change.required())?;
        }
        changes
            .iter()
            .map(|change| match change {
                Change::Tag { tag, target } => self.tag(tag, target),
                Change::Release { .. } => Err(Error::Unsupported(Capability::ReleaseCreate)),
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

    fn release_by_tag(&self, _tag: &Tag) -> Result<Option<Release>, Error> {
        Err(Error::Unsupported(Capability::ReleaseLookup))
    }

    fn pull_request(&self, number: u64) -> Result<Option<PullRequest>, Error> {
        self.api
            .lookup::<CloudPull>(&format!("/pullrequests/{number}"))?
            .map(|pr| pr.metadata(&self.api))
            .transpose()
    }
}

impl crate::ReleasePulls for BitbucketCloud {
    fn bitbucket_cloud(&self) -> Option<&Self> {
        Some(self)
    }

    fn merged_pull(&self, number: u64, base: &Branch) -> Result<crate::MergedPull, Error> {
        let pr: CloudPull = self
            .api
            .request("GET", &format!("/pullrequests/{number}"), None)?;
        if !pr.same_repository(&self.repository) {
            return Err(Error::Invalid(
                "Release pull request must belong to this repository",
            ));
        }
        let integrated = pr
            .merge_commit
            .as_ref()
            .map(|commit| commit.object_id(&self.api, pr.destination.repository.as_ref()))
            .transpose()?;
        crate::MergedPull::verified(
            pr.metadata(&self.api)?,
            number,
            base,
            integrated.map(|id| id.as_str().to_owned()),
        )
    }

    fn release_comments(&self) -> Result<crate::ReleaseComments<'_>, Error> {
        Ok(crate::ReleaseComments::Bitbucket(self))
    }

    fn discussion(&self, number: u64) -> Result<crate::Discussion<'_>, Error> {
        Ok(crate::Discussion {
            api: &self.api,
            service: crate::discussion::Service::Bitbucket,
            project: &self.repository.project,
            number,
        })
    }
    fn git_remote(&self) -> Result<crate::GitRemote<'_>, Error> {
        let mut remote = crate::GitRemote::new(
            &self.repository,
            &self.api.token,
            None,
            "x-token-auth".into(),
        )?;
        remote.sequential_direct = true;
        Ok(remote)
    }
    fn open_pull(&self, head: &Branch, base: &Branch) -> Result<Option<PullRequest>, Error> {
        self.find_pull(head, base)?
            .map(|pr| pr.metadata(&self.api))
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
            .metadata(&self.api)
    }
    fn close_pull(&self, number: u64) -> Result<(), Error> {
        self.api.request::<serde_json::Value>(
            "POST",
            &format!("/pullrequests/{number}/decline"),
            None,
        )?;
        Ok(())
    }
}
