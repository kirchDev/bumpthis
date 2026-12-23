//! Repository settings shared by previews and release writes.

pub mod changelog;
pub mod changesets;
mod discovery;
pub use discovery::{NpmProject, npm_project};
pub mod commit_rules;
mod foreign;
pub mod init;
pub mod plugins;
mod settings;
pub mod version_files;
pub mod version_targets;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{RootFile, head_commit, read_root_files, worktree_root};
use settings::Settings;
pub use settings::{
    Component, Config, LintTypePolicy, NotificationService, NpmPack, Registry, ReleaseCommand,
    ReleaseCommands, Updater, Verification, VersionFile,
};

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

type Files = BTreeMap<String, RootFile>;

fn working_files(root: &Path, names: &[&str]) -> Result<Files, Diagnostic> {
    let mut files = BTreeMap::new();
    for &name in names {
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

fn multiple_native_files(files: &Files) -> Diagnostic {
    let names = files
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    Diagnostic::new(
        "config.multiple_files",
        format!("multiple configuration files: {names}"),
        "Combine the settings into one configuration file and remove the other copies.",
    )
    .at(Location::File(files.first_key_value().unwrap().0.clone()))
}

fn parse(root: &Path, revision: Option<&str>, files: &Files) -> Result<Config, Diagnostic> {
    let Some((name, data)) = files.first_key_value() else {
        return Ok(Config::default());
    };
    if !NAMES.contains(&name.as_str()) {
        return foreign::parse(root, revision, files);
    }
    if files.len() > 1 {
        return Err(multiple_native_files(files));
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
    let text = file_text(name, data)?;
    let settings: Settings = match name.as_str() {
        "bumpthis.toml" => toml::from_str(text).map_err(|e| syntax(e.to_string()))?,
        "bumpthis.yaml" => yaml_serde::from_str(text).map_err(|e| syntax(e.to_string()))?,
        "bumpthis.json" => {
            let mut json = serde_json::Deserializer::from_str(text);
            let settings =
                serde_path_to_error::deserialize(&mut json).map_err(|e| syntax(e.to_string()))?;
            json.end().map_err(|e| syntax(e.to_string()))?;
            settings
        }
        _ => unreachable!("only native config names are requested"),
    };
    let mut config = settings.resolve().map_err(|e| e.at(file()))?;
    version_files::validate_schemes(root, revision, &config)?;
    version_files::validate_scheme_updaters(&config, root, revision).map_err(|e| e.at(file()))?;
    config.commit_rules = commit_rules::CommitRules::select(&config.plugins, root, revision)?;
    Ok(config)
}

fn file_text<'a>(name: &str, data: &'a RootFile) -> Result<&'a str, Diagnostic> {
    let file = || Location::File(name.into());
    let RootFile::Regular(data) = data else {
        return Err(Diagnostic::new(
            "config.non_regular_file",
            "expected a regular file",
            "Replace this entry with a regular configuration file.",
        )
        .at(file()));
    };
    str::from_utf8(data).map_err(|e| {
        Diagnostic::new(
            "config.invalid_encoding",
            e.to_string(),
            "Save the configuration file as UTF-8.",
        )
        .at(file())
    })
}

/// Load the repository-root working copy from any directory in the work tree.
pub fn load_preview(directory: &Path) -> Result<Preview, Diagnostic> {
    load_preview_from(directory, None)
}

pub fn load_preview_from(directory: &Path, source: Option<&str>) -> Result<Preview, Diagnostic> {
    preview_at_root(&worktree_root(directory)?, source)
}

/// A standalone message has no repository settings. Discovery and config errors still propagate.
pub fn discover_preview(directory: &Path) -> Result<Option<Preview>, Diagnostic> {
    discover_preview_from(directory, None)
}

pub fn discover_preview_from(
    directory: &Path,
    source: Option<&str>,
) -> Result<Option<Preview>, Diagnostic> {
    bumpthis_git::discover_worktree(directory)?
        .map(|root| preview_at_root(&root, source))
        .transpose()
}

fn working_foreign(root: &Path, names: &[&str], source: Option<&str>) -> Result<Files, Diagnostic> {
    let files = foreign::sources(working_files(root, names)?);
    if let Some(name) = source
        && !files.contains_key(name)
    {
        return Err(Diagnostic::new(
            "config.missing_source",
            "Selected release configuration is absent.",
            "Choose a recognised configuration filename present in this repository.",
        )
        .at(Location::File(name.into())));
    }
    Ok(files)
}

fn preview_at_root(root: &Path, source: Option<&str>) -> Result<Preview, Diagnostic> {
    let names = foreign::names(source)?;
    let native = working_files(root, &NAMES)?;
    let files = if native.is_empty() {
        working_foreign(root, &names, source)?
    } else {
        native
    };
    let head = head_commit(root)?;
    let committed = match &head {
        Some(id) => revision_files(root, id, &names)?,
        None => BTreeMap::new(),
    };
    if files.is_empty() {
        return discovery::preview(root, head.as_deref(), !committed.is_empty());
    }
    let mut config = parse(root, None, &files)?;
    let mut differs = files != committed;
    if config.bump_dependents {
        let (paths, working) = dependency_files(root, None, &config)?;
        let recorded = match head {
            Some(id) => manifest_files(root, Some(&id), &paths)?,
            None => Files::new(),
        };
        differs |= working != recorded;
        config.dependencies = version_files::dependency_graph(&config, &working)?;
    }
    Ok(Preview {
        config,
        differs_from_head: differs,
    })
}

/// Load only the config recorded at the release target, independent of the index and working tree.
pub fn load_at_revision(root: &Path, revision: &str) -> Result<Config, Diagnostic> {
    load_release_config(root, revision, false)
}

/// Load the release configuration with package publishing and verified artifacts disabled.
pub fn load_github_release_at_revision(root: &Path, revision: &str) -> Result<Config, Diagnostic> {
    load_release_config(root, revision, true)
}

fn load_release_config(
    root: &Path,
    revision: &str,
    github_release_only: bool,
) -> Result<Config, Diagnostic> {
    let commit = bumpthis_git::resolve_commit(root, revision)?;
    let files = revision_files(root, &commit, foreign::NAMES)?;
    if files.is_empty() {
        return discovery::at_revision(root, &commit);
    }
    let mut config = parse(root, Some(&commit), &files)?;
    if github_release_only {
        check_github_release_config(&files, &config)?;
    }
    if config.bump_dependents {
        config.dependencies = dependencies_at_revision(root, &commit, &config)?;
    }
    config.import_notice(None)?;
    Ok(config)
}

fn check_github_release_config(files: &Files, config: &Config) -> Result<(), Diagnostic> {
    use serde::de::IgnoredAny;

    #[derive(serde::Deserialize)]
    struct ReleaseSettings {
        publish: Option<IgnoredAny>,
        verification: Option<VerificationSettings>,
    }

    #[derive(serde::Deserialize)]
    struct VerificationSettings {
        artifacts: Option<IgnoredAny>,
    }

    let (name, data) = files
        .first_key_value()
        .expect("configuration source exists");
    let text = file_text(name, data)?;
    // Resolved settings lose the distinction between absent and empty tables.
    let settings: Option<ReleaseSettings> = match name.as_str() {
        "bumpthis.toml" => toml::from_str(text).map(Some).map_err(|e| e.to_string()),
        "bumpthis.yaml" => yaml_serde::from_str(text)
            .map(Some)
            .map_err(|e| e.to_string()),
        "bumpthis.json" => serde_json::from_str(text)
            .map(Some)
            .map_err(|e| e.to_string()),
        _ => Ok(None),
    }
    .map_err(|message| {
        Diagnostic::new(
            "config.invalid_document",
            message,
            "Check the release configuration.",
        )
        .at(Location::File(name.clone()))
    })?;
    let blocked =
        if !config.publish.is_empty() || settings.as_ref().is_some_and(|s| s.publish.is_some()) {
            "[publish]"
        } else if !config.verification.artifacts.is_empty()
            || settings
                .and_then(|s| s.verification)
                .is_some_and(|v| v.artifacts.is_some())
        {
            "verification.artifacts"
        } else {
            return Ok(());
        };
    Err(Diagnostic::new(
        "release.github_only_config",
        format!("GitHub-only releases cannot use {blocked}."),
        format!("Remove {blocked} from the release configuration."),
    )
    .at(Location::File(name.clone())))
}

fn revision_files(
    root: &Path,
    revision: &str,
    foreign_names: &[&str],
) -> Result<Files, Diagnostic> {
    let names = [NAMES.as_slice(), foreign_names].concat();
    let mut files = read_root_files(root, revision, &names)?;
    if files.keys().any(|name| NAMES.contains(&name.as_str())) {
        files.retain(|name, _| NAMES.contains(&name.as_str()));
        Ok(files)
    } else {
        Ok(foreign::sources(files))
    }
}

/// Resolve internal manifest dependencies from one committed revision.
pub fn dependencies_at_revision(
    root: &Path,
    revision: &str,
    config: &Config,
) -> Result<BTreeMap<String, BTreeSet<String>>, Diagnostic> {
    version_files::dependency_graph(config, &dependency_files(root, Some(revision), config)?.1)
}

fn dependency_files(
    root: &Path,
    revision: Option<&str>,
    config: &Config,
) -> Result<(BTreeSet<String>, Files), Diagnostic> {
    let mut paths = version_files::dependency_manifest_paths(config);
    let mut files = manifest_files(root, revision, &paths)?;
    let explicit = version_files::explicit_workspaces(&files)?;
    files.extend(manifest_files(root, revision, &explicit)?);
    paths.extend(explicit);
    Ok((paths, files))
}

fn manifest_files(
    root: &Path,
    commit: Option<&str>,
    paths: &BTreeSet<String>,
) -> Result<Files, Diagnostic> {
    let names: Vec<_> = paths.iter().map(String::as_str).collect();
    let mut files = Files::new();
    for chunk in names.chunks(128) {
        files.extend(match commit {
            Some(id) => bumpthis_git::read_root_files(root, id, chunk)?,
            None => {
                for &path in chunk {
                    // Index entries survive a directory being replaced by a symlink.
                    // Check each parent before opening the working manifest.
                    let mut parent = root.to_path_buf();
                    for part in Path::new(path).parent().unwrap().components() {
                        parent.push(part);
                        if parent.is_symlink() {
                            return Err(discovery::invalid(
                                path,
                                "Workspace manifest is below a symbolic link.",
                            ));
                        }
                    }
                }
                working_files(root, chunk)?
            }
        });
    }
    Ok(files)
}
