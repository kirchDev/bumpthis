//! Shared release-forge operations for GitHub, GitLab, Bitbucket Cloud, Forgejo and Gitea.
//!
//! Online callers select a repository from Git (optionally naming a remote) or
//! supply a host and project with [`Repository::new`]. Bind the environment
//! credential to a trusted host independently of that selection. The GitHub
//! adapter uses `curl` on PATH and reads `GITHUB_TOKEN` before `GH_TOKEN`.
//! GitHub.com and GHE.com use `https://api.<host>` and REST `2026-03-10`.
//! Enterprise Server defaults to `https://<host>/api/v3` and REST `2022-11-28`.
//! Allow GraphQL reads to resolve the integrated commit of a merged pull request.
//!
//! For GitLab, call [`GitLab::new`] with [`GitLabToken::from_env`], which reads
//! `GITLAB_TOKEN`. The default base is `https://<host>/api/v4`. For an instance
//! mounted at a prefix, pass its complete API base (e.g. `https://forge.example/gitlab/api/v4`)
//! and the project path relative to the instance (e.g. `team/subgroup/repo`).
//! Writes check project features, membership and an active token with `api` scope
//! or the fine-grained permissions for the requested operations. Advancing a
//! branch uses a non-forced Git push over HTTPS.
//!
//! For Bitbucket Cloud, use [`BitbucketCloud::new`] with [`BitbucketToken::from_env`].
//! Set `BITBUCKET_TOKEN` to a bearer access token with repository and pull request
//! permissions for the operations requested. Bitbucket enforces those permissions
//! on each request. Managed branches advance by non-forced Git push over HTTPS.
//! Bitbucket Cloud has no native release resource. A batch containing
//! [`Change::Release`] fails before any write. Request [`Change::Tag`] explicitly
//! to create or verify a tag at a specific commit.
//!
//! ```no_run
//! use bumpthis_forge::{Branch, Change, Forge, GitHub, ObjectId, Repository, Token};
//! use std::path::Path;
//!
//! # fn example(commit: &str) -> Result<(), bumpthis_forge::Error> {
//! let repo = Repository::from_git(Path::new("."), Some("origin"))?;
//! let forge = GitHub::new(repo, None, Token::from_env("github.com")?)?;
//! forge.apply(&[Change::Branch {
//!     name: Branch::new("release/main")?,
//!     target: ObjectId::new(commit)?,
//! }])?;
//! # Ok(())
//! # }
//! ```
//!
//! ## Forgejo and Gitea
//!
//! Use [`Gitea::new`] with [`GiteaToken::from_env`]. Set `GITEA_TOKEN` to a
//! personal access token for the trusted host. Supply an owner/repository
//! relative to the instance. The default base is `https://<host>/api/v1`.
//! Pass the complete HTTPS API base for a custom mount point.
//!
//! | Service | API base | Pull requests | Managed branches | Releases by tag |
//! | --- | --- | --- | --- | --- |
//! | Codeberg | `https://codeberg.org/api/v1` | Read, create, update | Create, fast-forward | Look up, create |
//! | Self-hosted Forgejo | e.g. `https://forge.example/git/api/v1` | Read, create, update | Create, fast-forward | Look up, create |
//! | Self-hosted Gitea | e.g. `https://gitea.example:8443/api/v1` | Read, create, update | Create, fast-forward | Look up, create |
//!
//! Each instance reports its repository features and push permission. Disabled
//! PRs or releases remove the corresponding capabilities. Archived repositories
//! and mirrors allow reads. The server enforces token scopes and branch protection.
//! To advance an existing branch the adapter reads the token owner's login
//! from `GET /user` and makes a non-forced Git push to the repository's HTTPS
//! clone URL. The token must permit those operations.
mod bitbucket;
mod discussion;
mod release_comments;
pub use discussion::{Comment, Discussion};
pub use release_comments::{NamedIssue, ReleaseComments, ReleasedItem, ReleasedPull};
mod transfer;
pub use transfer::artifact_sha256;
mod drafts;
pub use drafts::{DraftRelease, Drafts};
mod gitea;
mod github;
pub use github::preview::PreviewPull;
mod gitlab;
mod http;
mod managed;
mod push;
pub use managed::{
    GitRemote, Instructions, IntegratedRelease, IntegrationUpdate, PendingDirect, PreviewCheckout,
    ReleaseEdits, ReleaseSnapshot,
};
mod publication;
pub use publication::{
    ConfirmedRelease, MANAGED_MARKER, MergedPull, PublicationMode, ReleaseText, is_managed_body,
};
mod refs;
mod repo_api;
mod repository;

pub use bitbucket::{BitbucketCloud, BitbucketToken};
pub use gitea::{Gitea, GiteaToken};
pub use github::{AppIdentity, CommitPull, GitHub};
pub use gitlab::{GitLab, GitLabToken};
pub use http::Token;
pub use refs::{Branch, Tag};
pub use repository::Repository;

use std::fmt;

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Unsupported(Capability),
    ReleaseTargetMismatch {
        tag: Tag,
        expected: ObjectId,
        actual: ObjectId,
    },
    Git(bumpthis_git::Error),
    Http(u16),
    Transport,
    InvalidResponse,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => f.write_str(message),
            Self::Unsupported(capability) => {
                write!(f, "Forge capability unavailable: {capability:?}")
            }
            Self::ReleaseTargetMismatch {
                tag,
                expected,
                actual,
            } => write!(
                f,
                "Release tag {} points to {}, expected {}. Resolve the tag conflict, then rerun the release.",
                tag.as_str(),
                actual.as_str(),
                expected.as_str()
            ),
            Self::Git(error) => error.fmt(f),
            Self::Http(status) => write!(f, "Forge API returned HTTP {status}"),
            Self::Transport => f.write_str("Forge HTTPS request failed"),
            Self::InvalidResponse => f.write_str("Invalid forge API response"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObjectId(String);
impl ObjectId {
    /// Accept complete SHA-1 or SHA-256 object names.
    pub fn new(value: &str) -> Result<Self, Error> {
        if matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit()) {
            Ok(Self(value.to_ascii_lowercase()))
        } else {
            Err(Error::Invalid("Expected a full Git object ID"))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: String,
    pub merged: bool,
    pub head: String,
    pub head_oid: ObjectId,
    pub base: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Capability {
    PullRequestMetadata,
    ManagedBranch,
    ManagedPullRequest,
    ReleaseLookup,
    ReleaseCreate,
    TagCreate,
    DraftAssets,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Web page for the release notes, when supplied by the forge.
    pub notes_url: Option<String>,
    /// Numeric release ID when the forge exposes one. GitLab addresses releases by tag.
    pub id: Option<u64>,
    pub tag: Tag,
    pub name: String,
    pub body: String,
}

pub enum Change {
    /// Create a tag at this exact commit without publishing a native release.
    Tag {
        tag: Tag,
        target: ObjectId,
    },
    Release {
        tag: Tag,
        target: ObjectId,
        name: String,
        body: String,
    },
    Branch {
        name: Branch,
        target: ObjectId,
    },
    PullRequest {
        head: Branch,
        base: Branch,
        title: String,
        body: String,
    },
}

impl Change {
    fn required(&self) -> &'static [Capability] {
        match self {
            Self::Tag { .. } => &[Capability::TagCreate],
            Self::Branch { .. } => &[Capability::ManagedBranch],
            Self::PullRequest { .. } => &[
                Capability::ManagedPullRequest,
                Capability::PullRequestMetadata,
            ],
            Self::Release { .. } => &[Capability::ReleaseLookup, Capability::ReleaseCreate],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    Tag,
    Release(Release),
    Branch,
    PullRequest(PullRequest),
}

pub trait Forge {
    fn capabilities(&self) -> Result<Vec<Capability>, Error>;

    fn require(&self, required: &[Capability]) -> Result<(), Error> {
        let available = self.capabilities()?;
        for capability in required {
            if !available.contains(capability) {
                return Err(Error::Unsupported(*capability));
            }
        }
        Ok(())
    }

    /// Check capabilities for the entire batch before performing the first write.
    /// Operations are applied in order and can be retried after a partial failure.
    fn apply(&self, changes: &[Change]) -> Result<Vec<Applied>, Error>;
    fn release_by_tag(&self, tag: &Tag) -> Result<Option<Release>, Error>;

    fn pull_request(&self, number: u64) -> Result<Option<PullRequest>, Error>;
}

/// Operations needed to reconcile a release PR identified by same-project head and base.
pub trait ReleasePulls: Forge {
    /// Inspect an annotated version tag without creating it.
    fn inspect_tag(&self, _tag: &Tag, _target: &ObjectId) -> Result<bool, Error> {
        Err(Error::Unsupported(Capability::ReleaseLookup))
    }
    /// Check the persisted release metadata without creating a missing record.
    fn inspect_release(
        &self,
        _tag: &Tag,
        _target: &ObjectId,
        _text: ReleaseText<'_>,
        _prerelease: bool,
    ) -> Result<Option<Release>, Error> {
        Err(Error::Unsupported(Capability::ReleaseLookup))
    }
    /// Whether [`ReleaseComments`] can close issues on this forge.
    fn closes_issues(&self) -> bool {
        false
    }
    fn release_comments(&self) -> Result<ReleaseComments<'_>, Error> {
        Err(Error::Invalid(
            "Release comments require GitHub, GitLab or Bitbucket Cloud",
        ))
    }
    fn discussion(&self, _number: u64) -> Result<Discussion<'_>, Error> {
        Err(Error::Unsupported(Capability::PullRequestMetadata))
    }
    fn bitbucket_cloud(&self) -> Option<&BitbucketCloud> {
        None
    }
    fn github(&self) -> Option<&GitHub> {
        None
    }
    fn package_registry(&self) -> Option<&GitLab> {
        None
    }
    fn drafts(&self) -> Result<Drafts<'_>, Error> {
        Err(Error::Unsupported(Capability::DraftAssets))
    }

    /// Identify the managed PR and its exact integrated commit using forge metadata.
    fn merged_pull(&self, _number: u64, _base: &Branch) -> Result<MergedPull, Error> {
        Err(Error::Unsupported(Capability::ReleaseCreate))
    }
    /// The page that lists the changes between two release tags.
    fn compare_url(&self, _from: &Tag, _to: &Tag) -> Option<String> {
        None
    }
    /// Publish at the verified commit, retaining successfully created tags on failure.
    fn publish_release(&self, tag: &Tag, target: &ObjectId, body: &str) -> Result<(), Error> {
        self.publish_version(tag, target, body, false)
    }
    fn publish_version(
        &self,
        tag: &Tag,
        target: &ObjectId,
        body: &str,
        prerelease: bool,
    ) -> Result<(), Error> {
        let text = ReleaseText {
            title: tag.as_str(),
            body,
            latest: None,
        };
        self.reconcile_version(tag, target, text, prerelease, PublicationMode::Publish)
            .map(|_| ())
    }
    fn reconcile_version(
        &self,
        _tag: &Tag,
        _target: &ObjectId,
        _text: ReleaseText<'_>,
        _prerelease: bool,
        _mode: PublicationMode,
    ) -> Result<ConfirmedRelease, Error> {
        Err(Error::Unsupported(Capability::ReleaseCreate))
    }
    /// Confirm publication without creating a missing tag or release.
    fn verify_candidate(
        &self,
        _tag: &Tag,
        _target: &ObjectId,
        _text: ReleaseText<'_>,
    ) -> Result<(), Error> {
        Err(Error::Unsupported(Capability::ReleaseCreate))
    }
    fn git_remote(&self) -> Result<GitRemote<'_>, Error>;
    fn open_pull(&self, head: &Branch, base: &Branch) -> Result<Option<PullRequest>, Error>;
    fn create_pull(
        &self,
        head: &Branch,
        base: &Branch,
        title: &str,
        body: &str,
    ) -> Result<PullRequest, Error>;
    fn close_pull(&self, number: u64) -> Result<(), Error>;
}
