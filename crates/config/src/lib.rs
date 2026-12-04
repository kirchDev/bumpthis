//! Repository settings shared by previews and release writes.

mod settings;

use std::{collections::BTreeMap, fs, io, path::Path};

use bumpthis_git::{RootFile, head_commit, read_root_files};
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

fn working_files(root: &Path) -> io::Result<BTreeMap<String, RootFile>> {
    let mut files = BTreeMap::new();
    for name in NAMES {
        let path = root.join(name);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Ok(meta) if !meta.is_file() => {
                files.insert(name.to_owned(), RootFile::NonRegular);
                continue;
            }
            Err(e) => return Err(io::Error::new(e.kind(), format!("{name}: {e}"))),
            Ok(_) => {}
        }
        let data = fs::read(&path).map_err(|e| io::Error::new(e.kind(), format!("{name}: {e}")))?;
        files.insert(name.to_owned(), RootFile::Regular(data));
    }
    Ok(files)
}

fn parse(files: &BTreeMap<String, RootFile>) -> io::Result<Config> {
    let Some((name, data)) = files.first_key_value() else {
        return Ok(Config::default());
    };
    if files.len() > 1 {
        let names = files
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(io::Error::other(format!(
            "multiple configuration files: {names}"
        )));
    }
    let invalid =
        |error: String| io::Error::new(io::ErrorKind::InvalidData, format!("{name}: {error}"));
    let RootFile::Regular(data) = data else {
        return Err(invalid("expected a regular file".into()));
    };
    let text = str::from_utf8(data).map_err(|e| invalid(e.to_string()))?;
    let settings: Settings = match name.as_str() {
        "bumpthis.toml" => toml::from_str(text).map_err(|e| invalid(e.to_string()))?,
        "bumpthis.yaml" => serde_yaml_ng::from_str(text).map_err(|e| invalid(e.to_string()))?,
        "bumpthis.json" => serde_json::from_str(text).map_err(|e| invalid(e.to_string()))?,
        _ => unreachable!("only native config names are requested"),
    };
    settings.resolve().map_err(invalid)
}

/// Load the working copy, comparing its native file names and bytes with HEAD.
pub fn load_preview(root: &Path) -> io::Result<Preview> {
    let files = working_files(root)?;
    let config = parse(&files)?;
    let committed = match head_commit(root).map_err(io::Error::other)? {
        Some(id) => read_root_files(root, &id, &NAMES).map_err(io::Error::other)?,
        None => BTreeMap::new(),
    };
    Ok(Preview {
        config,
        differs_from_head: files != committed,
    })
}

/// Load only the config recorded at the release target, independent of the index and working tree.
pub fn load_at_revision(root: &Path, revision: &str) -> io::Result<Config> {
    let files = read_root_files(root, revision, &NAMES).map_err(io::Error::other)?;
    parse(&files)
}
