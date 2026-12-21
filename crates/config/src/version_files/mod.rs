//! Compute a complete release edit from the committed manifest contents.
mod cargo;
mod deploy;
pub(crate) mod drift;
pub use drift::version_drift;
pub(crate) mod graph;
mod lockfiles;
pub use graph::{component_manifests, package_manifests, release_manifests};
pub(crate) use graph::{dependency_graph, dependency_manifest_paths, explicit_workspaces};
pub use lockfiles::plan_lockfiles;
mod compat;
mod ecosystems;
mod exclusions;
pub use exclusions::{DependencyUpdateExclusions, SkippedDependencyUpdate};
pub(crate) mod markers;
mod plugin;
pub(crate) mod presets;
mod scheme;
mod schemes;
pub(crate) use schemes::validate_schemes;
mod structured;
pub use markers::{
    plan_component_version_files, plan_release_version_files, plan_version_files,
    version_files_at_revision, version_files_for_component_at_revision,
};
pub(crate) use scheme::validate_scheme_updaters;
mod npm;
mod python;

use bumpthis_core::{Diagnostic, Location};
use bumpthis_core::{ReleaseVersion, StableVersion};
use std::{collections::BTreeMap, ops::Range};
use toml::{
    Spanned,
    de::{DeTable, DeValue},
};

type Result<T> = std::result::Result<T, String>;
struct ReleaseTarget<'a> {
    path: &'a str,
    version: &'a ReleaseVersion,
    rendered: Option<&'a str>,
}
type Versions<'a> = BTreeMap<String, ReleaseTarget<'a>>;

pub(crate) fn invalid(path: &str, message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        "manifest.invalid",
        message,
        "Check the manifest layout and the requested release versions.",
    )
    .at(Location::File(path.into()))
}

struct Editor<'a> {
    source: &'a str,
    replacements: Vec<(Range<usize>, String)>,
}

impl Editor<'_> {
    /// Replace a slice of a parsed string without changing the enclosing quotes,
    /// comments, or (for a requirement) its extras and environment marker.
    fn replace(
        &mut self,
        token: Range<usize>,
        value: &str,
        part: Range<usize>,
        new: &str,
    ) -> Result<()> {
        let raw = &self.source[token.clone()];
        let delimiter = ["\"\"\"", "'''", "\"", "'"]
            .into_iter()
            .find(|q| raw.starts_with(q))
            .ok_or("Expected a quoted literal.")?;
        let start = token.start + delimiter.len();
        if !self.source[start..token.end].starts_with(&value[..part.end]) {
            return Err(format!("Unsupported escape in version literal {raw}."));
        }
        if &value[part.clone()] != new {
            self.replacements
                .push((start + part.start..start + part.end, new.to_owned()));
        }
        Ok(())
    }

    fn finish(mut self) -> Option<String> {
        if self.replacements.is_empty() {
            return None;
        }
        let mut new = self.source.to_owned();
        self.replacements.sort_by_key(|(r, _)| r.start);
        for (range, text) in self.replacements.into_iter().rev() {
            new.replace_range(range, &text);
        }
        Some(new)
    }
}

fn table<'a, 's>(node: &'a Spanned<DeValue<'s>>) -> Result<&'a DeTable<'s>> {
    node.get_ref()
        .as_table()
        .ok_or_else(|| "Expected a table.".into())
}
fn string<'a>(node: &'a Spanned<DeValue<'_>>) -> Result<&'a str> {
    node.get_ref()
        .as_str()
        .ok_or_else(|| "Expected a literal string.".into())
}

// Keep the requirement operator when updating an existing SemVer dependency.
fn semver(value: &str) -> bool {
    if StableVersion::parse(value).is_some() {
        return true;
    }
    let (version, build) = value
        .split_once('+')
        .map_or((value, None), |(v, b)| (v, Some(b)));
    let Some((core, pre)) = version.split_once('-') else {
        return false;
    };
    let identifiers = |list: &str| {
        list.split('.')
            .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    };
    StableVersion::parse(core).is_some() && identifiers(pre) && build.is_none_or(identifiers)
}
fn requirement(
    edit: &mut Editor,
    token: Range<usize>,
    value: &str,
    prefix_len: usize,
    new: &ReleaseVersion,
) -> Result<()> {
    let requirement = &value[prefix_len..];
    if new.preview_channel().is_some() {
        return edit.replace(token, value, prefix_len..value.len(), &format!("={new}"));
    }
    if requirement == "*" {
        return Ok(());
    }
    let old = literal_requirement_version(requirement)
        .ok_or_else(|| format!("Cannot preserve internal dependency constraint '{value}'."))?;
    edit.replace(
        token,
        value,
        value.len() - old.len()..value.len(),
        new.as_str(),
    )
}

fn literal_requirement_version(requirement: &str) -> Option<&str> {
    let version = requirement
        .strip_prefix(['^', '~', '='])
        .unwrap_or(requirement);
    let short = version.split('.').count() <= 2
        && version
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    (short || semver(version)).then_some(version)
}

enum Document<'s> {
    Cargo(DeTable<'s>),
    Npm(npm::Package<'s>),
    Python(DeTable<'s>),
}

/// Read the package identity from a verified component manifest.
pub fn package_name(path: &str, source: &str) -> std::result::Result<String, Diagnostic> {
    Document::parse(path.rsplit('/').next().unwrap(), source)
        .and_then(|doc| doc.name())
        .map_err(|why| invalid(path, why))?
        .ok_or_else(|| invalid(path, "Expected a package name."))
}

impl<'s> Document<'s> {
    fn parse(name: &str, source: &'s str) -> Result<Self> {
        match name {
            "package.json" => serde_json::from_str(source)
                .map(Self::Npm)
                .map_err(|e| e.to_string()),
            "Cargo.toml" | "pyproject.toml" => {
                let t = DeTable::parse(source)
                    .map_err(|e| e.to_string())?
                    .into_inner();
                Ok(if name == "Cargo.toml" {
                    Self::Cargo(t)
                } else {
                    Self::Python(t)
                })
            }
            _ => Err("Unsupported release manifest.".into()),
        }
    }

    fn version_field(&self) -> (&'static str, bool) {
        match self {
            Document::Npm(p) => ("version", p.version.is_some()),
            Document::Cargo(t) => (
                "package.version",
                t.get("package")
                    .and_then(|p| p.get_ref().get("version"))
                    .is_some(),
            ),
            Document::Python(t) => (
                "project.version",
                t.get("project")
                    .and_then(|p| p.get_ref().get("version"))
                    .is_some(),
            ),
        }
    }

    fn name(&self) -> Result<Option<String>> {
        let (t, section) = match self {
            Self::Npm(p) => return Ok(p.name.clone()),
            Self::Cargo(t) => (t, "package"),
            Self::Python(t) => (t, "project"),
        };
        let name = t
            .get(section)
            .map(table)
            .transpose()?
            .and_then(|p| p.get("name"))
            .map(string)
            .transpose()?;
        Ok(name.map(|n| {
            if matches!(self, Self::Python(_)) {
                python::normalized(n)
            } else {
                n.to_owned()
            }
        }))
    }

    fn edit(
        &self,
        path: &str,
        edit: &mut Editor,
        version: Option<&ReleaseVersion>,
        versions: Option<&Versions>,
        shared: Option<&ReleaseVersion>,
        rendered: Option<&str>,
    ) -> Result<()> {
        match self {
            Self::Npm(p) => p.edit(path, edit, version, versions),
            Self::Cargo(t) => {
                if let Some(new) = version
                    && !cargo::inherits(t)
                {
                    toml_version(edit, t, "package", new.as_str())?;
                }
                if let Some(new) = shared {
                    toml_version(
                        edit,
                        table(t.get("workspace").ok_or("Missing workspace.")?)?,
                        "package",
                        new.as_str(),
                    )?;
                }
                if let Some(versions) = versions {
                    cargo::dependencies(path, t, versions, edit)?;
                }
                Ok(())
            }
            Self::Python(t) => {
                if let Some(new) = version {
                    python::check_static(t)?;
                    toml_version(edit, t, "project", rendered.unwrap_or(new.as_str()))?;
                }
                if let Some(versions) = versions {
                    python::dependencies(t, versions, edit)?;
                }
                Ok(())
            }
        }
    }
}

fn toml_version(edit: &mut Editor, root: &DeTable, section: &str, new: &str) -> Result<()> {
    let version = root
        .get(section)
        .map(table)
        .transpose()?
        .and_then(|p| p.get("version"))
        .ok_or_else(|| format!("Missing literal {section}.version."))?;
    let old = string(version)?;
    if section == "package" && !semver(old) {
        return Err(format!(
            "Expected a literal package version, found '{old}'."
        ));
    }
    if section == "project" && !python::version_token(old) {
        return Err(format!(
            "Expected a literal project version, found '{old}'."
        ));
    }
    edit.replace(version.span(), old, 0..old.len(), new)
}

pub fn plan(
    sources: &BTreeMap<String, String>,
    targets: &BTreeMap<String, StableVersion>,
    workspace_owners: &[String],
) -> std::result::Result<BTreeMap<String, String>, Diagnostic> {
    plan_versions(sources, &release_targets(targets), Some(workspace_owners))
}

fn release_targets<V: Clone + Into<ReleaseVersion>>(
    targets: &BTreeMap<String, V>,
) -> BTreeMap<String, ReleaseVersion> {
    targets
        .iter()
        .map(|(path, version)| (path.clone(), version.clone().into()))
        .collect()
}

/// Confirm the merged manifests already express the requested release, resolving
/// inherited Cargo versions from their committed workspace owner.
pub fn verify_versions<V: Clone + Into<ReleaseVersion>>(
    sources: &BTreeMap<String, String>,
    targets: &BTreeMap<String, V>,
) -> std::result::Result<(), Diagnostic> {
    let changes = plan_versions(sources, &release_targets(targets), None)?;
    if let Some(path) = changes.keys().next() {
        return Err(invalid(
            path,
            "Merged manifest disagrees with the dated release notes.",
        ));
    }
    Ok(())
}

pub fn plan_versions(
    sources: &BTreeMap<String, String>,
    targets: &BTreeMap<String, ReleaseVersion>,
    workspace_owners: Option<&[String]>,
) -> std::result::Result<BTreeMap<String, String>, Diagnostic> {
    plan_versions_with_published_npm(sources, targets, workspace_owners, &BTreeMap::new())
}

pub fn plan_versions_with_published_npm(
    sources: &BTreeMap<String, String>,
    targets: &BTreeMap<String, ReleaseVersion>,
    workspace_owners: Option<&[String]>,
    published_npm: &BTreeMap<std::path::PathBuf, ReleaseVersion>,
) -> std::result::Result<BTreeMap<String, String>, Diagnostic> {
    plan_target_versions(
        sources,
        targets,
        workspace_owners,
        published_npm,
        &BTreeMap::new(),
        &DependencyUpdateExclusions::default(),
    )
}

pub fn plan_target_versions(
    sources: &BTreeMap<String, String>,
    targets: &BTreeMap<String, ReleaseVersion>,
    workspace_owners: Option<&[String]>,
    published_npm: &BTreeMap<std::path::PathBuf, ReleaseVersion>,
    python_versions: &BTreeMap<String, String>,
    exclusions: &DependencyUpdateExclusions,
) -> std::result::Result<BTreeMap<String, String>, Diagnostic> {
    let mut groups = BTreeMap::<_, Versions>::new();
    for (path, version) in targets {
        if !sources.contains_key(path) {
            return Err(invalid(path, "Unsupported or untracked release manifest."));
        }
        let filename = path.rsplit('/').next().unwrap();
        if matches!(filename, "Cargo.toml" | "package.json") && !semver(version.as_str()) {
            return Err(invalid(
                path,
                format!("Manifest '{path}' requires SemVer and cannot use version '{version}'."),
            ));
        }
        groups.entry(filename).or_default();
    }
    let mut docs = BTreeMap::new();
    let mut owners = BTreeMap::new();
    for (path, source) in sources {
        let filename = path.rsplit('/').next().unwrap();
        let Some(versions) = groups.get_mut(&filename) else {
            continue;
        };
        let doc = Document::parse(filename, source).map_err(|e| invalid(path, e))?;
        if let Some(name) = doc.name().map_err(|e| invalid(path, e))? {
            if let Some(other) = owners.insert((filename, name.clone()), path)
                && (targets.contains_key(path) || targets.contains_key(other))
            {
                return Err(invalid(
                    path,
                    format!("Both {other} and {path} declare package {name}."),
                ));
            }
            if let Some(new) = targets
                .get(path)
                .or_else(|| published_npm.get(std::path::Path::new(path)))
            {
                versions.insert(
                    name,
                    ReleaseTarget {
                        path,
                        version: new,
                        rendered: python_versions.get(path).map(String::as_str),
                    },
                );
            }
        }
        docs.insert(path, (filename, doc));
    }
    let cargo_docs = docs
        .iter()
        .filter_map(|(path, (_, doc))| match doc {
            Document::Cargo(t) => Some((path.as_str(), t)),
            _ => None,
        })
        .collect();
    let shared = cargo::shared_versions(&cargo_docs, targets, workspace_owners)?;
    let mut edits = BTreeMap::new();
    for (path, (filename, doc)) in docs {
        let mut edit = Editor {
            source: &sources[path],
            replacements: Vec::new(),
        };
        doc.edit(
            path,
            &mut edit,
            targets.get(path),
            exclusions
                .matching(path)
                .is_none()
                .then_some(&groups[filename]),
            shared.get(path.as_str()).copied(),
            python_versions.get(path).map(String::as_str),
        )
        .map_err(|e| invalid(path, e))?;
        if let Some(text) = edit.finish() {
            edits.insert(path.clone(), text);
        }
    }
    Ok(edits)
}
pub(crate) mod mobile;
