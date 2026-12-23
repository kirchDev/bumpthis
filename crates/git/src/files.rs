//! Read a small selection of repository-root files from a single Git tree.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use bumpthis_core::Location;

use crate::{Error, git, invalid_object, output_bytes, output_text};

#[derive(Debug, PartialEq, Eq)]
pub enum RootFile {
    Regular(Vec<u8>),
    /// A directory, symlink or submodule occupies this name.
    NonRegular,
}

fn probe_root(directory: &Path) -> Result<crate::GitOutput<'_>, Error> {
    // Relative output contains only '.' and '..', even for a non-UTF-8 path.
    git(
        directory,
        &["rev-parse", "--path-format=relative", "--show-toplevel"],
    )
}

/// Discover a work tree. Only Git's ordinary outside-repository result is optional.
pub fn discover_worktree(directory: &Path) -> Result<Option<PathBuf>, Error> {
    let result = probe_root(directory)?;
    if result.output.status.code() == Some(128)
        && result
            .output
            .stderr
            .starts_with(b"fatal: not a git repository (or any ")
    {
        return Ok(None);
    }
    Ok(Some(directory.join(output_text(result)?.trim_end())))
}

/// Locate the work-tree root from a directory inside it.
pub fn worktree_root(directory: &Path) -> Result<PathBuf, Error> {
    let relative = output_text(probe_root(directory)?)?;
    Ok(directory.join(relative.trim_end()))
}

/// Resolve the target commit once, then read the named entries by object ID.
/// Absent entries are omitted. An invalid revision or missing object is an error.
pub fn read_root_files(
    root: &Path,
    revision: &str,
    names: &[&str],
) -> Result<BTreeMap<String, RootFile>, Error> {
    read_root_files_bounded(root, revision, names, u64::MAX)
}

/// Check immutable blob sizes before asking Git for their contents.
pub fn read_root_files_bounded(
    root: &Path,
    revision: &str,
    names: &[&str],
    limit: u64,
) -> Result<BTreeMap<String, RootFile>, Error> {
    let commit = resolve_commit(root, revision)?;
    let mut files = BTreeMap::new();
    if names.is_empty() {
        return Ok(files);
    }
    let mut args = vec![
        "--literal-pathspecs",
        "ls-tree",
        "--full-tree",
        "-z",
        commit.trim_end(),
        "--",
    ];
    args.extend_from_slice(names);
    let list =
        output_bytes(git(root, &args)?).map_err(|e| e.at(Location::Commit(revision.into())))?;
    for entry in list.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let entry = str::from_utf8(entry).map_err(|e| invalid_object(e.to_string(), revision))?;
        let (header, name) = entry
            .split_once('\t')
            .ok_or_else(|| invalid_object("missing Git tree entry name", revision))?;
        let fields: Vec<_> = header.split_whitespace().collect();
        let file = match fields.as_slice() {
            ["100644" | "100755", "blob", id] => {
                if limit != u64::MAX {
                    let size = output_text(git(root, &["cat-file", "-s", id])?)?;
                    let size: u64 = size
                        .trim_end()
                        .parse()
                        .map_err(|_| invalid_object("invalid blob size", revision))?;
                    if size > limit {
                        return Err(Error::new(
                            "git.file_too_large",
                            format!("{name} exceeds the {limit}-byte size limit."),
                            "Use a smaller file.",
                        ));
                    }
                }
                RootFile::Regular(
                    output_bytes(git(root, &["cat-file", "blob", id])?)
                        .map_err(|e| e.at(Location::File(name.into())))?,
                )
            }
            [_, _, _] => RootFile::NonRegular,
            _ => return Err(invalid_object("invalid Git tree entry", revision)),
        };
        files.insert(name.to_owned(), file);
    }
    Ok(files)
}

/// Find the commit that introduced a numbered line in a committed file.
pub fn line_origin(root: &Path, revision: &str, path: &str, line: usize) -> Result<String, Error> {
    line_source(root, revision, path, line).map(|(commit, _)| commit)
}

/// Find the commit that introduced a line and the path the file had there.
/// It differs from the requested path after a detected rename.
pub fn line_source(
    root: &Path,
    revision: &str,
    path: &str,
    line: usize,
) -> Result<(String, String), Error> {
    let commit = resolve_commit(root, revision)?;
    let range = format!("{line},{line}");
    let out = output_bytes(git(
        root,
        &[
            "--literal-pathspecs",
            "-c",
            "core.quotePath=false",
            "blame",
            "--no-textconv",
            "--porcelain",
            "-L",
            &range,
            &commit,
            "--",
            path,
        ],
    )?)?;
    let id = out.split(|b| *b == b' ').next().unwrap_or_default();
    if id.len() != commit.len() || !id.iter().all(u8::is_ascii_hexdigit) {
        return Err(invalid_object("invalid Git blame commit", revision));
    }
    let source = out
        .split(|b| *b == b'\n')
        .find_map(|line| line.strip_prefix(b"filename "))
        .ok_or_else(|| invalid_object("missing Git blame path", revision))?;
    Ok((
        String::from_utf8(id.to_vec()).expect("validated hexadecimal object id"),
        String::from_utf8_lossy(source).into_owned(),
    ))
}

/// Pin a revision for a sequence of reads.
pub fn resolve_commit(root: &Path, revision: &str) -> Result<String, Error> {
    let target = git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ],
    )?;
    if target.output.status.code() == Some(1) {
        return Err(Error::new(
            "git.unknown_revision",
            format!("Cannot resolve revision {revision} to a commit."),
            "Check the revision with `git rev-parse --verify` and fetch any missing history or tags.",
        )
        .at(Location::Commit(revision.into())));
    }
    Ok(output_text(target)?.trim_end().to_owned())
}

/// Match repository-relative workspace globs using the same Git pathspec semantics
/// in a working copy and in a committed tree. Only return names, never file contents.
pub fn workspace_paths(
    root: &Path,
    commit: Option<&str>,
    patterns: &[String],
) -> Result<Vec<String>, Error> {
    let empty_tree;
    let mut args = if let Some(id) = commit {
        // Git knows the empty tree in both SHA-1 and SHA-256 repositories.
        empty_tree = output_text(git(root, &["hash-object", "-t", "tree", "--stdin"])?)?;
        vec![
            "diff-tree",
            "-r",
            "--no-renames",
            "--no-relative",
            "--no-commit-id",
            "--name-only",
            "-z",
            empty_tree.trim_end(),
            id,
            "--",
        ]
    } else {
        vec![
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
        ]
    };
    args.extend(patterns.iter().map(String::as_str));
    let bytes = output_bytes(git(root, &args)?)?;
    bytes
        .split(|&b| b == 0)
        .filter(|p| !p.is_empty())
        .map(|path| {
            String::from_utf8(path.to_vec()).map_err(|_| {
                Error::new(
                    "manifest.invalid_path",
                    "A declared workspace manifest path is not UTF-8.",
                    "Use a UTF-8 release manifest path.",
                )
            })
        })
        .collect()
}

/// List direct children of the changeset directory in a pinned tree.
pub fn changeset_paths(root: &Path, revision: &str, dir: &str) -> Result<Vec<String>, Error> {
    let list = output_bytes(git(
        root,
        &[
            "--literal-pathspecs",
            "ls-tree",
            "--full-tree",
            "--name-only",
            "-z",
            revision,
            "--",
            &format!("{dir}/"),
        ],
    )?)?;
    list.split(|b| *b == 0)
        .filter(|p| p.ends_with(b".md"))
        .map(|bytes| {
            str::from_utf8(bytes)
                .map(String::from)
                .map_err(|e| invalid_object(e.to_string(), revision))
        })
        .filter(|p| !matches!(p, Ok(path) if path.ends_with("/README.md")))
        .collect()
}

/// Walk only changes to this directory. Rewritten parents point at the previous
/// relevant trees, including both sides when a merge combines different edits.
pub fn directory_history(
    root: &Path,
    revision: &str,
    dir: &str,
) -> Result<Vec<(String, Vec<String>)>, Error> {
    let root = worktree_root(root)?;
    let rows = output_text(git(
        &root,
        &[
            "--literal-pathspecs",
            "rev-list",
            "--parents",
            "--reverse",
            "--topo-order",
            "--simplify-merges",
            revision,
            "--",
            dir,
        ],
    )?)?;
    Ok(rows
        .lines()
        .map(|line| {
            let mut ids = line.split_whitespace();
            (
                ids.next().expect("rev-list commit").to_owned(),
                ids.map(str::to_owned).collect(),
            )
        })
        .collect())
}

/// Map renamed destinations to their old paths between two directory snapshots.
pub fn directory_renames(
    root: &Path,
    parent: &str,
    commit: &str,
    dir: &str,
) -> Result<BTreeMap<String, String>, Error> {
    let root = worktree_root(root)?;
    let bytes = output_bytes(git(
        &root,
        &[
            "--literal-pathspecs",
            "diff",
            "--name-status",
            "--no-relative",
            "--find-renames",
            "--diff-filter=R",
            "-z",
            parent,
            commit,
            "--",
            dir,
        ],
    )?)?;
    let paths = str::from_utf8(&bytes).map_err(|e| invalid_object(e.to_string(), commit))?;
    let mut fields = paths.split_terminator('\0');
    let mut renames = BTreeMap::new();
    while fields.next().is_some() {
        let old = fields
            .next()
            .ok_or_else(|| invalid_object("missing rename source", commit))?;
        let new = fields
            .next()
            .ok_or_else(|| invalid_object("missing rename destination", commit))?;
        renames.insert(new.to_owned(), old.to_owned());
    }
    Ok(renames)
}
