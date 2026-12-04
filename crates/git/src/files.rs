//! Read a small selection of repository-root files from a single Git tree.
use std::{collections::BTreeMap, path::Path};

use crate::{Error, git, output_bytes, output_text};

#[derive(Debug, PartialEq, Eq)]
pub enum RootFile {
    Regular(Vec<u8>),
    /// A directory, symlink or submodule occupies this name.
    NonRegular,
}

/// Resolve the target commit once, then read the named entries by object ID.
/// Absent entries are omitted. An invalid revision or missing object is an error.
pub fn read_root_files(
    root: &Path,
    revision: &str,
    names: &[&str],
) -> Result<BTreeMap<String, RootFile>, Error> {
    let commit = output_text(git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ],
    )?)?;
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
    let list = output_bytes(git(root, &args)?)?;
    for entry in list.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let entry = str::from_utf8(entry).map_err(|e| Error(e.to_string()))?;
        let (header, name) = entry
            .split_once('\t')
            .ok_or_else(|| Error("missing Git tree entry name".into()))?;
        let fields: Vec<_> = header.split_whitespace().collect();
        let file = match fields.as_slice() {
            ["100644" | "100755", "blob", id] => {
                RootFile::Regular(output_bytes(git(root, &["cat-file", "blob", id])?)?)
            }
            [_, _, _] => RootFile::NonRegular,
            _ => return Err(Error("invalid Git tree entry".into())),
        };
        files.insert(name.to_owned(), file);
    }
    Ok(files)
}
