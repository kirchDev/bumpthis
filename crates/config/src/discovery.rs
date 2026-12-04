//! Infer components from package manifests when release settings are absent.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{RootFile, TagFormat};
use serde::Deserialize;

use crate::{Component, Config, Files, Preview, working_files};

const ROOT_FILES: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "pnpm-workspace.yaml",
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

fn invalid(path: &str, message: impl ToString) -> Diagnostic {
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
        if let Some(members) = declared_members(root, commit, "", name, source(name, file)?)? {
            paths.extend(members);
        }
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
) -> Result<Option<BTreeSet<String>>, Diagnostic> {
    let (patterns, manifest) = match name {
        "Cargo.toml" => {
            let w = toml::from_str::<Cargo>(text)
                .map_err(|e| invalid(name, e))?
                .workspace;
            let mut patterns = w.members;
            patterns.extend(w.exclude.into_iter().map(|p| format!("!{p}")));
            (patterns, "Cargo.toml")
        }
        "package.json" => {
            let patterns = match serde_json::from_str::<Npm>(text)
                .map_err(|e| invalid(name, e))?
                .workspaces
            {
                Some(NpmWorkspaces::List(p)) => p,
                Some(NpmWorkspaces::Object(w)) => w.packages,
                None => return Ok(None),
            };
            (patterns, "package.json")
        }
        "pnpm-workspace.yaml" => (
            serde_yaml_ng::from_str::<Packages>(text)
                .map_err(|e| invalid(name, e))?
                .packages,
            "package.json",
        ),
        _ => return Ok(None),
    };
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
        for filename in [manifest, "pyproject.toml"] {
            specs.push(format!(":({magic}){prefix}{dir}/{filename}"));
        }
    }
    if has_member {
        if manifest == "package.json" {
            specs.push(":(top,glob,exclude)**/node_modules/**".into());
        }
        return Ok(Some(
            bumpthis_git::workspace_paths(root, commit, &specs)?
                .into_iter()
                .collect(),
        ));
    }
    Ok(Some(BTreeSet::new()))
}

/// Read member contents only after the workspace declarations select their paths.
fn members(root: &Path, commit: Option<&str>, roots: &Files) -> Result<Files, Diagnostic> {
    let paths = member_paths(root, commit, roots)?;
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
                            return Err(invalid(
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
    for (path, file) in files {
        let manifest = Path::new(path);
        let text = source(path, file)?;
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
            _ => continue,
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
        let parent = manifest.parent().unwrap();
        let directory = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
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
                path: directory.into(),
                tag_template: String::new(),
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
