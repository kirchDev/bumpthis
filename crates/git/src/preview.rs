//! Project a pull request in a private object database without checking out its files.

use crate::{
    Error, MergeStrategy, capture, file_error, git, output_text, resolve_commit, scratch::Scratch,
};
use std::{collections::BTreeSet, fs, path::Path};

pub struct PullHead<'a> {
    pub id: &'a str,
    pub url: &'a str,
    pub reference: &'a str,
    pub authorization: &'a str,
}

pub struct PreviewHistory {
    scratch: Scratch,
    pub contributions: BTreeSet<String>,
}

impl PreviewHistory {
    pub fn new(
        root: &Path,
        base: &str,
        head: PullHead<'_>,
        method: MergeStrategy,
        title: &str,
    ) -> Result<Self, Error> {
        let base = resolve_commit(root, base)?;
        let scratch = Scratch::for_repository(root)?;
        let path = scratch.path().join("objects.git");
        output_text(scratch.git(&["update-ref", "--no-deref", "HEAD", &base])?)?;
        let tags = output_text(git(
            root,
            &[
                "for-each-ref",
                &format!("--merged={base}"),
                "--format=%(objectname) %(refname)",
                "refs/tags",
            ],
        )?)?;
        for (id, name) in tags.lines().filter_map(|line| line.split_once(' ')) {
            output_text(scratch.git(&["update-ref", name, id])?)?;
        }
        if resolve_commit(&path, head.id).is_err() {
            let refspec = format!("{}:refs/bumpthis/preview-head", head.reference);
            output_text(capture(
                scratch.path(),
                scratch
                    .command()
                    .env("GIT_ALLOW_PROTOCOL", "https")
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .env("BUMPTHIS_GIT_HTTP_AUTH", head.authorization)
                    .args([
                        "--config-env=http.extraHeader=BUMPTHIS_GIT_HTTP_AUTH",
                        "-c",
                        "http.followRedirects=false",
                        "-c",
                        "http.lowSpeedLimit=1000",
                        "-c",
                        "http.lowSpeedTime=30",
                        "-c",
                        "fetch.fsckObjects=true",
                        "fetch",
                        "--no-tags",
                        "--no-recurse-submodules",
                        "--no-auto-gc",
                        "--no-write-fetch-head",
                        "--",
                        head.url,
                        &refspec,
                    ]),
            )?)?;
            if resolve_commit(&path, "refs/bumpthis/preview-head")? != head.id {
                return Err(unavailable(
                    "The pull request head changed while fetching history.",
                ));
            }
        }
        let head = resolve_commit(&path, head.id)?;
        let date = show(&scratch, &base, "%cI")?;
        let mut contributions = BTreeSet::new();
        let projected = match method {
            MergeStrategy::Squash => {
                let tree = merge_tree(&scratch, &base, &head, None)?;
                let id = create_commit(&scratch, &tree, &[&base], title, &date, None)?;
                contributions.insert(id.clone());
                id
            }
            MergeStrategy::Merge => {
                let tree = merge_tree(&scratch, &base, &head, None)?;
                let ids = output_text(scratch.git(&["rev-list", &head, "--not", &base, "--"])?)?;
                contributions.extend(ids.lines().map(str::to_owned));
                create_commit(
                    &scratch,
                    &tree,
                    &[&base, &head],
                    "Merge proposed change",
                    &date,
                    None,
                )?
            }
            MergeStrategy::Rebase => rebase(&scratch, &base, &head, &date, &mut contributions)?,
            MergeStrategy::Unknown => return Err(unavailable("The merge method is unknown.")),
        };
        output_text(scratch.git(&["update-ref", "--no-deref", "HEAD", &projected])?)?;
        // Change-file history uses root-relative paths. Expose a root without checking out files.
        output_text(scratch.git(&["config", "core.bare", "false"])?)?;
        fs::rename(&path, scratch.path().join(".git"))
            .map_err(|error| file_error(&path, error, "Check temporary directory access."))?;
        Ok(Self {
            scratch,
            contributions,
        })
    }

    pub fn path(&self) -> &Path {
        self.scratch.path()
    }
}

fn unavailable(message: &str) -> Error {
    Error::new(
        "git.preview_unavailable",
        message,
        "Check the pull request history against the current base.",
    )
}

fn show(scratch: &Scratch, id: &str, format: &str) -> Result<String, Error> {
    output_text(scratch.git(&[
        "show",
        "-s",
        "--no-show-signature",
        "--no-notes",
        &format!("--format={format}"),
        id,
        "--",
    ])?)
    .map(|text| text.trim_end_matches('\n').to_owned())
}

fn merge_tree(
    scratch: &Scratch,
    base: &str,
    head: &str,
    ancestor: Option<&str>,
) -> Result<String, Error> {
    let mut args = vec!["merge-tree", "--write-tree", "--no-messages"];
    if let Some(ancestor) = ancestor {
        args.extend(["--merge-base", ancestor]);
    }
    args.extend([base, head]);
    let result = scratch.git(&args)?;
    if !result.output.status.success() {
        return Err(unavailable(
            "Git could not establish a clean projected tree.",
        ));
    }
    Ok(output_text(result)?.trim_end().to_owned())
}

fn create_commit(
    scratch: &Scratch,
    tree: &str,
    parents: &[&str],
    message: &str,
    date: &str,
    author: Option<(&str, &str, &str)>,
) -> Result<String, Error> {
    let mut command = scratch.command();
    command
        .env("GIT_COMMITTER_DATE", date)
        .env("GIT_AUTHOR_DATE", date);
    if let Some((name, email, date)) = author {
        command
            .env("GIT_AUTHOR_NAME", name)
            .env("GIT_AUTHOR_EMAIL", email)
            .env("GIT_AUTHOR_DATE", date);
    }
    command.args(["commit-tree", tree, "-m", message]);
    for id in parents {
        command.args(["-p", id]);
    }
    Ok(output_text(capture(scratch.path(), &mut command)?)?
        .trim_end()
        .to_owned())
}

fn rebase(
    scratch: &Scratch,
    base: &str,
    head: &str,
    date: &str,
    contributions: &mut BTreeSet<String>,
) -> Result<String, Error> {
    let commits = output_text(scratch.git(&[
        "rev-list",
        "--topo-order",
        "--reverse",
        "--no-merges",
        "--parents",
        head,
        "--not",
        base,
        "--",
    ])?)?;
    let mut parent = base.to_owned();
    for line in commits.lines() {
        let (source, ancestor) = line
            .split_once(' ')
            .ok_or_else(|| unavailable("A commit has no replayable parent."))?;
        let tree = merge_tree(scratch, &parent, source, Some(ancestor))?;
        if tree == show(scratch, &parent, "%T")?
            && show(scratch, source, "%T")? != show(scratch, ancestor, "%T")?
        {
            continue;
        }
        let identity = show(scratch, source, "%an%x00%ae%x00%aI")?;
        let mut identity = identity.splitn(3, '\0');
        let (Some(name), Some(email), Some(authored)) =
            (identity.next(), identity.next(), identity.next())
        else {
            return Err(unavailable("A replayed commit's author is unreadable."));
        };
        let message = show(scratch, source, "%B")?;
        parent = create_commit(
            scratch,
            &tree,
            &[&parent],
            &message,
            date,
            Some((name, email, authored)),
        )?;
        contributions.insert(parent.clone());
    }
    Ok(parent)
}
