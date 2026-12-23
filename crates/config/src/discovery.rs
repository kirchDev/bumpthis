//! Infer components from package manifests when release settings are absent.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{RootFile, TagFormat};
use serde::Deserialize;

use crate::{Component, Config, Files, Preview, working_files};

pub(crate) const ROOT_FILES: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "pnpm-workspace.yaml",
    "composer.json",
    "sfdx-project.json",
    "app.json",
    "version.go",
    "pom.xml",
    "Chart.yaml",
    "pubspec.yaml",
    "go.mod",
    "DESCRIPTION",
    "mix.exs",
    "dune-project",
    "MODULE.bazel",
];

pub(super) fn preview(
    root: &Path,
    head: Option<&str>,
    had_explicit_config: bool,
) -> Result<Preview, Diagnostic> {
    let mut manifests = working_files(root, ROOT_FILES)?;
    let working_members = members(root, None, &manifests)?;
    let differs_from_head = had_explicit_config
        || match head {
            Some(id) => {
                manifests != bumpthis_git::read_root_files(root, id, ROOT_FILES)?
                    || working_members != members(root, Some(id), &manifests)?
            }
            None => !manifests.is_empty(),
        };
    manifests.extend(working_members);
    Ok(Preview {
        config: detect(root, head, &manifests)?,
        differs_from_head,
    })
}

pub(super) fn at_revision(root: &Path, commit: &str) -> Result<Config, Diagnostic> {
    let mut manifests = bumpthis_git::read_root_files(root, commit, ROOT_FILES)?;
    manifests.extend(members(root, Some(commit), &manifests)?);
    detect(root, Some(commit), &manifests)
}

pub(super) fn invalid(path: &str, message: impl ToString) -> Diagnostic {
    Diagnostic::new(
        "config.discovery_failed",
        message.to_string(),
        "Check the package manifest or specify components in a bumpthis configuration file.",
    )
    .at(Location::File(path.into()))
}

fn source<'a>(path: &str, file: &'a RootFile) -> Result<&'a str, Diagnostic> {
    match file {
        RootFile::Regular(bytes) => str::from_utf8(bytes).map_err(|e| invalid(path, e)),
        RootFile::NonRegular => Err(invalid(path, "Expected a regular package manifest.")),
    }
}

#[derive(Default, Deserialize)]
struct Package {
    name: Option<String>,
    version: Option<serde_json::Value>,
    #[serde(default)]
    dynamic: Vec<String>,
}

#[derive(Default, Deserialize)]
struct Cargo {
    package: Option<Package>,
    #[serde(default)]
    workspace: Workspace,
}

#[derive(Default, Deserialize)]
struct Workspace {
    #[serde(default)]
    members: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
    package: Option<Package>,
}

impl Workspace {
    fn patterns(self) -> Vec<String> {
        let mut patterns = self.members;
        patterns.extend(self.exclude.into_iter().map(|p| format!("!{p}")));
        patterns
    }
}

#[derive(Deserialize)]
struct Python {
    project: Option<Package>,
}

#[derive(Default, Deserialize)]
struct Packages {
    #[serde(default)]
    packages: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum NpmWorkspaces {
    List(Vec<String>),
    Object(Packages),
}

#[derive(Deserialize)]
struct Npm {
    workspaces: Option<NpmWorkspaces>,
}

// Git's glob pathspecs handle stars and character classes. npm and pnpm also
// accept brace alternatives, which become separate Git pathspecs.
fn npm_patterns(patterns: Vec<String>, source: &str) -> Result<Vec<String>, Diagnostic> {
    let mut pending = patterns;
    let mut expanded = Vec::new();
    while let Some(pattern) = pending.pop() {
        let group = pattern.find('}').and_then(|end| {
            let start = pattern[..end].rfind('{')?;
            let choices = &pattern[start + 1..end];
            choices.contains(',').then_some((start, end, choices))
        });
        if let Some((start, end, choices)) = group {
            for choice in choices.split(',') {
                pending.push(format!(
                    "{}{choice}{}",
                    &pattern[..start],
                    &pattern[end + 1..]
                ));
                if pending.len() + expanded.len() > 4096 {
                    return Err(invalid(source, "Too many expanded workspace patterns."));
                }
            }
        } else {
            expanded.push(pattern);
        }
    }
    Ok(expanded)
}

fn member_paths(
    root: &Path,
    commit: Option<&str>,
    roots: &Files,
) -> Result<BTreeSet<String>, Diagnostic> {
    let mut paths = BTreeSet::new();
    for (name, file) in roots {
        paths.extend(declared_members(
            root,
            commit,
            "",
            name,
            source(name, file)?,
        )?);
    }
    Ok(paths)
}

/// Resolve declared workspace members against Git's file list in this snapshot.
pub(crate) fn declared_members(
    root: &Path,
    commit: Option<&str>,
    prefix: &str,
    name: &str,
    text: &str,
) -> Result<BTreeSet<String>, Diagnostic> {
    let (patterns, manifest) = match name {
        "Cargo.toml" => {
            let w = toml::from_str::<Cargo>(text)
                .map_err(|e| invalid(name, e))?
                .workspace;
            (w.patterns(), "Cargo.toml")
        }
        "package.json" => {
            let patterns = match serde_json::from_str::<Npm>(text)
                .map_err(|e| invalid(name, e))?
                .workspaces
            {
                Some(NpmWorkspaces::List(p)) => p,
                Some(NpmWorkspaces::Object(w)) => w.packages,
                None => return Ok(BTreeSet::new()),
            };
            (patterns, "package.json")
        }
        "pnpm-workspace.yaml" => (
            yaml_serde::from_str::<Packages>(text)
                .map_err(|e| invalid(name, e))?
                .packages,
            "package.json",
        ),
        _ => return Ok(BTreeSet::new()),
    };
    resolve_member_patterns(root, commit, prefix, name, patterns, manifest)
}

/// The committed npm or pnpm project that a package belongs to.
pub struct NpmProject {
    /// Directory of the .npmrc that applies to the package.
    pub dir: std::path::PathBuf,
    /// Committed pnpm-workspace.yaml in the package directory or above it.
    pub pnpm_workspace: Option<String>,
}

pub fn npm_project(root: &Path, commit: &str, package: &Path) -> Result<NpmProject, Diagnostic> {
    let member = package
        .join("package.json")
        .to_string_lossy()
        .replace('\\', "/");
    let mut npm_root = None;
    for parent in package.ancestors() {
        let prefix = parent.to_string_lossy().replace('\\', "/");
        let prefix = if prefix.is_empty() {
            prefix
        } else {
            format!("{prefix}/")
        };
        let manifest = format!("{prefix}package.json");
        let pnpm = format!("{prefix}pnpm-workspace.yaml");
        let files = bumpthis_git::read_root_files(root, commit, &[&manifest, &pnpm])?;
        if matches!(files.get(&pnpm), Some(bumpthis_git::RootFile::Regular(_))) {
            return Ok(NpmProject {
                dir: parent.to_owned(),
                pnpm_workspace: Some(pnpm),
            });
        }
        if parent != package
            && npm_root.is_none()
            && let Some(file) = files.get(&manifest)
            && declared_members(
                root,
                Some(commit),
                &prefix,
                "package.json",
                source(&manifest, file)?,
            )?
            .contains(&member)
        {
            npm_root = Some(parent.to_owned());
        }
    }
    Ok(NpmProject {
        dir: npm_root.unwrap_or_else(|| package.to_owned()),
        pnpm_workspace: None,
    })
}

/// Only uv's lock uses the workspace declaration in pyproject.toml.
pub(crate) fn uv_workspace_members(
    root: &Path,
    head: &str,
    prefix: &str,
    text: &str,
) -> Result<BTreeSet<String>, Diagnostic> {
    let path = format!("{prefix}pyproject.toml");
    let document: toml::Table = toml::from_str(text).map_err(|e| invalid(&path, e))?;
    let Some(workspace) = document
        .get("tool")
        .and_then(|tool| tool.get("uv"))
        .and_then(|uv| uv.get("workspace"))
    else {
        return Ok(BTreeSet::new());
    };
    let workspace: Workspace = workspace
        .clone()
        .try_into()
        .map_err(|e| invalid(&path, e))?;
    resolve_member_patterns(
        root,
        Some(head),
        prefix,
        &path,
        workspace.patterns(),
        "pyproject.toml",
    )
}

fn resolve_member_patterns(
    root: &Path,
    commit: Option<&str>,
    prefix: &str,
    name: &str,
    patterns: Vec<String>,
    manifest: &str,
) -> Result<BTreeSet<String>, Diagnostic> {
    let patterns = if manifest == "package.json" {
        npm_patterns(patterns, name)?
    } else {
        patterns
    };
    let mut specs = Vec::new();
    let mut has_member = false;
    for pattern in patterns {
        let (magic, dir) = match pattern.strip_prefix('!') {
            Some(exclude) => ("top,glob,exclude", exclude),
            None => ("top,glob", pattern.as_str()),
        };
        let dir = dir.trim_start_matches("./").trim_end_matches('/');
        if dir.is_empty() || dir == "." {
            continue;
        }
        if Path::new(dir)
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(invalid(
                name,
                format!("Expected a repository-relative workspace pattern, found '{dir}'."),
            ));
        }
        has_member |= magic == "top,glob";
        specs.push(format!(":({magic}){prefix}{dir}/{manifest}"));
        if manifest != "pyproject.toml" {
            specs.push(format!(":({magic}){prefix}{dir}/pyproject.toml"));
        }
    }
    if has_member {
        if manifest == "package.json" {
            specs.push(":(top,glob,exclude)**/node_modules/**".into());
        }
        return Ok(bumpthis_git::workspace_paths(root, commit, &specs)?
            .into_iter()
            .collect());
    }
    Ok(BTreeSet::new())
}

/// Read member contents only after the workspace declarations select their paths.
fn members(root: &Path, commit: Option<&str>, roots: &Files) -> Result<Files, Diagnostic> {
    crate::manifest_files(root, commit, &member_paths(root, commit, roots)?)
}

fn ecosystem_package(path: &str, text: &str) -> Result<Option<Package>, Diagnostic> {
    let name = match path.rsplit('/').next() {
        Some("sfdx-project.json" | "app.json") => {
            let doc: serde_json::Value =
                serde_json::from_str(text).map_err(|e| invalid(path, e))?;
            let (name, version) = if path.ends_with("app.json") {
                (
                    doc.pointer("/expo/slug")
                        .or_else(|| doc.pointer("/expo/name")),
                    doc.pointer("/expo/version"),
                )
            } else {
                let package = doc
                    .get("packageDirectories")
                    .and_then(|v| v.as_array())
                    .and_then(|dirs| dirs.iter().find(|d| d["default"] == true));
                (
                    package
                        .and_then(|p| p.get("package"))
                        .or_else(|| doc.get("name")),
                    package.and_then(|p| p.get("versionNumber")),
                )
            };
            return Ok(Some(Package {
                name: name.and_then(|n| n.as_str()).map(str::to_owned),
                version: version.cloned(),
                ..Default::default()
            }));
        }
        Some("composer.json") => {
            return serde_json::from_str(text)
                .map(Some)
                .map_err(|e| invalid(path, e));
        }
        Some("Chart.yaml" | "pubspec.yaml") => {
            return yaml_serde::from_str(text)
                .map(Some)
                .map_err(|e| invalid(path, e));
        }
        Some("pom.xml") => {
            let doc = roxmltree::Document::parse(text).map_err(|e| invalid(path, e))?;
            let root = doc.root_element();
            if root.tag_name().name() != "project" {
                return Ok(None);
            }
            fn child<'a, 'b>(
                node: roxmltree::Node<'a, 'b>,
                name: &str,
            ) -> Option<roxmltree::Node<'a, 'b>> {
                node.children()
                    .find(|n| n.is_element() && n.tag_name().name() == name)
            }
            let text_of = |node: roxmltree::Node| node.text().map(|s| s.trim().to_owned());
            return Ok(Some(Package {
                name: child(root, "artifactId").and_then(text_of),
                version: child(root, "version")
                    .or_else(|| child(root, "parent").and_then(|p| child(p, "version")))
                    .and_then(text_of)
                    .map(Into::into),
                ..Default::default()
            }));
        }
        Some("go.mod") => text
            .lines()
            .find_map(|s| s.strip_prefix("module "))
            .map(|s| s.trim().trim_matches('"')),
        Some("DESCRIPTION") => text
            .lines()
            .find_map(|s| s.strip_prefix("Package:"))
            .map(str::trim),
        Some("mix.exs") => regex::Regex::new(r"\bapp:\s*:([a-z][a-z0-9_]*)")
            .unwrap()
            .captures(text)
            .map(|c| c.get(1).unwrap().as_str()),
        Some("dune-project") => regex::Regex::new(r"(?m)^\(name\s+([^\s)]+)\)")
            .unwrap()
            .captures(text)
            .map(|c| c.get(1).unwrap().as_str()),
        Some("MODULE.bazel") => {
            regex::Regex::new(r#"(?ms)^module\s*\([^)]*?\bname\s*=\s*["']([^"']+)["']"#)
                .unwrap()
                .captures(text)
                .map(|c| c.get(1).unwrap().as_str())
        }
        _ => None,
    };
    Ok(name.map(|n| Package {
        name: Some(n.into()),
        ..Default::default()
    }))
}

fn detect(root: &Path, commit: Option<&str>, files: &Files) -> Result<Config, Diagnostic> {
    let mut config = Config::default();
    let mut roots = BTreeMap::new();
    let cargo_workspace = files
        .get("Cargo.toml")
        .map(|file| {
            toml::from_str::<Cargo>(source("Cargo.toml", file)?)
                .map_err(|e| invalid("Cargo.toml", e))
        })
        .transpose()?
        .and_then(|c| c.workspace.package)
        .and_then(|p| p.version);
    let established = |path: &str| {
        matches!(
            path.rsplit('/').next(),
            Some("package.json" | "Cargo.toml" | "pyproject.toml")
        )
    };
    let mut manifests: Vec<_> = files.iter().collect();
    manifests.sort_by_key(|(path, _)| !established(path));
    for (path, file) in manifests {
        let manifest = Path::new(path);
        let parent = manifest.parent().unwrap();
        let directory = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        // A second ecosystem may be tooling for an already identified package.
        // Expo's app.json supplies additional version fields for its npm package.
        if !established(path)
            && path != "app.json"
            && roots
                .get(directory)
                .is_some_and(|(_, owner): &(String, &String)| established(owner))
        {
            continue;
        }
        let text = source(path, file)?;
        if path == "go.mod" && files.contains_key("version.go") {
            config
                .version_files
                .push(crate::version_files::presets::file(
                    "version.go".into(),
                    crate::Updater::Go,
                    Some("Version"),
                ));
        }
        let package: Option<Package> = match manifest.file_name().and_then(|n| n.to_str()) {
            Some("package.json") => Some(serde_json::from_str(text).map_err(|e| invalid(path, e))?),
            Some("Cargo.toml") => {
                toml::from_str::<Cargo>(text)
                    .map_err(|e| invalid(path, e))?
                    .package
            }
            Some("pyproject.toml") => toml::from_str::<Python>(text)
                .map_err(|e| invalid(path, e))?
                .project
                .filter(|p| !p.dynamic.iter().any(|key| key == "version")),
            _ => ecosystem_package(path, text)?,
        };
        let Some(Package {
            name: Some(name),
            version,
            ..
        }) = package
        else {
            continue;
        };
        if name.trim().is_empty() {
            return Err(invalid(path, "Expected a nonempty package name."));
        }
        let inherited = manifest.ends_with("Cargo.toml")
            && version
                .as_ref()
                .and_then(|v| v.get("workspace"))
                .and_then(|v| v.as_bool())
                == Some(true);
        let version_note = if inherited {
            let version = cargo_workspace
                .as_ref()
                .and_then(|v| v.as_str())
                .ok_or_else(|| invalid(path, "Missing workspace.package.version in Cargo.toml."))?;
            format!("version {version} from Cargo.toml")
        } else if let Some(version) = version.as_ref().and_then(|v| v.as_str()) {
            format!("version {version}")
        } else if manifest.ends_with("pyproject.toml") {
            continue;
        } else {
            "no static version declared".into()
        };
        if path == "composer.json" && version.is_none() {
            if let Some(id) = commit
                && matches!(
                    bumpthis_git::read_root_files(root, id, &["VERSION"])?.get("VERSION"),
                    Some(RootFile::Regular(_))
                )
            {
                config
                    .version_files
                    .push(crate::version_files::presets::file(
                        "VERSION".into(),
                        crate::Updater::Plain,
                        None,
                    ));
            }
        } else if (!manifest.ends_with("pom.xml")
            || crate::version_targets::maven_has_literal_version(path, text).unwrap_or(false))
            && let Some(mut file) = crate::version_files::presets::manifest(path)
        {
            if file.updater == crate::Updater::Expo
                && let Some(npm) = files.get("package.json")
            {
                let doc: serde_json::Value = serde_json::from_str(source("package.json", npm)?)
                    .map_err(|e| invalid("package.json", e))?;
                file.key = doc
                    .pointer("/dependencies/expo")
                    .or_else(|| doc.pointer("/devDependencies/expo"))
                    .or_else(|| doc.pointer("/peerDependencies/expo"))
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                config.version_files.push(file);
                if doc.get("name").and_then(|v| v.as_str()).is_some() {
                    continue;
                }
            } else {
                config.version_files.push(file);
            }
        }
        if let Some((other_name, other_path)) = roots.insert(directory, (name.clone(), path))
            && other_name != name
        {
            return Err(invalid(
                path,
                format!(
                    "{other_path} and {path} declare different packages at the same component root."
                ),
            ));
        }
        let component = config
            .components
            .entry(name.clone())
            .or_insert_with(|| Component {
                draft: config.draft,
                api_minimum: false,
                major_tag: config.major_tag,
                initial_version: None,
                name: name.to_owned(),
                release_as: None,
                changelog: Default::default(),
                path: directory.into(),
                tag_template: String::new(),
                version_scheme: config.version_scheme,
                calver_pattern: config.calver_pattern.unwrap_or_default(),
                rules: None,
            });
        if component.path != directory {
            return Err(invalid(
                path,
                format!("Several package manifests declare component '{name}'."),
            ));
        }
        config
            .detection
            .push(format!("Detected {name} in {path} ({version_note})."));
    }
    if !config.components.is_empty() {
        let tags = commit
            .map(|id| bumpthis_git::reachable_tags_at(root, id))
            .transpose()?
            .unwrap_or_default();
        let sole = config.components.len() == 1;
        let mut formats = Vec::new();
        for (name, component) in &mut config.components {
            let root_or_sole = sole || component.path == Path::new(".");
            let (template, sample) = tag_family(name, root_or_sole, &tags)?;
            component.tag_template = template.into();
            formats.push(TagFormat::for_component(Some(name), Some(template))?);
            let evidence = match sample {
                Some(tag) => format!("from reachable tag {tag}"),
                None => "by default (no matching release tag)".into(),
            };
            config.detection.push(format!(
                "Using tag template {template} for {name} {evidence}."
            ));
        }
        TagFormat::validate_namespaces(&formats)?;
    }
    Ok(config)
}

fn tag_family<'a>(
    name: &str,
    root_or_sole: bool,
    tags: &'a [String],
) -> Result<(&'static str, Option<&'a str>), Diagnostic> {
    for templates in [
        &["{component}@{version}", "{component}-v{version}"][..],
        if root_or_sole {
            &["v{version}", "{version}"][..]
        } else {
            &[]
        },
    ] {
        let mut selected = None;
        for &template in templates {
            let format = TagFormat::for_component(Some(name), Some(template))?;
            if let Some(tag) = tags.iter().find(|tag| format.version(tag).is_some()) {
                if let Some((_, previous)) = selected {
                    return Err(Diagnostic::new(
                        "config.ambiguous_tag_family",
                        format!(
                            "Reachable tags '{previous}' and '{tag}' select competing tag families for '{name}'."
                        ),
                        format!(
                            "Set an explicit tag-template for component '{name}' in the bumpthis configuration."
                        ),
                    ));
                }
                selected = Some((template, tag.as_str()));
            }
        }
        if let Some((template, sample)) = selected {
            return Ok((template, Some(sample)));
        }
    }
    Ok((
        if root_or_sole {
            "v{version}"
        } else {
            "{component}-v{version}"
        },
        None,
    ))
}
