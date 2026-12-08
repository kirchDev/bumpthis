//! Changesets use YAML front matter followed by a Markdown release note.
use crate::Config;
use bumpthis_core::{Bump, Diagnostic, Location};
use bumpthis_git::{RootFile, changeset_paths, file_history, read_root_files};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone)]
pub struct ChangeFile {
    pub path: String,
    pub components: BTreeMap<String, Bump>,
    pub text: String,
    pub origin: String,
    pub latest: String,
}

pub fn invalid(path: &str, why: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::new(
        "changeset.invalid",
        format!("{path}: {why}"),
        "Use YAML front matter mapping component names to patch, minor or major, followed by release notes.",
    )
    .at(Location::File(path.into()))
}

impl ChangeFile {
    pub fn parse(path: &str, bytes: &[u8], config: &Config) -> Result<Self, Diagnostic> {
        let source = str::from_utf8(bytes)
            .map_err(|e| invalid(path, e))?
            .replace("\r\n", "\n");
        let (header, text) = source
            .strip_prefix("---\n")
            .and_then(|s| s.split_once("\n---\n"))
            .ok_or_else(|| invalid(path, "missing front matter"))?;
        let components: BTreeMap<String, Bump> = yaml_serde::from_str::<yaml_serde::Value>(header)
            .and_then(yaml_serde::from_value)
            .map_err(|e| invalid(path, e))?;
        if components.is_empty() || text.trim().is_empty() {
            return Err(invalid(path, "missing component or release note"));
        }
        for (name, bump) in &components {
            if !config.components.contains_key(name)
                && !(name == "." && config.components.is_empty())
            {
                return Err(invalid(path, format!("unknown component '{name}'")));
            }
            if *bump == Bump::None {
                return Err(invalid(path, "expected patch, minor or major"));
            }
        }
        Ok(Self {
            path: path.into(),
            components,
            text: text.trim().into(),
            origin: String::new(),
            latest: String::new(),
        })
    }
}

pub fn read(root: &Path, revision: &str, config: &Config) -> Result<Vec<ChangeFile>, Diagnostic> {
    let names = changeset_paths(root, revision, &config.changeset_dir)?;
    let mut files = Vec::new();
    for path in names {
        let Some(RootFile::Regular(bytes)) =
            read_root_files(root, revision, &[&path])?.remove(&path)
        else {
            return Err(invalid(&path, "expected a regular file"));
        };
        let mut file = ChangeFile::parse(&path, &bytes, config)?;
        (file.origin, file.latest) = file_history(root, revision, &path)?;
        files.push(file);
    }
    Ok(files)
}
