//! Plan edits to explicitly requested marker files from the same commit as the manifests.
use super::{Editor, StableVersion, invalid, semver};
use crate::{Updater, VersionFile};
use bumpthis_core::{Diagnostic, ReleaseVersion, VersionScheme};
use bumpthis_git::{RootFile, read_root_files};
use std::{collections::BTreeMap, ops::Range, path::Path};

fn marker_version(version: &str, scheme: VersionScheme) -> bool {
    match scheme {
        VersionScheme::SemVer => semver(version),
        VersionScheme::CalVer => {
            let scheme = scheme.implementation();
            semver(version)
                || ReleaseVersion::parse_for_scheme(version, scheme).is_some()
                || ReleaseVersion::parse_preview_with(version, scheme).is_some()
        }
        _ => ReleaseVersion::parse_for_scheme(version, scheme.implementation()).is_some(),
    }
}

fn version_span(source: &str, marker: &str, scheme: VersionScheme) -> Result<Range<usize>, String> {
    if marker.trim().is_empty() || marker.contains(['\r', '\n']) {
        return Err("Expected a nonempty, single-line marker.".into());
    }
    let mut matches = source.match_indices(marker);
    let (start, _) = matches
        .next()
        .ok_or_else(|| format!("Missing marker '{marker}'."))?;
    if matches.next().is_some() {
        return Err(format!("Duplicate marker '{marker}'."));
    }

    let line_start = source[..start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &source[line_start..start];
    let delimiter = |c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'));
    let mut span = None;
    let mut token_start = 0;
    for (end, separator) in prefix
        .match_indices(delimiter)
        .chain(std::iter::once((prefix.len(), "")))
    {
        let token = &prefix[token_start..end];
        let version = token.strip_prefix('v').unwrap_or(token);
        if marker_version(version, scheme) {
            if span.is_some() {
                return Err(format!("Multiple versions before marker '{marker}'."));
            }
            span = Some(line_start + end - version.len()..line_start + end);
        }
        token_start = end + separator.len();
    }
    span.ok_or_else(|| format!("No version before marker '{marker}'."))
}

impl VersionFile {
    pub(crate) fn has_literal(&self, source: &str) -> bool {
        match self.updater {
            Updater::KrmBlueprint => super::ecosystems::blueprint_span(source).is_ok(),
            Updater::Python => super::ecosystems::literal(self, source).is_ok(),
            _ => unreachable!(),
        }
    }

    fn replacements(
        &self,
        source: &str,
        version: &str,
        date: Option<&str>,
        build: (Option<u64>, bool),
        scheme: VersionScheme,
    ) -> super::Result<Vec<(Range<usize>, String)>> {
        match self.updater {
            Updater::Sfdx | Updater::R
                if !version
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())) =>
            {
                return Err(format!(
                    "{:?} requires a numeric release version, got {version}.",
                    self.updater
                ));
            }
            Updater::GemfileLock | Updater::Ruby if version.contains('+') => {
                return Err(format!(
                    "RubyGems cannot represent build metadata in {version}."
                ));
            }
            _ => {}
        }
        let span = match self.updater {
            Updater::Plugin => return Err("Plugin requires a whole-file update.".into()),
            Updater::Json | Updater::Yaml | Updater::Toml => {
                return Ok(vec![super::structured::replace_selected_string(
                    source,
                    self.updater,
                    self.key.as_deref().ok_or("Missing selector key.")?,
                    version,
                )?]);
            }
            Updater::Xml => super::structured::span(
                source,
                self.updater,
                self.key.as_deref().ok_or("Missing selector key.")?,
            ),
            Updater::Go
            | Updater::Python
            | Updater::Ruby
            | Updater::GemfileLock
            | Updater::Elixir
            | Updater::Ocaml
            | Updater::R
            | Updater::Bazel => super::ecosystems::literal(self, source),
            Updater::TerraformModule
            | Updater::KrmBlueprint
            | Updater::Dart
            | Updater::Expo
            | Updater::Sfdx => {
                return super::ecosystems::replacements(self, source, version);
            }
            Updater::HelmAppVersion
            | Updater::Citation
            | Updater::Codemeta
            | Updater::Openapi
            | Updater::Deno
            | Updater::Jsr => return Ok(vec![super::deploy::preset(self, source, version)?]),
            Updater::DockerCompose | Updater::Kustomize => super::deploy::image_span(
                source,
                self.updater,
                self.key.as_deref().ok_or("Missing image name.")?,
                version,
            ),
            Updater::Generic | Updater::ReleasePlease => {
                return super::compat::release_please(self, source, version, date);
            }
            Updater::Marker if self.key.is_none() => {
                return super::compat::release_me(source, version);
            }
            Updater::Gradle
            | Updater::GradleProperties
            | Updater::Android
            | Updater::Xcode
            | Updater::Plist
            | Updater::Podspec => {
                return super::mobile::replacements(
                    self.updater,
                    source,
                    version,
                    self.key.as_deref(),
                    build.0,
                    build.1,
                );
            }
            Updater::Marker => {
                if !marker_version(version, scheme) {
                    return Err(format!(
                        "'{version}' does not match the marker's version scheme."
                    ));
                }
                version_span(
                    source,
                    self.key.as_deref().ok_or("Missing marker key.")?,
                    scheme,
                )
            }
            Updater::Plain => {
                if self.key.is_some() {
                    return Err("The plain updater takes no key.".into());
                }
                let value = source.trim();
                if value.is_empty() || value.contains(char::is_whitespace) {
                    return Err("Expected exactly one token in the plain version file.".into());
                }
                let start = source.len() - source.trim_start().len();
                Ok(start..start + value.len())
            }
        }?;
        let value = if self.updater == Updater::GemfileLock {
            version.replace('-', ".pre.")
        } else {
            version.to_owned()
        };
        Ok(vec![(span, value)])
    }
}

pub fn version_files_at_revision(
    root: &Path,
    head: &str,
) -> Result<BTreeMap<String, Vec<VersionFile>>, Diagnostic> {
    version_files_for_component_at_revision(root, head, None)
}

pub fn version_files_for_component_at_revision(
    root: &Path,
    head: &str,
    component: Option<&str>,
) -> Result<BTreeMap<String, Vec<VersionFile>>, Diagnostic> {
    let files = crate::revision_files(root, head, crate::foreign::NAMES)?;
    let config = if files.is_empty() {
        let names = crate::discovery::ROOT_FILES
            .iter()
            .copied()
            .filter(|name| *name == "go.mod" || super::presets::manifest(name).is_some())
            .chain(std::iter::once("manifest.json"))
            .collect::<Vec<_>>();
        if read_root_files(root, head, &names)?.is_empty() {
            return Ok(BTreeMap::new());
        }
        crate::discovery::at_revision(root, head)?
    } else {
        crate::parse(root, Some(head), &files)?
    };
    let mut files = configured_files(&config, root, head)?;
    if let Some(name) = component {
        if !config.components.contains_key(name) {
            return Err(invalid(
                "version-files",
                format!("Unknown component '{name}'."),
            ));
        }
        for selectors in files.values_mut() {
            selectors
                .retain(|file| crate::version_targets::file_owner(&config, file) == Some(name));
        }
        files.retain(|_, selectors| !selectors.is_empty());
    }
    Ok(files)
}

pub(crate) fn configured_files(
    config: &crate::Config,
    root: &Path,
    head: &str,
) -> Result<BTreeMap<String, Vec<VersionFile>>, Diagnostic> {
    let mut files = BTreeMap::<_, Vec<_>>::new();
    for (path, markers) in &config.version_markers {
        files
            .entry(path.clone())
            .or_default()
            .extend(markers.iter().cloned().map(|key| VersionFile {
                path: path.clone(),
                updater: Updater::Marker,
                component: None,
                key: Some(key),
            }));
    }
    for file in &config.version_files {
        if file.path.starts_with(":(glob)") {
            let paths =
                bumpthis_git::workspace_paths(root, Some(head), std::slice::from_ref(&file.path))?;
            if paths.is_empty() {
                return Err(invalid(
                    &file.path,
                    "Version-file glob matched no tracked files.",
                ));
            }
            for path in paths {
                files.entry(path.clone()).or_default().push(VersionFile {
                    path,
                    ..file.clone()
                });
            }
        } else {
            files
                .entry(file.path.clone())
                .or_default()
                .push(file.clone());
        }
    }
    crate::version_targets::add_manifest_fields(config, root, head, &mut files)?;
    for (path, selectors) in &mut files {
        for file in selectors.iter() {
            super::scheme::validate_file(config, file)?;
        }
        if selectors.iter().any(|f| f.updater == Updater::Plugin) {
            super::plugin::validate_assignment(config, path, selectors)?;
        }
    }
    Ok(files)
}

pub fn plan_version_files(
    root: &Path,
    head: &str,
    targets: &BTreeMap<String, StableVersion>,
    settings: &BTreeMap<String, Vec<VersionFile>>,
    sources: &mut BTreeMap<String, String>,
    edits: &mut BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    let config = if targets.keys().any(|p| {
        settings.get(p).is_some_and(|fs| {
            fs.iter().any(|f| {
                matches!(f.updater, Updater::Marker | Updater::Plugin)
                    || crate::version_targets::file_target(f).is_some()
            })
        })
    }) {
        Some(crate::load_at_revision(root, head)?)
    } else {
        None
    };
    for (path, version) in targets {
        let markers = settings
            .get(path)
            .ok_or_else(|| invalid(path, "Missing marker configuration."))?;
        if markers.is_empty() {
            return Err(invalid(
                path,
                "Configure at least one marker for this file.",
            ));
        }
        plan_file(
            root,
            (head, head),
            config.as_ref(),
            path,
            markers.iter().map(|file| (file, version.as_str())),
            sources,
            edits,
        )?;
    }
    Ok(())
}

/// Apply every selector owned by a releasing component, grouping edits to the same file.
pub fn plan_component_version_files<V: AsRef<str>>(
    root: &Path,
    head: &str,
    config: &crate::Config,
    versions: &BTreeMap<String, V>,
    sources: &mut BTreeMap<String, String>,
    edits: &mut BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    for (path, files) in configured_files(config, root, head)? {
        let selectors: Vec<_> = files
            .iter()
            .filter_map(|file| {
                let owner = file.component.as_ref()?;
                Some((file, versions.get(owner)?.as_ref()))
            })
            .collect();
        if !selectors.is_empty() {
            plan_file(
                root,
                (head, head),
                Some(config),
                &path,
                selectors.into_iter(),
                sources,
                edits,
            )?;
        }
    }
    Ok(())
}

/// Managed releases include explicitly assigned fields and those owned by their directory.
pub fn plan_release_version_files<V: AsRef<str>>(
    root: &Path,
    head: &str,
    date_revision: &str,
    config: &crate::Config,
    versions: &BTreeMap<String, V>,
    sources: &mut BTreeMap<String, String>,
    edits: &mut BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    for (path, files) in configured_files(config, root, head)? {
        let mut selectors = Vec::new();
        for file in &files {
            let owner = crate::version_targets::file_owner(config, file)
                .ok_or_else(|| invalid(&path, "Specify a component for this version file."))?;
            if let Some(version) = versions.get(owner) {
                selectors.push((file, version.as_ref()));
            }
        }
        if !selectors.is_empty() {
            plan_file(
                root,
                (head, date_revision),
                Some(config),
                &path,
                selectors.into_iter(),
                sources,
                edits,
            )?;
        }
    }
    Ok(())
}

fn plan_file<'a>(
    root: &Path,
    (head, date_revision): (&str, &str),
    config: Option<&crate::Config>,
    path: &str,
    selectors: impl Iterator<Item = (&'a VersionFile, &'a str)>,
    sources: &mut BTreeMap<String, String>,
    edits: &mut BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    let file = read_root_files(root, head, &[path])?.remove(path);
    let source = match file {
        Some(RootFile::Regular(bytes)) => String::from_utf8(bytes).ok(),
        _ => None,
    }
    .ok_or_else(|| invalid(path, "Expected a tracked regular UTF-8 version file."))?;
    let input = edits.get(path).unwrap_or(&source);
    let selectors: Vec<_> = selectors.collect();
    if let [(file, version)] = selectors.as_slice()
        && file.updater == Updater::Plugin
    {
        let config = config.ok_or_else(|| invalid(path, "Missing plugin configuration."))?;
        let plugin = super::plugin::Assigned::new(root, Some(date_revision), config, file)?;
        if let Some(new) = plugin.update(input, version)? {
            edits.insert(path.to_owned(), new);
        }
        sources.insert(path.to_owned(), source);
        return Ok(());
    }
    let tagged_builds =
        super::mobile::tagged_builds(root, head, selectors.iter().map(|(file, _)| *file))?;
    let tagged_build = tagged_builds.get(path).copied().unwrap_or(0);
    let values = selectors
        .iter()
        .map(|(file, main)| {
            let target = config.and_then(|config| {
                let name = crate::version_targets::file_owner(config, file)?;
                let target = crate::version_targets::file_target(file)?;
                let version = bumpthis_core::ReleaseVersion::parse(main).or_else(|| {
                    let scheme = config.release_scheme(config.components.get(name));
                    bumpthis_core::ReleaseVersion::parse_preview_with(main, scheme)
                })?;
                crate::version_targets::render_one(config, name, target, &version)
            });
            if let Some(result) = target {
                if let Some(blocker) = result.blocker {
                    return Err(blocker);
                }
                let value = result.version.unwrap();
                let force = head == date_revision
                    && matches!(
                        result.target,
                        bumpthis_core::VersionTarget::Apple | bumpthis_core::VersionTarget::Android
                    )
                    && value != *main;
                Ok((value, force))
            } else {
                Ok(((*main).to_owned(), false))
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let fields = configured_replacements(
        root,
        date_revision,
        path,
        input,
        selectors
            .into_iter()
            .zip(&values)
            .map(|((f, _), (value, force))| (f, value.as_str(), *force)),
        Some(tagged_build),
        config,
    )?;
    let editor = Editor {
        source: input,
        replacements: fields
            .into_iter()
            .map(|(_, span, value)| (span, value))
            .collect(),
    };
    if let Some(new) = editor.finish() {
        edits.insert(path.to_owned(), new);
    }
    sources.insert(path.to_owned(), source);
    Ok(())
}

pub(super) type FieldReplacement<'a> = (&'a VersionFile, Range<usize>, String);

pub(super) fn configured_replacements<'b>(
    root: &Path,
    head: &str,
    path: &str,
    source: &str,
    selectors: impl Iterator<Item = (&'b VersionFile, &'b str, bool)>,
    tagged_build: Option<u64>,
    config: Option<&crate::Config>,
) -> Result<Vec<FieldReplacement<'b>>, Diagnostic> {
    let mut changes = Vec::new();
    let mut spans = Vec::new();
    let mut date = None;
    for (file, version, force_build) in selectors {
        if date.is_none()
            && source.contains("-date")
            && matches!(file.updater, Updater::Generic | Updater::ReleasePlease)
        {
            date = Some(bumpthis_git::commit_date(root, head)?);
        }
        let scheme = config.map_or(VersionScheme::default(), |config| {
            super::scheme::file_scheme(config, file)
        });
        let edits = file
            .replacements(
                source,
                version,
                date.as_deref(),
                (tagged_build, force_build),
                scheme,
            )
            .map_err(|why| invalid(path, why))?;
        let yaml = match file.updater {
            Updater::Yaml
            | Updater::Kustomize
            | Updater::DockerCompose
            | Updater::HelmAppVersion
            | Updater::Citation
            | Updater::KrmBlueprint
            | Updater::Dart => true,
            Updater::Openapi => !path.ends_with(".json"),
            Updater::Marker | Updater::Generic | Updater::ReleasePlease | Updater::Plain => {
                path.ends_with(".yaml") || path.ends_with(".yml") || path.ends_with(".cff")
            }
            _ => false,
        };
        if yaml {
            super::structured::validate_yaml_edits(source, &edits)
                .map_err(|why| invalid(path, why))?;
        }
        for (span, value) in edits {
            if spans
                .iter()
                .any(|r: &Range<usize>| r.start < span.end && span.start < r.end)
            {
                return Err(invalid(path, "Multiple selectors select the same version."));
            }
            spans.push(span.clone());
            if source[span.clone()] != value {
                changes.push((file, span, value));
            }
        }
    }
    Ok(changes)
}
