//! Rebuild a release in a private index. Credentials are only supplied to Git
//! transports against the selected forge. No caller checkout is modified.
use crate::{Branch, Error, ObjectId, Repository, Token, push::ScratchRepository};
use std::{
    collections::BTreeMap,
    env,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
    sync::Arc,
};

mod direct;
pub use direct::PendingDirect;
mod integration;
pub use integration::IntegrationUpdate;
mod preview;
pub use preview::PreviewCheckout;
mod signed;
mod tag;

pub struct GitRemote<'a> {
    pub repository: Repository,
    url: String,
    username: String,
    pub(crate) sequential_direct: bool,
    token: &'a Token,
    /// The API and the app identity GitHub signs managed commits for.
    pub(super) signing: Option<(&'a crate::http::Rest, &'a crate::AppIdentity)>,
}

impl<'a> GitRemote<'a> {
    pub(super) fn new(
        repo: &Repository,
        token: &'a Token,
        url: Option<&str>,
        username: String,
    ) -> Result<Self, Error> {
        if username.is_empty() || username.chars().any(char::is_control) {
            return Err(Error::InvalidResponse);
        }
        let url = url
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://{repo}.git"));
        repo.checked_clone_url(Some(&url))?;
        Ok(Self {
            repository: repo.clone(),
            url,
            token,
            username,
            signing: None,
            sequential_direct: false,
        })
    }

    fn git(&self, dir: &Path) -> Command {
        let mut cmd = git(dir);
        crate::push::credentials(&mut cmd, self.token, &self.username);
        cmd
    }

    fn refs(
        &self,
        dir: &Path,
        base: &Branch,
        head: &Branch,
    ) -> Result<BTreeMap<String, ObjectId>, Error> {
        let out = checked(self.git(dir).args([
            "ls-remote",
            "--refs",
            &self.url,
            &branch_ref(base),
            &branch_ref(head),
            &direct::pending_ref(base),
            "refs/tags/*",
        ]))?;
        out.lines()
            .map(|line| {
                let (id, name) = line.split_once('\t').ok_or(Error::InvalidResponse)?;
                Ok((name.into(), ObjectId::new(id)?))
            })
            .collect()
    }

    /// A competing change during the fetch invalidates this attempt.
    pub fn capture(&self, base: &Branch, head: &Branch) -> Result<Option<ReleaseSnapshot>, Error> {
        self.capture_refs(base, head, true)
    }

    pub fn capture_direct(
        &self,
        base: &Branch,
        head: &Branch,
    ) -> Result<Option<ReleaseSnapshot>, Error> {
        self.capture_refs(base, head, false)
    }

    fn capture_refs(
        &self,
        base: &Branch,
        head: &Branch,
        managed: bool,
    ) -> Result<Option<ReleaseSnapshot>, Error> {
        if head.as_str() != format!("bumpthis/release/{}", base.as_str())
            || base.as_str().starts_with("bumpthis/release/")
        {
            return Err(Error::Invalid("Invalid managed release branch"));
        }
        let dir = ScratchRepository::create()?;
        let refs = self.refs(&dir.0, base, head)?;
        if managed && refs.contains_key(&direct::pending_ref(base)) {
            return Err(Error::Invalid(
                "Finish the pending direct release with --direct before preparing a release pull request.",
            ));
        }
        let target = refs
            .get(&branch_ref(base))
            .ok_or(Error::Invalid("Target branch does not exist"))?
            .clone();
        let previous = refs.get(&branch_ref(head)).filter(|_| managed).cloned();
        let format = if target.as_str().len() == 64 {
            "--object-format=sha256"
        } else {
            "--object-format=sha1"
        };
        checked(git(&dir.0).args(["init", "--template=", format]))?;
        let mut fetch = self.git(&dir.0);
        fetch.args([
            "fetch",
            "--tags",
            "--no-recurse-submodules",
            &self.url,
            target.as_str(),
        ]);
        if let Some(id) = &previous {
            fetch.arg(id.as_str());
        }
        if self.sequential_direct
            && let Some(id) = refs.get(&direct::pending_ref(base))
        {
            fetch.arg(id.as_str());
        }
        let result = checked(&mut fetch);
        if self.refs(&dir.0, base, head)? != refs {
            return Ok(None);
        }
        result?;
        checked(git(&dir.0).args(["update-ref", "--no-deref", "HEAD", target.as_str()]))?;

        let mut snapshot = ReleaseSnapshot {
            instructions: Instructions::default(),
            dir: Arc::new(dir),
            target,
            previous,
            refs,
            base: base.clone(),
            head: head.clone(),
        };
        if let Some(id) = &snapshot.previous {
            snapshot.instructions = managed_parent(self, snapshot.path(), base, id)?.2;
        }
        Ok(Some(snapshot))
    }
}

fn branch_ref(branch: &Branch) -> String {
    format!("refs/heads/{}", branch.as_str())
}

fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.env_clear();
    if let Some(root) = env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        cmd.env("SystemRoot", root);
    }
    cmd.env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap_or(dir))
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_ALLOW_PROTOCOL", "https")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "http.followRedirects=false",
            "-c",
            "user.name=bumpthis",
            "-c",
            "user.email=bumpthis@localhost",
        ])
        .current_dir(dir)
        .stdin(Stdio::null());
    cmd
}

fn stdout(out: Output) -> Result<String, Error> {
    if !out.status.success() {
        return Err(Error::Invalid("Git release operation failed"));
    }
    String::from_utf8(out.stdout).map_err(|_| Error::InvalidResponse)
}
fn checked(cmd: &mut Command) -> Result<String, Error> {
    stdout(cmd.output().map_err(|_| Error::Transport)?)
}

#[derive(Default, Debug, Clone)]
pub struct Instructions {
    pub direct: bool,
    pub api_checks: BTreeMap<String, String>,
    pub version: Option<bumpthis_core::StableVersion>,
    pub notes: Option<String>,
    pub channel: Option<bumpthis_core::CandidateChannel>,
}

impl Instructions {
    pub fn from_message(message: &str) -> Self {
        use bumpthis_core::overrides::{Blocks, trailer};
        Self {
            direct: trailer(message, "Bumpthis-Direct") == Some("true"),
            api_checks: trailer(message, "Bumpthis-Api-Checks")
                .and_then(|value| serde_json::from_str(value).ok())
                .unwrap_or_default(),
            version: trailer(message, "Release-As")
                .and_then(bumpthis_core::StableVersion::parse_release),
            notes: Blocks::parse(message).notes.into_iter().next(),
            channel: trailer(message, "Bumpthis-Prerelease").and_then(|v| v.parse().ok()),
        }
    }
}

const MANAGED_SUBJECT: &str = "chore: prepare release for ";

fn managed_message(
    base: &Branch,
    tree: &str,
    promotion: Option<u64>,
    signoff: Option<&str>,
    instructions: &Instructions,
) -> String {
    let mut message = format!("{MANAGED_SUBJECT}{}", base.as_str());
    if let Some(notes) = &instructions.notes {
        message.push_str(&format!(
            "\n\nBEGIN_RELEASE_NOTES\n{notes}\nEND_RELEASE_NOTES"
        ));
    }
    message.push_str(&format!("\n\nBumpthis-Tree: {tree}"));
    if instructions.direct {
        message.push_str("\nBumpthis-Direct: true");
    }
    if !instructions.api_checks.is_empty() {
        let checks = serde_json::to_string(&instructions.api_checks).expect("string map");
        message.push_str(&format!("\nBumpthis-Api-Checks: {checks}"));
    }
    if let Some(version) = &instructions.version {
        message.push_str(&format!("\nRelease-As: {version}"));
    }
    if let Some(channel) = &instructions.channel {
        message.push_str(&format!("\nBumpthis-Prerelease: {}", channel.as_str()));
    }
    if let Some(number) = promotion {
        message.push_str(&format!("\nBumpthis-Promote: {number}"));
    }
    if let Some(identity) = signoff {
        message.push_str(&format!("\nSigned-off-by: {identity}"));
    }
    message
}

fn managed_commit(
    dir: &Path,
    base: &Branch,
    tree: &str,
    parent: &str,
    promotion: Option<u64>,
    signoff: Option<&str>,
    instructions: &Instructions,
) -> Result<ObjectId, Error> {
    let timestamp = checked(git(dir).args(["show", "-s", "--format=%ct", parent]))?;
    let date = format!("@{} +0000", timestamp.trim_end());
    let message = managed_message(base, tree, promotion, signoff, instructions);
    let id = checked(
        git(dir)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args(["commit-tree", tree, "-p", parent, "-m", &message]),
    )?;
    ObjectId::new(id.trim_end())
}

fn managed_parent(
    remote: &GitRemote,
    dir: &Path,
    base: &Branch,
    head: &ObjectId,
) -> Result<(ObjectId, Option<u64>, Instructions), Error> {
    let body = checked(git(dir).args(["show", "-s", "--format=%B", head.as_str()]))?;
    let body = body.trim_end_matches('\n');
    let (trailers, signoff) = body
        .rsplit_once("\nSigned-off-by: ")
        .filter(|(_, value)| !value.is_empty() && !value.contains(char::is_control))
        .map_or((body, None), |(before, identity)| (before, Some(identity)));
    let instructions = Instructions::from_message(body);
    let promotion = trailers
        .lines()
        .last()
        .and_then(|line| line.strip_prefix("Bumpthis-Promote: "))
        .and_then(|n| n.parse().ok());
    let info = checked(git(dir).args(["show", "-s", "--format=%T %P", head.as_str()]))?;
    let fields: Vec<_> = info.split_whitespace().collect();
    if let [tree, parent] = fields.as_slice() {
        let recognized = if let Some((api, signer)) = remote.signing {
            body.trim_end_matches('\n')
                == managed_message(base, tree, promotion, signoff, &instructions)
                && signed::verified_head(api, signer, head)?
        } else {
            managed_commit(dir, base, tree, parent, promotion, signoff, &instructions)? == *head
        };
        if recognized {
            return Ok((ObjectId::new(parent)?, promotion, instructions));
        }
    }
    Err(Error::Invalid(
        "Unrecognised manual edit on the managed release branch. Preserve or remove the edit before retrying.",
    ))
}

pub struct IntegratedRelease {
    reviewed: ObjectId,
    /// API decisions from the verified managed head, including squash integrations.
    pub api_checks: BTreeMap<String, String>,
    dir: Arc<ScratchRepository>,
    pub parent: ObjectId,
    pub commit: ObjectId,
    /// Original candidate PR explicitly selected by the managed promotion.
    pub promotion: Option<u64>,
}

impl IntegratedRelease {
    /// Check declared outputs even when the generation step left a file unchanged.
    pub fn verify_command_paths(&self, paths: &[String]) -> Result<(), Error> {
        if paths.is_empty() {
            return Ok(());
        }
        let differences = checked(
            git(self.path())
                .args([
                    "--literal-pathspecs",
                    "diff",
                    "--name-only",
                    self.reviewed.as_str(),
                    self.commit.as_str(),
                    "--",
                ])
                .args(paths),
        )?;
        if !differences.is_empty() {
            return Err(Error::Invalid(
                "Generated files differ from the reviewed release commit",
            ));
        }
        Ok(())
    }

    /// Build scripts and workspace dependencies can read files outside the selected crate.
    pub fn require_checked_base(&self) -> Result<(), Error> {
        let prior = format!("{}^1^{{tree}}", self.commit.as_str());
        let checked_tree = format!("{}^{{tree}}", self.parent.as_str());
        let trees = checked(git(self.path()).args(["rev-parse", &prior, &checked_tree]))?;
        let mut lines = trees.lines();
        if lines.next() != lines.next() {
            return Err(Error::Invalid(
                "Release base changed after the Rust API check. Refresh the release pull request and run the check again.",
            ));
        }
        Ok(())
    }

    /// Materialize only the verified integration in this private repository for packaging.
    pub fn checkout(&self) -> Result<(), Error> {
        checked(git(self.path()).args(["checkout", "--detach", self.commit.as_str()]))?;
        Ok(())
    }

    /// Rebuild the permitted promotion from the verified candidate, then compare the entire merged tree.
    pub fn verify_promotion(
        &self,
        candidate: &ObjectId,
        edits: &ReleaseEdits,
    ) -> Result<(), Error> {
        let prior =
            checked(git(self.path()).args(["rev-parse", &format!("{}^1", self.commit.as_str())]))?;
        if self.parent != *candidate || prior.trim_end() != candidate.as_str() {
            return Err(Error::Invalid(
                "Promotion must integrate directly on the verified candidate",
            ));
        }
        let tree = checked(
            git(self.path()).args(["rev-parse", &format!("{}^{{tree}}", self.commit.as_str())]),
        )?;
        if edited_tree(self.path(), candidate, edits)?.as_str() != tree.trim_end() {
            return Err(Error::Invalid(
                "Promotion contains changes outside the stable version, changelog or lockfile edits",
            ));
        }
        Ok(())
    }

    /// Include target-branch changes up to integration, excluding the release edits.
    pub fn select_integration_parent(&self) -> Result<(), Error> {
        checked(git(self.path()).args([
            "update-ref",
            "--no-deref",
            "HEAD",
            &format!("{}^1", self.commit.as_str()),
        ]))?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.dir.0
    }
}

impl GitRemote<'_> {
    /// Fetch the PR's historical head independently of the reusable managed ref.
    pub fn integrated_release(
        &self,
        base: &Branch,
        pull: &crate::MergedPull,
    ) -> Result<IntegratedRelease, Error> {
        self.integrated(base, &pull.head, &pull.integrated, false)
    }

    fn integrated(
        &self,
        base: &Branch,
        head: &ObjectId,
        revision: &ObjectId,
        direct: bool,
    ) -> Result<IntegratedRelease, Error> {
        let dir = ScratchRepository::create()?;
        let root = &dir.0;
        let format = if revision.as_str().len() == 64 {
            "--object-format=sha256"
        } else {
            "--object-format=sha1"
        };
        checked(git(root).args(["init", "--template=", format]))?;
        checked(self.git(root).args([
            "fetch",
            "--tags",
            "--no-recurse-submodules",
            &self.url,
            &format!("{}:refs/heads/target", branch_ref(base)),
            head.as_str(),
        ]))?;
        let (parent, promotion, instructions) = managed_parent(self, root, base, head)?;
        if instructions.direct != direct {
            return Err(Error::Invalid("Unexpected release commit kind"));
        }
        let integrated = revision.as_str();
        let prior = format!("{integrated}^1");
        // The integration must be on the target's first-parent line, even if its tip advanced.
        let history = checked(git(root).args([
            "rev-list",
            "--first-parent",
            "refs/heads/target",
            &format!("^{prior}"),
        ]))?;
        if !history.lines().any(|id| id == integrated) {
            return Err(Error::Invalid(
                "Integrated commit is outside the target branch's first-parent history",
            ));
        }
        checked(git(root).args(["merge-base", "--is-ancestor", parent.as_str(), &prior]))?;
        // Match the exact path, mode and blob transitions. This accepts merge,
        // squash and rebase integrations while rejecting conflict resolutions
        // that changed the prepared release. Unrelated base changes are fine.
        let changes = |from: &str, to: &str| {
            checked(git(root).args([
                "diff-tree",
                "-r",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                "--no-commit-id",
                from,
                to,
            ]))
        };
        let expected = changes(parent.as_str(), head.as_str())?;
        if expected.is_empty() || changes(&prior, integrated)? != expected {
            return Err(Error::Invalid(
                "Integrated changes differ from the managed release commit",
            ));
        }
        Ok(IntegratedRelease {
            reviewed: head.clone(),
            api_checks: instructions.api_checks,
            dir: Arc::new(dir),
            parent,
            commit: revision.clone(),
            promotion,
        })
    }
}

pub struct ReleaseSnapshot {
    pub instructions: Instructions,
    dir: Arc<ScratchRepository>,
    pub target: ObjectId,
    pub previous: Option<ObjectId>,
    refs: BTreeMap<String, ObjectId>,
    base: Branch,
    head: Branch,
}

impl ReleaseSnapshot {
    /// Whether the message shows that release preparation for this target wrote the commit.
    /// A squash or an edited message can drop this evidence.
    pub fn is_managed_commit(&self, commit: &ObjectId) -> Result<bool, Error> {
        let message =
            checked(git(self.path()).args(["show", "-s", "--format=%B", commit.as_str()]))?;
        let other_target = message
            .lines()
            .next()
            .and_then(|subject| subject.strip_prefix(MANAGED_SUBJECT))
            .is_some_and(|target| target != self.base.as_str());
        Ok(!other_target && bumpthis_core::overrides::trailer(&message, "Bumpthis-Tree").is_some())
    }

    /// Build the same file tree the managed commit would contain.
    pub fn planned_tree(&self, edits: &ReleaseEdits) -> Result<ObjectId, Error> {
        edited_tree(self.path(), &self.target, edits)
    }

    pub fn path(&self) -> &Path {
        &self.dir.0
    }

    /// Compare the planned tree, parent and trailers in the private snapshot.
    pub fn matches_plan(
        &self,
        edits: &ReleaseEdits,
        promotion: Option<u64>,
        signoff: Option<&str>,
        instructions: &Instructions,
    ) -> Result<bool, Error> {
        let tree = edited_tree(self.path(), &self.target, edits)?;
        let Some(previous) = &self.previous else {
            return Ok(false);
        };
        let message = managed_message(&self.base, tree.as_str(), promotion, signoff, instructions);
        let info = checked(git(self.path()).args([
            "show",
            "-s",
            "--format=%T %P%n%B",
            previous.as_str(),
        ]))?;
        Ok(info.trim_end_matches('\n')
            == format!("{} {}\n{message}", tree.as_str(), self.target.as_str()))
    }

    pub fn prepare(&self, edits: &BTreeMap<String, String>) -> Result<ObjectId, Error> {
        self.prepare_for(edits, None)
    }

    pub fn prepare_for(
        &self,
        edits: &BTreeMap<String, String>,
        promotion: Option<u64>,
    ) -> Result<ObjectId, Error> {
        self.prepare_local(
            &write_edits(edits),
            promotion,
            None,
            &Instructions::default(),
        )
    }

    pub fn prepare_local(
        &self,
        edits: &ReleaseEdits,
        promotion: Option<u64>,
        signoff: Option<&str>,
        instructions: &Instructions,
    ) -> Result<ObjectId, Error> {
        let tree = edited_tree(self.path(), &self.target, edits)?;
        managed_commit(
            self.path(),
            &self.base,
            tree.as_str(),
            self.target.as_str(),
            promotion,
            signoff,
            instructions,
        )
    }

    /// Check the target, tags and managed head around the forge operation.
    pub fn current(
        &self,
        remote: &GitRemote<'_>,
        expected: Option<&ObjectId>,
    ) -> Result<bool, Error> {
        let mut refs = remote.refs(self.path(), &self.base, &self.head)?;
        let head = refs.remove(&branch_ref(&self.head));
        let mut recorded = self.refs.clone();
        recorded.remove(&branch_ref(&self.head));
        Ok(head.as_ref() == expected && refs == recorded)
    }

    /// Compare-and-swap also when the branch is expected to be absent.
    pub fn publish(&self, remote: &GitRemote<'_>, commit: &ObjectId) -> Result<bool, Error> {
        if !self.current(remote, self.previous.as_ref())? {
            return Ok(false);
        }
        if self.previous.as_ref() == Some(commit) {
            return Ok(true);
        }
        let name = branch_ref(&self.head);
        let lease = format!(
            "--force-with-lease={name}:{}",
            self.previous.as_ref().map_or("", ObjectId::as_str)
        );
        let spec = format!("{}:{name}", commit.as_str());
        let result = checked(remote.git(self.path()).args([
            "push",
            "--porcelain",
            &lease,
            &remote.url,
            &spec,
        ]));
        if result.is_err() && !self.current(remote, self.previous.as_ref())? {
            return Ok(false);
        }
        result.map(|_| true)
    }
}

fn write_object(root: &Path, kind: &str, text: &str) -> Result<ObjectId, Error> {
    let mut child = git(root)
        .args(["hash-object", "-t", kind, "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| Error::Transport)?;
    let sent = child.stdin.take().unwrap().write_all(text.as_bytes());
    let hash = stdout(child.wait_with_output().map_err(|_| Error::Transport)?)?;
    sent.map_err(|_| Error::Transport)?;
    ObjectId::new(hash.trim_end())
}

/// Complete contents for added or updated paths, or None to remove a tracked file.
pub type ReleaseEdits = BTreeMap<String, Option<String>>;

pub(super) fn write_edits(files: &BTreeMap<String, String>) -> ReleaseEdits {
    files
        .iter()
        .map(|(path, text)| (path.clone(), Some(text.clone())))
        .collect()
}

/// Write exact blobs in a private index, preserving existing modes and rejecting symlinks.
fn edited_tree(root: &Path, parent: &ObjectId, edits: &ReleaseEdits) -> Result<ObjectId, Error> {
    // Publication may subsequently check out the verified commit for packaging.
    let index = || {
        let mut cmd = git(root);
        cmd.env("GIT_INDEX_FILE", root.join(".git/bumpthis-release-index"));
        cmd
    };
    checked(index().args(["read-tree", parent.as_str()]))?;
    for (path, text) in edits {
        let mut prefix = String::new();
        let mut mode = String::from("100644");
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if matches!(part, "" | "." | "..")
                || part.eq_ignore_ascii_case(".git")
                || part.contains(['\\', '\0'])
            {
                return Err(Error::Invalid("Invalid release file path"));
            }
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let entry = checked(git(root).args([
                "--literal-pathspecs",
                "ls-tree",
                parent.as_str(),
                "--",
                &prefix,
            ]))?;
            if !entry.is_empty() {
                let actual = entry
                    .split_whitespace()
                    .next()
                    .ok_or(Error::InvalidResponse)?;
                if parts.peek().is_some() && actual == "040000" {
                    continue;
                }
                if parts.peek().is_none() && matches!(actual, "100644" | "100755") {
                    mode = actual.into();
                } else {
                    return Err(Error::Invalid(
                        "Release file path conflicts with a tracked entry",
                    ));
                }
            }
        }
        let Some(text) = text else {
            checked(index().args(["update-index", "--force-remove", "--", path]))?;
            continue;
        };
        let blob = write_object(root, "blob", text)?;
        checked(index().args([
            "update-index",
            "--add",
            "--cacheinfo",
            &mode,
            blob.as_str(),
            path,
        ]))?;
    }
    ObjectId::new(checked(index().arg("write-tree"))?.trim_end())
}
