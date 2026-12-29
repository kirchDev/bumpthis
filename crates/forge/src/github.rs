use crate::{
    Applied, Branch, Capability, Change, Error, Forge, ObjectId, PullRequest, Release,
    ReleasePulls, Repository, Tag, Token,
    http::{Rest, encode, validated_base},
    repo_api::PullResponse,
};
use serde::Deserialize;
use serde_json::{Value, json};

pub mod preview;
#[cfg(test)]
mod tests;

pub(super) const REST_ACCEPT: &str = "Accept: application/vnd.github+json";

pub(super) fn cloud(host: &str) -> bool {
    host == "github.com"
        || host
            .strip_suffix(".ghe.com")
            .is_some_and(|label| !label.contains('.'))
}

pub(super) fn rest_version(host: &str) -> &'static str {
    if cloud(host) {
        "X-GitHub-Api-Version: 2026-03-10"
    } else {
        // Enterprise Server 3.20 and earlier do not offer the 2026 version.
        "X-GitHub-Api-Version: 2022-11-28"
    }
}

/// A GitHub REST client scoped to one repository.
pub struct GitHub {
    api: Rest,
    repository: Repository,
    signer: Option<AppIdentity>,
}

/// The bot account of a GitHub App, as GitHub writes it into commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppIdentity {
    email: String,
    slug: String,
}

impl AppIdentity {
    /// The app behind the `GITHUB_TOKEN` of a workflow run.
    pub fn actions() -> Self {
        Self::new(41898282, "github-actions")
    }

    fn new(user_id: u64, slug: &str) -> Self {
        Self {
            email: format!("{user_id}+{slug}[bot]@users.noreply.github.com"),
            slug: slug.into(),
        }
    }

    pub(crate) fn email(&self) -> &str {
        &self.email
    }
}

impl std::str::FromStr for AppIdentity {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let expected = "expected the bot's user ID and the app slug, as in 41898282+github-actions";
        let (id, slug) = text.split_once('+').ok_or(expected)?;
        let digits = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
        let name = !slug.is_empty()
            && slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !digits || !name {
            return Err(expected);
        }
        Ok(Self::new(id.parse().map_err(|_| expected)?, slug))
    }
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
        let alternate_host = cloud(&repository.host).then(|| format!("api.{}", repository.host));
        let default = match &alternate_host {
            Some(host) => format!("https://{host}"),
            None => format!("https://{}/api/v3", repository.host),
        };
        let base = validated_base(
            api_base.unwrap_or(&default),
            &repository.host,
            alternate_host.as_deref(),
        )?;
        let endpoint = format!("{base}/repos/{}", repository.project);
        Ok(Self {
            api: Rest::github(endpoint, token),
            repository,
            signer: None,
        })
    }
    /// Require a commit GitHub signed for this app, for prepare and publication.
    pub fn with_app_signing(mut self, signer: Option<AppIdentity>) -> Self {
        self.signer = signer;
        self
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
    fn check_tag(&self, tag: &Tag, target: &ObjectId) -> Result<bool, Error> {
        let path = format!("/git/ref/tags/{}", ref_path(tag.as_str()));
        let mut entry: GitObjectTarget = match self.api.request("GET", &path, None) {
            Err(Error::Http(404)) => return Ok(false),
            result => result?,
        };
        let mut seen = std::collections::HashSet::new();
        loop {
            let id = ObjectId::new(&entry.object.sha)?;
            match entry.object.r#type.as_str() {
                "commit" if id == *target => return Ok(true),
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

    fn find_pull(&self, head: &Branch, base: &Branch) -> Result<Option<PullResponse>, Error> {
        let owner = self.repository.project.split_once('/').unwrap().0;
        let filter = encode(&format!("{owner}:{}", head.as_str()));
        let path = format!(
            "/pulls?state=open&head={filter}&base={}",
            encode(base.as_str())
        );
        let pulls: Vec<PullResponse> = self.api.request("GET", &path, None)?;
        let mut existing = None;
        for pr in pulls {
            pr.select(&mut existing, &self.repository.project, head, base)?;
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
        let mut available = vec![Capability::ReleaseLookup, Capability::DraftAssets];
        let pulls = access.has_pull_requests != Some(false);
        if pulls {
            available.push(Capability::PullRequestMetadata);
        }
        // `permissions` is a user's role. Actions and App installation tokens have
        // none and can report `push: false` despite write access, so GitHub
        // authorizes each of their writes.
        let role_allows =
            self.api.token.secret.starts_with("ghs_") || access.permissions.is_none_or(|p| p.push);
        if !access.archived && !access.disabled && role_allows {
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
                } => self
                    .api
                    .ensure_release(tag, target, name, body, |allow_missing| {
                        if self.check_tag(tag, target)? || allow_missing {
                            Ok(())
                        } else {
                            Err(Error::Http(404))
                        }
                    }),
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
        self.api.release_by_tag(tag)
    }

    fn pull_request(&self, number: u64) -> Result<Option<PullRequest>, Error> {
        self.api.pull(number)
    }
}

pub struct CommitPull {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub login: Option<String>,
    pub head_ref: Option<String>,
    /// Whether the head branch belongs to this repository.
    pub local_head: bool,
    pub base_ref: Option<String>,
    pub merged_at: Option<String>,
    /// Older REST versions supply this directly. Use [`GitHub::merge_commit`] if absent.
    pub merge_commit_sha: Option<String>,
}

impl GitHub {
    /// REST 2026-03-10 no longer reports the integrated commit. An associated
    /// commit can be anywhere in the pull request, including a nested merge.
    pub fn merge_commit(&self, number: u64) -> Result<ObjectId, Error> {
        let (owner, repo) = self.repository.project().split_once('/').unwrap();
        let result = self.discussion(number)?.graphql(&json!({
            "query": "query($owner: String!, $repo: String!, $number: Int!) {
                repository(owner: $owner, name: $repo) {
                    pullRequest(number: $number) { number merged mergeCommit { oid } }
                }
            }",
            "variables": {"owner": owner, "repo": repo, "number": number},
        }))?;
        let pull = &result["data"]["repository"]["pullRequest"];
        if pull["number"] != number || pull["merged"] != true {
            return Err(Error::InvalidResponse);
        }
        ObjectId::new(
            pull["mergeCommit"]["oid"]
                .as_str()
                .ok_or(Error::InvalidResponse)?,
        )
    }

    /// Resolve an unambiguous merged PR in this repository. A full page may
    /// hide another association, so it cannot establish a unique identity.
    pub fn merged_pull_for_commit(&self, id: &ObjectId) -> Result<Option<(u64, String)>, Error> {
        Ok(self
            .merged_pull_details(id)?
            .map(|pr| (pr.number, pr.title)))
    }

    pub fn commit_author_login(&self, id: &ObjectId) -> Result<Option<String>, Error> {
        #[derive(Deserialize)]
        struct Author {
            login: String,
        }
        #[derive(Deserialize)]
        struct Commit {
            author: Option<Author>,
        }
        let commit: Commit = self
            .api
            .request("GET", &format!("/commits/{}", id.as_str()), None)?;
        Ok(commit.author.map(|a| a.login))
    }

    pub fn merged_pull_details(&self, id: &ObjectId) -> Result<Option<CommitPull>, Error> {
        let mut pulls = self.merged_commit_pulls(id)?;
        Ok(if pulls.len() == 1 { pulls.pop() } else { None })
    }

    /// The merged managed release PR for this target that brought in the commit.
    /// Merges between long-lived branches can list the same commit again.
    pub fn managed_release_pull(
        &self,
        id: &ObjectId,
        base: &Branch,
    ) -> Result<Option<CommitPull>, Error> {
        let head = format!("bumpthis/release/{}", base.as_str());
        let project = self.repository.project();
        let mut found = None;
        let mut seen = std::collections::HashSet::new();
        // Bound requests even if the server keeps returning new full pages.
        for page in 1..=100 {
            let rows = self.commit_pull_page(id, page)?;
            let done = rows.len() < 100;
            for row in rows {
                if !seen.insert(row.number) {
                    return Err(Error::InvalidResponse);
                }
                if !row.merged_in(project) {
                    continue;
                }
                let source = row.head.as_ref().ok_or(Error::InvalidResponse)?;
                let from = source.branch.as_deref().ok_or(Error::InvalidResponse)?;
                let to = row.base.branch.as_deref().ok_or(Error::InvalidResponse)?;
                Branch::new(from)?;
                Branch::new(to)?;
                if from != head || to != base.as_str() {
                    continue;
                }
                let repo = source.repo.as_ref().ok_or(Error::InvalidResponse)?;
                if repo.full_name.eq_ignore_ascii_case(project)
                    && found.replace(row.into_pull(project)).is_some()
                {
                    return Err(Error::Invalid("Ambiguous managed pull request"));
                }
            }
            if done {
                // A contained commit need not be the integration commit. Resolve
                // the latter only after establishing a unique association.
                if let Some(pr) = &mut found {
                    let oid = match &pr.merge_commit_sha {
                        Some(sha) => ObjectId::new(sha)?,
                        None => self.merge_commit(pr.number)?,
                    };
                    pr.merge_commit_sha = Some(oid.as_str().to_owned());
                }
                return Ok(found);
            }
        }
        Err(Error::InvalidResponse)
    }

    /// Optional attribution for notes and comments. Skip a full first page
    /// because additional associations could change the choice of pull.
    pub fn merged_commit_pulls(&self, id: &ObjectId) -> Result<Vec<CommitPull>, Error> {
        let rows = self.commit_pull_page(id, 1)?;
        if rows.len() == 100 {
            return Ok(Vec::new());
        }
        Ok(rows
            .into_iter()
            .filter(|row| row.merged_in(self.repository.project()))
            .map(|row| row.into_pull(self.repository.project()))
            .collect())
    }

    fn commit_pull_page(&self, id: &ObjectId, page: usize) -> Result<Vec<Association>, Error> {
        let url = format!(
            "{}/commits/{}/pulls?per_page=100&page={page}",
            self.api.endpoint,
            id.as_str()
        );
        // Only a 200 response can establish that a short page is the last one.
        let (status, bytes) = self.api.http.send("GET", &url, &self.api.token, None)?;
        if status != 200 {
            return Err(Error::Http(status));
        }
        let rows: Vec<Association> =
            serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)?;
        if rows.len() > 100 {
            return Err(Error::InvalidResponse);
        }
        for row in &rows {
            if row.number == 0
                || row
                    .merged_at
                    .as_ref()
                    .is_some_and(|date| date.trim().is_empty())
            {
                return Err(Error::InvalidResponse);
            }
            Repository::new(self.repository.host(), &row.base.repo.full_name)?;
            if let Some(repo) = row.head.as_ref().and_then(|head| head.repo.as_ref()) {
                Repository::new(self.repository.host(), &repo.full_name)?;
            }
        }
        Ok(rows)
    }
}

#[derive(Deserialize)]
struct User {
    login: String,
}
#[derive(Deserialize)]
struct Association {
    body: Option<String>,
    user: Option<User>,
    number: u64,
    title: String,
    // GitHub sends null for an open pull. A missing field is incomplete evidence.
    #[serde(deserialize_with = "Option::deserialize")]
    merged_at: Option<String>,
    base: Base,
    head: Option<Head>,
    merge_commit_sha: Option<String>,
}
#[derive(Deserialize)]
struct Head {
    #[serde(rename = "ref")]
    branch: Option<String>,
    repo: Option<Repo>,
}
#[derive(Deserialize)]
struct Base {
    #[serde(rename = "ref")]
    branch: Option<String>,
    repo: Repo,
}
#[derive(Deserialize)]
struct Repo {
    full_name: String,
}

impl Association {
    fn merged_in(&self, project: &str) -> bool {
        self.merged_at.is_some() && self.base.repo.full_name.eq_ignore_ascii_case(project)
    }

    fn into_pull(self, project: &str) -> CommitPull {
        CommitPull {
            number: self.number,
            title: self.title,
            body: self.body.unwrap_or_default(),
            login: self.user.map(|u| u.login),
            local_head: self
                .head
                .as_ref()
                .and_then(|head| head.repo.as_ref())
                .is_some_and(|repo| repo.full_name.eq_ignore_ascii_case(project)),
            base_ref: self.base.branch,
            merged_at: self.merged_at,
            head_ref: self.head.and_then(|head| head.branch),
            merge_commit_sha: self.merge_commit_sha,
        }
    }
}

impl crate::ReleasePulls for GitHub {
    fn github(&self) -> Option<&Self> {
        Some(self)
    }

    fn closes_issues(&self) -> bool {
        true
    }
    fn release_comments(&self) -> Result<crate::ReleaseComments<'_>, Error> {
        Ok(crate::ReleaseComments::GitHub(self))
    }
    fn discussion(&self, number: u64) -> Result<crate::Discussion<'_>, Error> {
        Ok(crate::Discussion {
            api: &self.api,
            service: crate::discussion::Service::Github,
            project: &self.repository.project,
            number,
        })
    }
    fn drafts(&self) -> Result<crate::Drafts<'_>, Error> {
        Ok(crate::Drafts::new(
            &self.api,
            self,
            crate::drafts::Provider::GitHub,
            &self.repository,
        ))
    }

    fn merged_pull(&self, number: u64, base: &Branch) -> Result<crate::MergedPull, Error> {
        let (pr, mut integrated) = self.api.local_pull(number, self.repository.project())?;
        if pr.merged && integrated.is_none() {
            integrated = Some(self.merge_commit(number)?.as_str().to_owned());
        }
        crate::MergedPull::verified(pr, number, base, integrated)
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
        let mut remote = crate::GitRemote::new(
            &self.repository,
            &self.api.token,
            None,
            "x-access-token".into(),
        )?;
        if let Some(signer) = &self.signer {
            if self.repository.host != "github.com" {
                return Err(Error::Invalid("GitHub App signing requires github.com"));
            }
            remote.signing = Some((&self.api, signer));
        }
        Ok(remote)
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

impl crate::publication::Publisher for GitHub {
    fn create_release(
        &self,
        tag: &Tag,
        target: &ObjectId,
        text: crate::ReleaseText<'_>,
        prerelease: bool,
    ) -> Result<Release, Error> {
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
        #[derive(Deserialize)]
        struct Created {
            sha: String,
        }
        let object: Created = self.api.request("POST", "/git/tags", Some(&json!({
            "tag":tag.as_str(), "message":tag.as_str(), "object":target.as_str(), "type":"commit"
        })))?;
        let sha = ObjectId::new(&object.sha)?;
        self.api.request::<Value>(
            "POST",
            "/git/refs",
            Some(&json!({"ref":format!("refs/tags/{}", tag.as_str()),"sha":sha.as_str()})),
        )?;
        Ok(())
    }
}
