use crate::prediction::Prediction;
use bumpthis_config::{Config, version_targets};
use bumpthis_core::{Diagnostic, ReleaseVersion, TargetVersion, VersionTarget};
use std::path::Path;

pub(crate) fn assess_prediction(
    path: &Path,
    config: &Config,
    name: &str,
    prediction: &Prediction,
) -> Result<Vec<TargetVersion>, Diagnostic> {
    let Some(head) = &prediction.state.target else {
        return Ok(Vec::new());
    };
    let root = bumpthis_git::worktree_root(path)?;
    assess_prediction_at(&root, &head.id, config, name, prediction)
}

pub(crate) fn assess_prediction_at(
    root: &Path,
    revision: &str,
    config: &Config,
    name: &str,
    prediction: &Prediction,
) -> Result<Vec<TargetVersion>, Diagnostic> {
    let Some(version) = prediction.version_text() else {
        return Ok(Vec::new());
    };
    let version = ReleaseVersion::parse(version)
        .or_else(|| ReleaseVersion::parse_preview_with(version, prediction.release_scheme()))
        .expect("scheme produced a release version");
    version_targets::assess(root, revision, config, name, &version, true)
}

pub(crate) fn assess_all(
    root: &Path,
    head: &str,
    config: &Config,
    versions: &std::collections::BTreeMap<String, ReleaseVersion>,
    check_builds: bool,
) -> Result<Vec<TargetVersion>, Diagnostic> {
    let mut results = Vec::new();
    for (name, version) in versions {
        results.extend(version_targets::assess(
            root,
            head,
            config,
            name,
            version,
            check_builds,
        )?);
    }
    Ok(results)
}

#[derive(Default)]
pub(crate) struct ManifestVersions {
    pub versions: std::collections::BTreeMap<String, ReleaseVersion>,
    pub python: std::collections::BTreeMap<String, String>,
}

impl ManifestVersions {
    pub fn insert(
        &mut self,
        manifest: String,
        target: Option<VersionTarget>,
        main: &ReleaseVersion,
        targets: &[TargetVersion],
    ) -> Result<(), Diagnostic> {
        let target = if target == Some(VersionTarget::Vscode)
            && version_targets::rendered(targets, VersionTarget::Vscode).is_none()
        {
            Some(VersionTarget::Npm)
        } else {
            target
        };
        let rendered = target.and_then(|t| version_targets::rendered(targets, t));
        let version = match (target, rendered) {
            (Some(VersionTarget::Pypi), Some(rendered)) => {
                self.python.insert(manifest.clone(), rendered.to_owned());
                main.clone()
            }
            (_, Some(version)) => ReleaseVersion::parse(version)
                .or_else(|| ReleaseVersion::parse_preview(version))
                .expect("target rendered a release version"),
            (_, None) => main.clone(),
        };
        if let Some(other) = self.versions.insert(manifest.clone(), version.clone())
            && other != version
        {
            return Err(Diagnostic::new(
                "release.version_target",
                format!("More than one release version was selected for '{manifest}'."),
                "Give each component its own manifest.",
            ));
        }
        Ok(())
    }
}
