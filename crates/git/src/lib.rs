//! Read release state from stable tags reachable from HEAD.

mod command_config;
mod corrections;
mod edit;
pub use edit::{check_edits, has_edit_conflict, manifest_paths, manifest_sources, stage_edits};
mod files;
mod merges;
mod paths;
mod pull_requests;
pub use pull_requests::{MergeStrategy, PullRequests};
mod revert;
mod scratch;
mod snapshot;
pub use snapshot::{ApiSnapshots, ReleaseCheckout};
mod tag;

pub use bumpthis_core::Diagnostic as Error;
use bumpthis_core::{Location, VersionScheme};
pub use bumpthis_core::{StableVersion, VersionLine};
pub use files::{
    RootFile, changeset_paths, directory_history, directory_renames, discover_worktree,
    line_origin, line_source, read_root_files, read_root_files_bounded, resolve_commit,
    workspace_paths, worktree_root,
};
pub use paths::{ComponentHistory, ProposedChange};
pub mod preview;
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
pub use tag::TagFormat;

fn file_error(path: &Path, cause: std::io::Error, suggestion: &str) -> Error {
    Error::new("git.file_access", cause.to_string(), suggestion)
        .at(Location::File(path.display().to_string()))
}

struct GitOutput<'a> {
    output: Output,
    repository: &'a Path,
}

fn capture<'a>(path: &'a Path, command: &mut Command) -> Result<GitOutput<'a>, Error> {
    let output = command.current_dir(path).output().map_err(|cause| {
        Error::new(
            "git.cannot_run",
            format!("Could not run Git: {cause}"),
            "Check directory access and run `git --version` to verify the installation.",
        )
        .at(Location::Repository(path.display().to_string()))
    })?;
    Ok(GitOutput {
        output,
        repository: path,
    })
}

/// Start an offline Git process with an allowlisted environment.
fn local_git() -> Command {
    let mut command = Command::new("git");
    command.env_clear();
    for key in ["PATH", "SystemRoot"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command
        .env("GIT_ALLOW_PROTOCOL", "")
        // Git before 2.44 rejects the matching option but ignores the variable.
        .env("GIT_NO_LAZY_FETCH", "1")
        .arg("--no-replace-objects");
    command
}

fn git_command() -> Result<Command, Error> {
    let mut command = local_git();
    // Git itself must evaluate protected configuration for the caller's
    // checkout, including includes, empty resets, and home-relative paths.
    for key in [
        "HOME",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "XDG_CONFIG_HOME",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_CONFIG_GLOBAL",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command_config::apply(&mut command)?;
    command.args(["--no-optional-locks", "-c", "credential.helper="]);
    Ok(command)
}

fn git<'a>(path: &'a Path, args: &[&str]) -> Result<GitOutput<'a>, Error> {
    capture(path, git_command()?.args(args))
}

fn output_bytes(result: GitOutput<'_>) -> Result<Vec<u8>, Error> {
    if !result.output.status.success() {
        return Err(Error::new(
            "git.command_failed",
            format!(
                "Git failed ({}): {}",
                result.output.status,
                String::from_utf8_lossy(&result.output.stderr).trim_end()
            ),
            "Open the intended Git repository and run `git rev-parse --git-dir` to check access.",
        )
        .at(Location::Repository(
            result.repository.display().to_string(),
        )));
    }
    Ok(result.output.stdout)
}

fn output_text(result: GitOutput<'_>) -> Result<String, Error> {
    let repo = result.repository;
    String::from_utf8(output_bytes(result)?).map_err(|e| {
        Error::new(
            "git.invalid_output",
            format!("Git returned invalid UTF-8: {e}"),
            "Check the repository paths and refs for invalid UTF-8.",
        )
        .at(Location::Repository(repo.display().to_string()))
    })
}

fn invalid_object(message: impl Into<String>, commit: &str) -> Error {
    Error::new(
        "git.invalid_object",
        message,
        "Run `git fsck --full` and restore the object from a complete clone.",
    )
    .at(Location::Commit(commit.into()))
}

#[derive(Debug)]
pub struct Release {
    pub tag: String,
    pub version: StableVersion,
    pub commit: String,
}

/// Merge messages are always retained for explanation. Only a conventional
/// message on a resolution-changing merge is eligible to affect the release.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CommitKind {
    Ordinary,
    /// Retained for release footers or their reversals outside the selected paths.
    OverrideOnly,
    Merge {
        resolution_change: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub author: String,
    pub kind: CommitKind,
    /// A version footer attributed to this component by its paths or explicit name.
    pub release_as: Option<String>,
    pub id: String,
    pub short_id: String,
    pub subject: String,
    pub message: String,
    pub parents: Vec<String>,
    pub revert: Option<bumpthis_core::RevertTarget<String>>,
}

#[derive(Debug)]
pub struct ReleaseState {
    component: Option<String>,
    zero_version: StableVersion,
    footer_commits: BTreeSet<String>,
    pub corrections: corrections::Corrections,
    pub pull_requests: PullRequests,
    /// Target commit and its UTC committer date, before filtering by component.
    pub target: Option<BuildTarget>,
    /// Versions and peeled commit IDs in the reachable tag namespace.
    pub version_tags: Vec<(String, String)>,
    /// Reachable matching tags whose version text the selected scheme cannot use.
    pub ignored_tags: Vec<Error>,
    pub last_release: Option<Release>,
    /// All unreleased commits, with each parent before its children.
    pub commits: Vec<Commit>,
}

impl ReleaseState {
    /// Keep unreleased history touching a component's repository-relative path.
    pub fn retain_component_path(
        &mut self,
        directory: &Path,
        component: &Path,
    ) -> Result<(), Error> {
        paths::Ownership::new([component]).retain(self, directory, component, None)
    }

    /// Apply first-release policy to a bump decision. No qualifying change
    /// (for example only chores) stays None, even with an initial override.
    pub fn next_version(
        &self,
        bumped: Option<StableVersion>,
        initial: Option<StableVersion>,
    ) -> Option<StableVersion> {
        bumped.map(|version| {
            if self.last_release.is_some() {
                version
            } else {
                initial.unwrap_or_else(|| StableVersion::parse("0.1.0").unwrap())
            }
        })
    }

    pub fn current_version(&self) -> &str {
        self.current_stable_version().as_str()
    }

    pub fn current_stable_version(&self) -> &StableVersion {
        self.last_release
            .as_ref()
            .map_or(&self.zero_version, |r| &r.version)
    }
}

/// Resolve the fetch URLs of the selected remote, or of all configured remotes.
pub fn remote_urls(directory: &Path, selected: Option<&str>) -> Result<Vec<String>, Error> {
    let names = output_text(git(directory, &["remote"])?)?;
    let mut urls = Vec::new();
    for name in names
        .lines()
        .filter(|name| selected.is_none_or(|s| s == *name))
    {
        let output = output_text(git(directory, &["remote", "get-url", "--all", "--", name])?)?;
        urls.extend(output.lines().map(String::from));
    }
    Ok(urls)
}

/// Read the full branch name, or None when HEAD is detached.
pub fn current_branch(path: &Path) -> Result<Option<String>, Error> {
    let result = git(path, &["symbolic-ref", "--quiet", "HEAD"])?;
    if result.output.status.code() == Some(1) {
        return Ok(None);
    }
    let reference = output_text(result)?;
    Ok(reference
        .trim_end_matches('\n')
        .strip_prefix("refs/heads/")
        .map(str::to_owned))
}

/// Resolve HEAD once. An unborn branch has no commit to compare against.
pub fn head_commit(path: &Path) -> Result<Option<String>, Error> {
    let head = git(path, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?;
    if head.output.status.code() == Some(1) {
        let reference = output_text(git(path, &["symbolic-ref", "--quiet", "HEAD"])?)?;
        let reference = reference.trim_end();
        // Git before 2.43 has no `show-ref --exists`. This lists a reference even
        // if its commit is missing, and only warns about an unreadable one.
        let listed = git(path, &["for-each-ref", "--format=%(refname)", reference])?;
        let unreadable = !listed.output.stderr.is_empty();
        let names = output_text(listed)?;
        if !unreadable && names.lines().all(|name| name != reference) {
            return Ok(None);
        }
        return Err(invalid_object(
            "HEAD does not point to a readable commit",
            "HEAD",
        ));
    }
    Ok(Some(output_text(head)?.trim_end().to_owned()))
}

/// UTC committer date of the immutable snapshot used to edit version files.
pub fn commit_date(root: &Path, revision: &str) -> Result<String, Error> {
    let commit = resolve_commit(root, revision)?;
    let mut command = git_command()?;
    let output = capture(
        root,
        command.env("TZ", "UTC0").args([
            "show",
            "-s",
            "--no-show-signature",
            "--date=format-local:%Y-%m-%d",
            "--format=%cd",
            &commit,
            "--",
        ]),
    )?;
    Ok(output_text(output)?.trim_end().to_owned())
}

#[derive(Clone, Debug)]
pub struct BuildTarget {
    pub id: String,
    pub utc_date: String,
}

#[derive(Default)]
struct History {
    graph: HashMap<String, Commit>,
    target: Option<BuildTarget>,
}

fn history(path: &Path) -> Result<History, Error> {
    let Some(head) = head_commit(path)? else {
        return Ok(History::default());
    };
    history_at(path, &head)
}

fn history_at(path: &Path, head: &str) -> Result<History, Error> {
    let mut command = git_command()?;
    let output = capture(
        path,
        command.env("TZ", "UTC0").args([
            "log",
            "-z",
            "--no-show-signature",
            "--no-color",
            "--no-notes",
            "--no-decorate",
            "--no-patch",
            "--encoding=UTF-8",
            "--date=format-local:%Y-%m-%d",
            "--format=%H%x00%cd%x00%h%x00%an%x00%P%x00%s%x00%B",
            head,
            "--",
        ]),
    )?;
    let bytes = output_bytes(output).map_err(|e| e.at(Location::Commit(head.into())))?;
    let text = String::from_utf8_lossy(&bytes);
    let mut fields = text.split_terminator('\0');
    let mut history = History::default();
    while let Some(id) = fields.next() {
        let date = fields
            .next()
            .ok_or_else(|| invalid_object("missing committer date", id))?;
        if id == head {
            history.target = Some(BuildTarget {
                id: head.into(),
                utc_date: date.into(),
            });
        }
        let short_id = fields
            .next()
            .ok_or_else(|| invalid_object("missing abbreviated Git id", id))?;
        let author = fields
            .next()
            .ok_or_else(|| invalid_object("missing Git author", id))?;
        let parents = fields
            .next()
            .ok_or_else(|| invalid_object("missing Git parents", id))?;
        let subject = fields
            .next()
            .ok_or_else(|| invalid_object("missing Git subject", id))?;
        let message = fields
            .next()
            .ok_or_else(|| invalid_object("missing Git commit message", id))?;
        history.graph.insert(
            id.to_owned(),
            Commit {
                kind: CommitKind::Ordinary,
                release_as: None,
                author: author.to_owned(),
                id: id.to_owned(),
                short_id: short_id.to_owned(),
                subject: subject.to_owned(),
                revert: None,
                parents: parents.split_whitespace().map(str::to_owned).collect(),
                message: message.to_owned(),
            },
        );
    }
    Ok(history)
}

/// List UTF-8 tag names on commits reachable from the checkout, including annotated tags.
pub fn reachable_tags(path: &Path) -> Result<Vec<String>, Error> {
    let Some(head) = head_commit(path)? else {
        return Ok(Vec::new());
    };
    reachable_tags_at(path, &head)
}

/// Check the exact tag ref, including tags outside the target's history.
pub fn tag_exists(path: &Path, tag: &str) -> Result<bool, Error> {
    let reference = format!("refs/tags/{tag}");
    let result = git(path, &["show-ref", "--verify", "--quiet", &reference])?;
    if result.output.status.code() == Some(1) {
        return Ok(false);
    }
    output_bytes(result).map(|_| true)
}

/// List tags reachable from this commit, independently of the current checkout.
pub fn reachable_tags_at(path: &Path, commit: &str) -> Result<Vec<String>, Error> {
    tags_in_range(path, commit, None)
}

/// Tags reachable at the revision and, optionally, containing an input commit.
pub fn tags_in_range(
    path: &Path,
    revision: &str,
    contains: Option<&str>,
) -> Result<Vec<String>, Error> {
    let mut args = vec![
        "for-each-ref",
        "--sort=refname",
        "--format=%(refname:strip=2)",
        "--merged",
        revision,
    ];
    if let Some(id) = contains {
        args.extend(["--contains", id]);
    }
    args.push("refs/tags/");
    let tags = output_bytes(git(path, &args)?)?;
    Ok(tags
        .split(|&b| b == b'\n')
        .filter(|tag| !tag.is_empty())
        .filter_map(|tag| str::from_utf8(tag).ok().map(str::to_owned))
        .collect())
}

/// List the component's newer stable versions on every branch in the fetched repository.
pub fn newer_releases(
    path: &Path,
    format: &TagFormat,
    version: &StableVersion,
) -> Result<Vec<StableVersion>, Error> {
    newer_releases_for_scheme(path, format, version, VersionScheme::SemVer)
}

pub fn newer_releases_for_scheme(
    path: &Path,
    format: &TagFormat,
    version: &StableVersion,
    scheme: VersionScheme,
) -> Result<Vec<StableVersion>, Error> {
    let scheme = scheme.implementation();
    let refs = tag_refs(path)?;
    Ok(refs
        .split(|&byte| byte == b'\n')
        .filter_map(|row| str::from_utf8(row).ok()?.split_once('\0'))
        .filter_map(|(_, tag)| scheme.parse_stable(format.version_text(tag)?))
        .filter(|other| scheme.compare(other, version).is_gt())
        .collect())
}

/// Find the component's highest stable tag below this version that the commit contains.
pub fn previous_release_tag(
    path: &Path,
    commit: &str,
    format: &TagFormat,
    version: &StableVersion,
) -> Result<Option<String>, Error> {
    previous_release_tag_for_scheme(path, commit, format, version, VersionScheme::SemVer)
}

pub fn previous_release_tag_for_scheme(
    path: &Path,
    commit: &str,
    format: &TagFormat,
    version: &StableVersion,
    scheme: VersionScheme,
) -> Result<Option<String>, Error> {
    if scheme == VersionScheme::CalVer {
        let history = history_at(path, &resolve_commit(path, commit)?)?;
        return Ok(
            release_tags(path, format, None, &tag_refs(path)?, &history, scheme)?
                .last
                .map(|release| release.tag),
        );
    }
    let scheme = scheme.implementation();
    Ok(reachable_tags_at(path, commit)?
        .into_iter()
        .filter_map(|tag| Some((scheme.parse_stable(format.version_text(&tag)?)?, tag)))
        .filter(|(other, _)| scheme.compare(other, version).is_lt())
        .max_by(|(a, _), (b, _)| scheme.compare(a, b))
        .map(|(_, tag)| tag))
}

fn tag_refs(path: &Path) -> Result<Vec<u8>, Error> {
    output_bytes(git(
        path,
        &[
            "for-each-ref",
            "--sort=refname",
            "--format=%(objectname)%00%(refname:strip=2)",
            "refs/tags/",
        ],
    )?)
}

fn tagged_commit(path: &Path, oid: &str, tag: &str) -> Result<Option<String>, Error> {
    let target = format!("{oid}^{{commit}}");
    let peeled = git(path, &["rev-parse", "--verify", "--quiet", &target])?;
    if peeled.output.status.code() == Some(1) {
        return Ok(None);
    }
    let id = output_text(peeled)
        .map_err(|e| e.at(Location::Tag(tag.into())))?
        .trim_end()
        .to_owned();
    Ok(Some(id))
}

/// Pin all locally available release-tag commits, including divergent maintenance lines.
pub fn release_tag_commits(path: &Path, formats: &[TagFormat]) -> Result<BTreeSet<String>, Error> {
    release_tag_commits_matching(path, |tag| {
        formats
            .iter()
            .filter_map(|format| format.version_text(tag))
            .any(|version| {
                bumpthis_core::ReleaseVersion::parse(version).is_some()
                    || version.contains("-nightly.")
            })
    })
}

pub fn release_tag_commits_for_schemes<'a>(
    path: &Path,
    formats: impl Iterator<Item = (&'a TagFormat, VersionScheme)> + Clone,
) -> Result<BTreeSet<String>, Error> {
    release_tag_commits_matching(path, |tag| {
        formats.clone().any(|(format, scheme)| {
            format.version_text(tag).is_some_and(|version| {
                let scheme = scheme.implementation();
                scheme.parse_stable(version).is_some() || scheme.prerelease_tag(version).is_some()
            })
        })
    })
}

fn release_tag_commits_matching(
    path: &Path,
    is_release: impl Fn(&str) -> bool,
) -> Result<BTreeSet<String>, Error> {
    let mut commits = BTreeSet::new();
    for record in tag_refs(path)?.split(|b| *b == b'\n') {
        let Some((oid, tag)) = str::from_utf8(record)
            .ok()
            .and_then(|line| line.split_once('\0'))
        else {
            continue;
        };
        if is_release(tag)
            && let Some(commit) = tagged_commit(path, oid, tag)?
        {
            commits.insert(commit);
        }
    }
    Ok(commits)
}

#[derive(Default)]
struct ReleaseTags {
    last: Option<Release>,
    reachable: Vec<(String, String)>,
    ignored: Vec<Error>,
}

fn release_tags(
    path: &Path,
    format: &TagFormat,
    line: Option<&VersionLine>,
    tags: &[u8],
    history: &History,
    selector: VersionScheme,
) -> Result<ReleaseTags, Error> {
    let graph = &history.graph;
    let scheme = selector.implementation();
    let distance = if selector == VersionScheme::CalVer {
        distances(history)
    } else {
        HashMap::new()
    };
    let mut result = ReleaseTags::default();
    let mut top: Vec<Release> = Vec::new();
    for record in tags.split(|b| *b == b'\n') {
        // A tag outside UTF-8 cannot match a UTF-8 template and a SemVer.
        let Some((oid, tag)) = str::from_utf8(record)
            .ok()
            .and_then(|line| line.split_once('\0'))
        else {
            continue;
        };
        let Some(text) = format.version_text(tag) else {
            continue;
        };
        let version = scheme.parse_stable(text);
        let prerelease = version
            .is_none()
            .then(|| scheme.prerelease_tag(text))
            .flatten();
        let ignored = version.is_none() && prerelease.is_none();
        if ignored && !scheme.ignored_tag(text) {
            continue;
        }
        let Some(id) = tagged_commit(path, oid, tag)? else {
            continue;
        };
        if !graph.contains_key(&id) {
            continue;
        }
        if ignored {
            result.ignored.push(Error::new(
                "git.ignored_version_tag",
                format!("Tag '{tag}' is ignored because its version is outside the selected scheme."),
                "Use a tag with a supported version, or set initial-version or Release-As to start a new release line.",
            ).at(Location::Tag(tag.to_owned())));
            continue;
        }
        let spelling = version
            .as_ref()
            .map(StableVersion::as_str)
            .or(prerelease.as_deref())
            .unwrap();
        result.reachable.push((spelling.to_owned(), id.clone()));
        let Some(version) = version else { continue };
        if line.is_some_and(|line| !line.contains_with(&version, scheme)) {
            continue;
        }
        if let Some(best) = top.first() {
            match distance
                .get(best.commit.as_str())
                .cmp(&distance.get(id.as_str()))
                .then_with(|| scheme.compare(&version, &best.version))
            {
                Ordering::Less => continue,
                Ordering::Greater => top.clear(),
                Ordering::Equal => {}
            }
        }
        top.push(Release {
            tag: tag.to_owned(),
            version,
            commit: id,
        });
    }
    if let Some(first) = top.first()
        && let Some(other) = top.iter().find(|r| r.commit != first.commit)
    {
        return Err(Error::new(
            "git.ambiguous_release",
            format!(
                "ambiguous last release: {} at {} and {} at {}",
                first.tag, first.commit, other.tag, other.commit
            ),
            "Use distinct versions for releases on different commits.",
        )
        .at(Location::Tag(first.tag.clone())));
    }
    result.last = top.into_iter().next();
    Ok(result)
}

fn distances(history: &History) -> HashMap<&str, usize> {
    let mut distance = HashMap::new();
    let mut queue = VecDeque::new();
    if let Some(target) = &history.target {
        queue.push_back((target.id.as_str(), 0));
    }
    while let Some((id, depth)) = queue.pop_front() {
        if let std::collections::hash_map::Entry::Vacant(entry) = distance.entry(id)
            && let Some(commit) = history.graph.get(id)
        {
            entry.insert(depth);
            queue.extend(commit.parents.iter().map(|p| (p.as_str(), depth + 1)));
        }
    }
    distance
}

fn released_history(graph: &HashMap<String, Commit>, release: Option<&Release>) -> HashSet<String> {
    let mut released = HashSet::new();
    let mut stack: Vec<_> = release.into_iter().map(|r| &r.commit).collect();
    while let Some(id) = stack.pop() {
        if released.insert(id.clone()) {
            stack.extend(&graph[id].parents);
        }
    }
    released
}

/// Whether Git has recorded a shallow boundary in this checkout.
pub fn is_shallow_repository(path: &Path) -> Result<bool, Error> {
    let shallow = output_text(git(path, &["rev-parse", "--is-shallow-repository"])?)?;
    Ok(shallow.trim_end() == "true")
}

/// A shallow boundary hides parents. It must be on the released side, and
/// an emitted commit must be provably outside that hidden history.
fn check_shallow(
    path: &Path,
    graph: &HashMap<String, Commit>,
    released: &HashSet<String>,
) -> Result<(), Error> {
    if !is_shallow_repository(path)? {
        return Ok(());
    }
    let file = output_text(git(
        path,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "shallow",
        ],
    )?)?;
    let file = Path::new(file.trim_end());
    let boundaries = fs::read_to_string(file).map_err(|e| {
        file_error(
            file,
            e,
            "Check that the shallow boundary file exists and is readable.",
        )
    })?;
    let incomplete = || {
        Error::new(
            "git.incomplete_history",
            "incomplete Git history",
            "Run `git fetch --unshallow --tags` to fetch full history and tags.",
        )
        .at(Location::Repository(path.display().to_string()))
    };
    let mut children = HashMap::<&str, Vec<&str>>::new();
    for (id, commit) in graph {
        for parent in &commit.parents {
            children.entry(parent).or_default().push(id);
        }
    }
    for boundary in boundaries.lines().filter(|id| graph.contains_key(*id)) {
        if !released.contains(boundary) {
            return Err(incomplete());
        }
        let mut descendants = HashSet::new();
        let mut stack = vec![boundary];
        while let Some(id) = stack.pop() {
            if descendants.insert(id)
                && let Some(next) = children.get(id)
            {
                stack.extend(next.iter().copied());
            }
        }
        if graph
            .keys()
            .any(|id| !released.contains(id) && !descendants.contains(id.as_str()))
        {
            return Err(incomplete());
        }
    }
    Ok(())
}

fn ordered_range(mut graph: HashMap<String, Commit>) -> Vec<Commit> {
    let mut remaining = HashMap::new();
    let mut children = HashMap::<String, Vec<String>>::new();
    let mut ready = BTreeSet::new();
    for (id, commit) in &graph {
        let mut count = 0;
        for parent in commit.parents.iter().filter(|p| graph.contains_key(*p)) {
            children.entry(parent.clone()).or_default().push(id.clone());
            count += 1;
        }
        if count == 0 {
            ready.insert(id.clone());
        }
        remaining.insert(id.clone(), count);
    }
    let mut ordered = Vec::with_capacity(graph.len());
    while let Some(id) = ready.pop_first() {
        ordered.push(graph.remove(&id).unwrap());
        for child in children.remove(&id).unwrap_or_default() {
            let count = remaining.get_mut(&child).unwrap();
            *count -= 1;
            if *count == 0 {
                ready.insert(child);
            }
        }
    }
    ordered
}

fn checked_baseline(
    path: &Path,
    format: &TagFormat,
    line: Option<&VersionLine>,
    history: &History,
    tags: &[u8],
    scheme: VersionScheme,
) -> Result<(ReleaseTags, HashSet<String>), Error> {
    let tags = release_tags(path, format, line, tags, history, scheme)?;
    let graph = &history.graph;
    let released = released_history(graph, tags.last.as_ref());
    check_shallow(path, graph, &released)?;
    if let Some(line) = line
        && tags.last.is_none()
    {
        return Err(Error::new(
            "git.no_release_in_line",
            format!("No reachable stable release tag matches the tag template in {line}."),
            "Fetch the release tags and check the branch, configured range and tag template.",
        )
        .at(Location::Repository(path.display().to_string())));
    }
    Ok((tags, released))
}

/// Resolve the same baseline as a release preview without classifying pending commits.
pub fn read_release_baseline(path: &Path, format: &TagFormat) -> Result<Option<Release>, Error> {
    read_release_baseline_in_line(path, format, None)
}

/// Resolve a release baseline within the selected maintenance line.
pub fn read_release_baseline_in_line(
    path: &Path,
    format: &TagFormat,
    line: Option<&VersionLine>,
) -> Result<Option<Release>, Error> {
    read_release_baseline_for_scheme(path, format, line, VersionScheme::SemVer)
}

pub fn read_release_baseline_for_scheme(
    path: &Path,
    format: &TagFormat,
    line: Option<&VersionLine>,
    scheme: VersionScheme,
) -> Result<Option<Release>, Error> {
    let (release, _) = checked_baseline(
        path,
        format,
        line,
        &history(path)?,
        &tag_refs(path)?,
        scheme,
    )?;
    Ok(release.last)
}

/// Does the selected component have any changes outside this candidate's history?
pub fn changed_since_candidate(
    path: &Path,
    target: &str,
    previous: &str,
    changes: &std::collections::BTreeSet<&str>,
) -> Result<bool, Error> {
    if previous == target {
        return Ok(false);
    }
    let ids = output_text(git(path, &["rev-list", target, "--not", previous, "--"])?)?;
    Ok(ids.lines().any(|id| changes.contains(id)))
}

/// Read the highest stable release reachable from HEAD and its unreleased range.
pub fn read_release_state(path: &Path, format: &TagFormat) -> Result<ReleaseState, Error> {
    read_release_state_in_line(path, format, None)
}

/// Read the unreleased commits relative to the highest reachable tag in a line.
pub fn read_release_state_in_line(
    path: &Path,
    format: &TagFormat,
    line: Option<&VersionLine>,
) -> Result<ReleaseState, Error> {
    read_release_state_for_scheme(path, format, line, VersionScheme::SemVer)
}

pub fn read_release_state_for_scheme(
    path: &Path,
    format: &TagFormat,
    line: Option<&VersionLine>,
    scheme: VersionScheme,
) -> Result<ReleaseState, Error> {
    ComponentHistory::new(path, [])?.read_with_scheme(format, None, line, None, scheme)
}

fn read_range(
    path: &Path,
    format: &TagFormat,
    line: Option<&VersionLine>,
    history: &History,
    tags: &[u8],
    proposal: Option<(&str, ProposedChange<'_>)>,
    scheme: VersionScheme,
) -> Result<ReleaseState, Error> {
    let graph = &history.graph;
    let (tags, released) = checked_baseline(path, format, line, history, tags, scheme)?;
    let pending = graph
        .iter()
        .filter(|(id, _)| !released.contains(*id))
        .map(|(id, commit)| (id.clone(), commit.clone()))
        .collect();
    let mut commits = ordered_range(pending);
    revert::resolve(path, &mut commits, &released)?;
    let pull_requests = pull_requests::detect(
        &commits,
        history.target.as_ref().map(|head| head.id.as_str()),
    );
    let mut state = ReleaseState {
        corrections: Default::default(),
        component: format.component.clone(),
        zero_version: scheme.implementation().zero(),
        footer_commits: BTreeSet::new(),
        pull_requests,
        last_release: tags.last,
        target: history.target.clone(),
        version_tags: tags.reachable,
        ignored_tags: tags.ignored,
        commits,
    };
    if let Some((message, change)) = proposal {
        state.propose_change(path, message, change)?;
    }
    state.corrections = corrections::Corrections::resolve(&state, history, &released)?;
    Ok(state)
}
