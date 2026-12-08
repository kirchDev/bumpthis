//! Run a version-file plugin against one UTF-8 blob.
use crate::{
    Config, VersionFile,
    plugins::{PluginKind, WasmPlugin},
};
use bumpthis_core::Diagnostic;
use serde::Deserialize;
use serde_json::json;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Updated {
    content: String,
}

pub(super) fn validate_assignment(
    config: &Config,
    path: &str,
    selectors: &mut [VersionFile],
) -> Result<(), Diagnostic> {
    let name = path.rsplit('/').next().unwrap();
    if selectors.len() != 1
        || super::graph::MANIFESTS.contains(&name)
        || super::presets::manifest(path).is_some()
        || name == "Gemfile.lock"
        || super::lockfiles::is_lockfile(name)
    {
        return Err(super::invalid(
            path,
            "A plugin must be the only updater for its file.",
        ));
    }
    if path.contains(['\\', ':', '\0'])
        || path
            .split('/')
            .any(|p| matches!(p, "" | "." | "..") || p.eq_ignore_ascii_case(".git"))
    {
        return Err(super::invalid(
            path,
            "Expected a repository-relative plugin version file.",
        ));
    }

    let file = &mut selectors[0];
    if file.component.is_none() {
        file.component = super::drift::inferred_owner(config, Path::new(path)).map(str::to_owned);
    }
    Ok(())
}

pub(super) struct Assigned<'a> {
    name: &'a str,
    plugin: WasmPlugin,
    file: &'a VersionFile,
}

impl<'a> Assigned<'a> {
    pub(super) fn new(
        root: &Path,
        revision: Option<&str>,
        config: &'a Config,
        file: &'a VersionFile,
    ) -> Result<Self, Diagnostic> {
        let name = file.key.as_deref().ok_or_else(|| {
            super::invalid(&file.path, "Specify the version-file plugin name in key.")
        })?;
        let plugin = config
            .plugins
            .get(name)
            .filter(|p| p.kind == PluginKind::VersionFile)
            .ok_or_else(|| {
                super::invalid(
                    &file.path,
                    format!("Expected a version-file plugin named '{name}'."),
                )
            })?;
        Ok(Self {
            name,
            plugin: plugin.load_wasm(name, root, revision)?,
            file,
        })
    }

    pub(super) fn read(&self, content: &str) -> Result<String, Diagnostic> {
        let input = json!({
            "operation": "read",
            "path": self.file.path,
            "component": self.file.component,
            "content": content,
        });
        let answer: Read = self.plugin.call(&input)?;
        if bumpthis_core::ReleaseVersion::parse(&answer.version).is_none()
            && bumpthis_core::ReleaseVersion::parse_preview(&answer.version).is_none()
        {
            return Err(super::invalid(
                &self.file.path,
                format!(
                    "Plugin {} returned an invalid version: {:?}",
                    self.name, answer.version
                ),
            ));
        }
        Ok(answer.version)
    }

    pub(super) fn update(&self, content: &str, next: &str) -> Result<Option<String>, Diagnostic> {
        let current = self.read(content)?;
        if current == next {
            return Ok(None);
        }
        let input = json!({
            "operation": "update",
            "path": self.file.path,
            "component": self.file.component,
            "content": content,
            "current_version": current,
            "new_version": next,
        });
        let answer: Updated = self.plugin.call(&input)?;
        let found = self.read(&answer.content)?;
        if found != next {
            return Err(super::invalid(
                &self.file.path,
                format!(
                    "Plugin {} returned content with version {found}, expected {next}.",
                    self.name
                ),
            ));
        }
        Ok(Some(answer.content))
    }
}
