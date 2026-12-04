use crate::prediction::{BuildArgs, Prediction, component_predictions};
use bumpthis_config::{Config, version_files};
use bumpthis_core::{Diagnostic, UtcDate};
use bumpthis_forge::ReleaseSnapshot;
use bumpthis_git::{RootFile, manifest_sources, read_root_files};
use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

fn invalid(message: String) -> Diagnostic {
    Diagnostic::new(
        "release.changelog",
        message,
        "Choose distinct repository-relative changelog paths or set changelog-aggregation = 'by-component' for a shared file.",
    )
}

pub(crate) fn destinations(config: &Config) -> Result<BTreeMap<String, String>, Diagnostic> {
    let mut roots: BTreeMap<_, _> = config
        .components
        .iter()
        .map(|(name, c)| (name.as_str(), c.path.as_path()))
        .collect();
    if roots.is_empty() {
        roots.insert(".", Path::new("."));
    }
    if let Some(name) = config
        .changelog_files
        .keys()
        .find(|name| !roots.contains_key(name.as_str()))
    {
        return Err(invalid(format!("Unknown changelog component '{name}'.")));
    }
    let mut used = std::collections::BTreeSet::new();
    let mut files = BTreeMap::new();
    for (name, root) in roots {
        let path = config
            .changelog_files
            .get(name)
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| root.join("CHANGELOG.md"));
        let mut parts = Vec::new();
        for part in path.components() {
            match part {
                Component::CurDir => (),
                Component::Normal(value)
                    if value
                        .to_str()
                        .is_some_and(|s| !s.eq_ignore_ascii_case(".git") && !s.contains('\\')) =>
                {
                    parts.push(value.to_str().unwrap())
                }
                _ => {
                    return Err(invalid(format!(
                        "Invalid changelog path '{}'.",
                        path.display()
                    )));
                }
            }
        }
        let path = parts.join("/");
        if path.is_empty() {
            return Err(invalid("Empty changelog path.".into()));
        }
        if !used.insert(path.clone()) && config.changelog_aggregation.is_none() {
            return Err(invalid(format!(
                "Shared changelog '{path}' needs an explicit aggregation rule."
            )));
        }
        files.insert(name.into(), path);
    }
    Ok(files)
}

pub(crate) struct Plan {
    config: Config,
    pub predictions: BTreeMap<String, Prediction>,
}

impl Plan {
    pub(super) fn load(
        snapshot: &ReleaseSnapshot,
        branch: &str,
        date: &str,
    ) -> Result<Self, Diagnostic> {
        let root = snapshot.path();
        let target = snapshot.target.as_str();
        let config = bumpthis_config::load_at_revision(root, target)?;
        let line = config.branch_line(branch)?;
        let build = BuildArgs {
            date: Some(date.parse::<UtcDate>().map_err(|why| {
                Diagnostic::new("release.invalid_date", why, "Supply --date YYYY-MM-DD.")
            })?),
            prerelease: None,
        };
        let (predictions, _) = component_predictions(root, &config, line, None, &build)?;
        for prediction in predictions.values() {
            prediction.check_line(line)?;
        }
        Ok(Self {
            config,
            predictions,
        })
    }
}

pub(super) fn edits(
    snapshot: &ReleaseSnapshot,
    plan: Plan,
    date: &str,
    owners: &[String],
    summaries: &super::summaries::Summaries,
) -> Result<BTreeMap<String, String>, Diagnostic> {
    let root = snapshot.path();
    let target = snapshot.target.as_str();
    let Plan {
        config,
        predictions,
    } = plan;
    let files = destinations(&config)?;
    let accepted = summaries.for_pending(
        &predictions
            .iter()
            .filter(|(_, prediction)| prediction.version.is_some())
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
    )?;
    let mut versions = BTreeMap::new();
    let mut notes = BTreeMap::<&str, Vec<String>>::new();
    for (name, prediction) in predictions {
        let Some(ref version) = prediction.version else {
            continue;
        };
        let dir = config
            .components
            .get(&name)
            .map_or(Path::new("."), |c| c.path.as_path());
        for manifest in version_files::package_manifests(root, target, dir)? {
            versions.insert(manifest, version.clone());
        }
        let path = &files[&name];
        let heading = if config.changelog_aggregation.is_some() && name != "." {
            format!("{name} {version} ({date})")
        } else {
            format!("{version} ({date})")
        };
        let mut section = crate::changelog::notes(&prediction, Some(&heading)).markdown;
        summaries.apply(
            snapshot,
            path,
            accepted.get(&name).copied(),
            &version.to_string(),
            &mut section,
        )?;
        notes.entry(path).or_default().push(section);
    }
    if versions.is_empty() {
        return Ok(BTreeMap::new());
    }
    let formats = versions
        .keys()
        .filter_map(|path| path.rsplit('/').next())
        .collect();
    let mut sources = manifest_sources(root, target, &formats)?;
    let mut edits = version_files::plan(&sources, &versions, owners)?;
    version_files::plan_lockfiles(root, target, &versions, &mut sources, &mut edits)?;
    for (path, sections) in notes {
        if sources.contains_key(path) || edits.contains_key(path) {
            return Err(invalid(format!(
                "Changelog '{path}' conflicts with a release manifest or lockfile."
            )));
        }
        let mut text = sections.join("\n");
        match read_root_files(root, target, &[path])?.remove(path) {
            None => (),
            Some(RootFile::Regular(bytes)) => {
                let old = str::from_utf8(&bytes)
                    .map_err(|_| invalid(format!("Changelog '{path}' is not UTF-8.")))?;
                if !old.is_empty() {
                    text.push('\n');
                    text.push_str(old);
                }
            }
            Some(RootFile::NonRegular) => {
                return Err(invalid(format!(
                    "Expected a regular changelog at '{path}'."
                )));
            }
        }
        edits.insert(path.into(), text);
    }
    Ok(edits)
}
