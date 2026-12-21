use super::graph::{MANIFESTS, detected_package_manifests};
use crate::Config;
use bumpthis_core::{Diagnostic, Location};
use globset::{GlobBuilder, GlobMatcher};
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct DependencyUpdateExclusions(Vec<GlobMatcher>);

#[derive(Serialize)]
pub struct SkippedDependencyUpdate {
    pub path: String,
    pub pattern: String,
}

impl SkippedDependencyUpdate {
    pub fn summary(&self) -> String {
        format!(
            "Skip dependency rewrite in '{}' (matches dependency-updates.exclude pattern '{}')",
            self.path, self.pattern
        )
    }
}

impl DependencyUpdateExclusions {
    pub(crate) fn compile(patterns: &[String]) -> Result<Self, Diagnostic> {
        let mut globs = Vec::new();
        for pattern in patterns {
            let invalid = |why: &str| {
                Diagnostic::new(
                    "config.invalid_setting",
                    format!("Invalid dependency-updates.exclude glob {pattern:?}: {why}"),
                    "Use a repository-relative glob with / separating path components.",
                )
            };
            if pattern.chars().any(char::is_control)
                || pattern.contains(':')
                || pattern.split('/').any(|p| matches!(p, "" | "." | ".."))
            {
                return Err(invalid(
                    "expected a nonempty repository-relative path pattern",
                ));
            }
            let glob = GlobBuilder::new(pattern)
                .literal_separator(true)
                .backslash_escape(true)
                .build()
                .map_err(|why| invalid(&why.to_string()))?;
            globs.push(glob.compile_matcher());
        }
        Ok(Self(globs))
    }

    pub(crate) fn patterns(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|matcher| matcher.glob().glob())
    }

    pub fn matching(&self, path: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|glob| glob.is_match(path))
            .map(|glob| glob.glob().glob())
    }

    pub fn skipped<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a String>,
    ) -> Vec<SkippedDependencyUpdate> {
        paths
            .into_iter()
            .filter_map(|path| {
                Some(SkippedDependencyUpdate {
                    pattern: self.matching(path)?.to_owned(),
                    path: path.clone(),
                })
            })
            .collect()
    }

    pub fn check_edits<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a String>,
    ) -> Result<(), Diagnostic> {
        for path in paths {
            if path
                .rsplit('/')
                .next()
                .is_some_and(|name| MANIFESTS.contains(&name))
                && let Some(pattern) = self.matching(path)
            {
                return Err(Diagnostic::new(
                    "manifest.excluded_edit",
                    format!("Release edit to '{path}' conflicts with dependency-updates.exclude pattern '{pattern}'."),
                    "Narrow the exclusion to manifests that can stay unchanged for this release.",
                ).at(Location::File(path.clone())));
            }
        }
        Ok(())
    }

    pub fn explain(
        &self,
        path: &Path,
        revision: &str,
        config: &Config,
        component: &str,
    ) -> Result<Vec<SkippedDependencyUpdate>, Diagnostic> {
        if self.0.is_empty() {
            return Ok(Vec::new());
        }
        let root = bumpthis_git::worktree_root(path)?;
        let dir = config
            .components
            .get(component)
            .map_or(Path::new("."), |component| component.path.as_path());
        let manifests = detected_package_manifests(&root, revision, dir)?;
        let formats = manifests
            .iter()
            .filter_map(|path| path.rsplit('/').next())
            .collect();
        if manifests.is_empty() {
            return Ok(Vec::new());
        }
        let mut paths = bumpthis_git::manifest_paths(&root, revision, &formats)?;
        paths.sort();
        Ok(self.skipped(&paths))
    }
}
