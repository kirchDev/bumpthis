//! Repository settings shared by previews and release writes.

mod settings;
pub mod version_files;

use std::{collections::BTreeMap, fs, io, path::Path};

use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{RootFile, head_commit, read_root_files, worktree_root};
use settings::Settings;
pub use settings::{Component, Config, LintTypePolicy};

const NAMES: [&str; 3] = ["bumpthis.toml", "bumpthis.yaml", "bumpthis.json"];

#[derive(Debug)]
pub struct Preview {
    pub config: Config,
    pub differs_from_head: bool,
}

impl Preview {
    /// Include this notice in CLI and MCP preview output when it is present.
    pub fn notice(&self) -> Option<&'static str> {
        self.differs_from_head
            .then_some("Using configuration from the working copy, which differs from HEAD.")
    }
}

fn working_files(root: &Path) -> Result<BTreeMap<String, RootFile>, Diagnostic> {
    let mut files = BTreeMap::new();
    for name in NAMES {
        let path = root.join(name);
        let read_error = |e: io::Error| {
            Diagnostic::new(
                "config.read_failed",
                e.to_string(),
                "Check the file permissions and make sure the configuration is readable.",
            )
            .at(Location::File(path.display().to_string()))
        };
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Ok(meta) if !meta.is_file() => {
                files.insert(name.to_owned(), RootFile::NonRegular);
                continue;
            }
            Err(e) => return Err(read_error(e)),
            Ok(_) => {}
        }
        let data = fs::read(&path).map_err(read_error)?;
        files.insert(name.to_owned(), RootFile::Regular(data));
    }
    Ok(files)
}

fn parse(files: &BTreeMap<String, RootFile>) -> Result<Config, Diagnostic> {
    let Some((name, data)) = files.first_key_value() else {
        return Ok(Config::default());
    };
    if files.len() > 1 {
        let names = files
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Diagnostic::new(
            "config.multiple_files",
            format!("multiple configuration files: {names}"),
            "Combine the settings into one configuration file and remove the other copies.",
        )
        .at(Location::File(name.clone())));
    }
    let file = || Location::File(name.clone());
    let syntax = |message| {
        Diagnostic::new(
            "config.invalid_document",
            message,
            "Correct the indicated syntax, field name or value in the configuration file.",
        )
        .at(file())
    };
    let RootFile::Regular(data) = data else {
        return Err(Diagnostic::new(
            "config.non_regular_file",
            "expected a regular file",
            "Replace this entry with a regular configuration file.",
        )
        .at(file()));
    };
    let text = str::from_utf8(data).map_err(|e| {
        Diagnostic::new(
            "config.invalid_encoding",
            e.to_string(),
            "Save the configuration file as UTF-8.",
        )
        .at(file())
    })?;
    let settings: Settings = match name.as_str() {
        "bumpthis.toml" => toml::from_str(text).map_err(|e| syntax(e.to_string()))?,
        "bumpthis.yaml" => serde_yaml_ng::from_str(text).map_err(|e| syntax(e.to_string()))?,
        "bumpthis.json" => {
            let mut json = serde_json::Deserializer::from_str(text);
            let settings =
                serde_path_to_error::deserialize(&mut json).map_err(|e| syntax(e.to_string()))?;
            json.end().map_err(|e| syntax(e.to_string()))?;
            settings
        }
        _ => unreachable!("only native config names are requested"),
    };
    settings.resolve().map_err(|e| e.at(file()))
}

/// Load the repository-root working copy from any directory in the work tree.
pub fn load_preview(directory: &Path) -> Result<Preview, Diagnostic> {
    preview_at_root(&worktree_root(directory)?)
}

/// A standalone message has no repository settings. Discovery and config errors still propagate.
pub fn discover_preview(directory: &Path) -> Result<Option<Preview>, Diagnostic> {
    bumpthis_git::discover_worktree(directory)?
        .map(|root| preview_at_root(&root))
        .transpose()
}

fn preview_at_root(root: &Path) -> Result<Preview, Diagnostic> {
    let files = working_files(root)?;
    let config = parse(&files)?;
    let committed = match head_commit(root)? {
        Some(id) => read_root_files(root, &id, &NAMES)?,
        None => BTreeMap::new(),
    };
    Ok(Preview {
        config,
        differs_from_head: files != committed,
    })
}

/// Load only the config recorded at the release target, independent of the index and working tree.
pub fn load_at_revision(root: &Path, revision: &str) -> Result<Config, Diagnostic> {
    let files = read_root_files(root, revision, &NAMES)?;
    parse(&files)
}
