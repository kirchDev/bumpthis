//! Plan against committed blobs. One indexed patch checks the preimages and
//! acquires Git's index lock for the entire release.
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    io::Write as _,
    path::Path,
    process::Stdio,
};

use crate::{Error, GitOutput, RootFile, git, git_command, output_bytes, read_root_files};

pub fn manifest_paths(
    root: &Path,
    head: &str,
    formats: &BTreeSet<&str>,
) -> Result<Vec<String>, Error> {
    let list = output_bytes(git(root, &["ls-tree", "-r", "--name-only", "-z", head])?)?;
    let mut names = Vec::new();
    for path in list.split(|b| *b == 0) {
        let name = path.rsplit(|b| *b == b'/').next().unwrap();
        if matches!(name, b"Cargo.toml" | b"pyproject.toml" | b"package.json")
            && formats.contains(str::from_utf8(name).unwrap())
        {
            names.push(
                str::from_utf8(path)
                    .map_err(|_| {
                        Error::new(
                            "manifest.invalid_path",
                            "The manifest path is not UTF-8.",
                            "Use a UTF-8 release manifest path.",
                        )
                    })?
                    .to_owned(),
            );
        }
    }
    Ok(names)
}

pub fn manifest_sources(
    root: &Path,
    head: &str,
    formats: &BTreeSet<&str>,
) -> Result<BTreeMap<String, String>, Error> {
    let names = manifest_paths(root, head, formats)?;
    let mut sources = BTreeMap::new();
    for chunk in names.chunks(128) {
        let names: Vec<_> = chunk.iter().map(String::as_str).collect();
        for (name, file) in read_root_files(root, head, &names)? {
            let text = match file {
                RootFile::Regular(bytes) => String::from_utf8(bytes).ok(),
                RootFile::NonRegular => None,
            }
            .ok_or_else(|| {
                Error::new(
                    "manifest.invalid_file",
                    format!("Expected a regular UTF-8 manifest at {name}."),
                    "Use a tracked regular file.",
                )
            })?;
            sources.insert(name, text);
        }
    }
    Ok(sources)
}

// Git's quoted path format is byte-oriented and accepts three-digit octal.
fn patch_path(prefix: &str, path: &str) -> String {
    let mut result = format!("\"{prefix}/");
    for b in path.bytes() {
        match b {
            b' '..=b'~' if b != b'"' && b != b'\\' => result.push(char::from(b)),
            _ => write!(result, "\\{b:03o}").unwrap(),
        }
    }
    result.push('"');
    result
}

fn patch_lines(patch: &mut String, prefix: char, content: &str) {
    for line in content.split_inclusive('\n') {
        patch.push(prefix);
        patch.push_str(line);
        if !line.ends_with('\n') {
            patch.push_str("\n\\ No newline at end of file\n");
        }
    }
}

pub fn stage_edits(
    root: &Path,
    head: &str,
    originals: &BTreeMap<String, String>,
    edits: &BTreeMap<String, String>,
) -> Result<(), Error> {
    apply_edits(root, head, originals, edits, false)
}

pub fn check_edits(
    root: &Path,
    head: &str,
    originals: &BTreeMap<String, String>,
    edits: &BTreeMap<String, String>,
) -> Result<(), Error> {
    apply_edits(root, head, originals, edits, true)
}

fn apply_edits(
    root: &Path,
    head: &str,
    originals: &BTreeMap<String, String>,
    edits: &BTreeMap<String, String>,
    check_only: bool,
) -> Result<(), Error> {
    let mut patch = String::new();
    for (path, new) in edits {
        let old = originals.get(path).ok_or_else(|| {
            Error::new(
                "manifest.missing",
                format!("Missing preimage for {path}."),
                "Rebuild the release plan.",
            )
        })?;
        let a = patch_path("a", path);
        let b = patch_path("b", path);
        writeln!(
            patch,
            "diff --git {a} {b}\n--- {a}\n+++ {b}\n@@ -1,{} +1,{} @@",
            old.lines().count(),
            new.lines().count()
        )
        .unwrap();
        patch_lines(&mut patch, '-', old);
        patch_lines(&mut patch, '+', new);
    }
    let conflict = has_edit_conflict(root, |path| originals.contains_key(path))?;
    if conflict || crate::head_commit(root)?.as_deref() != Some(head) {
        return Err(Error::new(
            "manifest.conflict",
            "Release manifests, the index or HEAD differ from the release snapshot.",
            "Commit or set aside tracked changes, then retry.",
        ));
    }
    if patch.is_empty() {
        return Ok(());
    }
    let io_error = |e: std::io::Error| {
        Error::new(
            "manifest.stage_failed",
            e.to_string(),
            "Check Git and retry the release edit.",
        )
    };
    let mut child = git_command()?
        .current_dir(root)
        .args([
            "-c",
            "core.fsmonitor=false",
            "apply",
            "--index",
            "--whitespace=nowarn",
        ])
        .args(check_only.then_some("--check"))
        .arg("-")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io_error)?;
    let mut stdin = child.stdin.take().unwrap();
    // Drain Git's diagnostics while feeding the patch, including on an early rejection.
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(patch.as_bytes()));
        let output = child.wait_with_output().map_err(io_error)?;
        let sent = writer.join().unwrap();
        output_bytes(GitOutput {
            output,
            repository: root,
        })?;
        sent.map_err(io_error)
    })
}

/// Whether the index has staged changes or a participating file has working edits.
pub fn has_edit_conflict(root: &Path, participates: impl Fn(&str) -> bool) -> Result<bool, Error> {
    let status = output_bytes(git(
        root,
        &[
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=no",
        ],
    )?)?;
    Ok(status
        .split(|b| *b == 0)
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            entry[0] != b' '
                || entry
                    .get(3..)
                    .and_then(|path| str::from_utf8(path).ok())
                    .is_some_and(&participates)
        }))
}
