use super::{
    Editor,
    node::{self, Project},
};
use crate::version_files::Result;
use serde::Deserialize;
use std::collections::BTreeMap;

fn replace(edit: &mut Editor, token: &str, new: &str) {
    if token != new {
        let start = token.as_ptr() as usize - edit.source.as_ptr() as usize;
        edit.replacements
            .push((start..start + token.len(), new.into()));
    }
}

pub(super) fn file_members<'a>(
    lock: &'a str,
    source: &'a str,
) -> impl Iterator<Item = String> + 'a {
    source
        .lines()
        .filter(|line| !line.starts_with([' ', '#']))
        .filter_map(|line| line.strip_suffix(':'))
        .flat_map(|header| header.split(", "))
        .filter_map(move |selector| {
            let (_, dir) = selector.trim_matches('"').rsplit_once("@file:")?;
            crate::version_files::graph::relative_manifest(lock, dir, "package.json")
        })
}

fn classic(edit: &mut Editor, projects: &[Project]) -> Result<()> {
    // Yarn Classic omits linked workspaces. Directory dependencies have a
    // file selector and a real version. Registry entries may share the name.
    let mut local = None;
    for line in edit.source.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if !line.starts_with(' ') {
            let selectors = line.strip_suffix(':').ok_or("Malformed Yarn selector.")?;
            local = None;
            let mut other = false;
            for selector in selectors.split(", ") {
                let selector = selector.trim_matches('"');
                if let Some((name, dir)) = selector.rsplit_once("@file:") {
                    let project = projects.iter().find(|p| {
                        p.before["name"].as_str() == Some(name)
                            && node::points_to("", dir, &p.directory)
                    });
                    if let Some(project) = project {
                        if local.is_some_and(|p: &Project| p.directory != project.directory) {
                            return Err("Ambiguous Yarn directory selectors.".into());
                        }
                        local = Some(project);
                    } else {
                        other = true;
                    }
                } else if projects
                    .iter()
                    .flat_map(Project::requirements)
                    .any(|(_, key, old, _)| selector == format!("{key}@{old}"))
                {
                    return Err(format!("{selector} resolves outside the workspace."));
                } else {
                    other = true;
                }
            }
            if other && local.is_some() {
                return Err("Mixed local and external Yarn selectors.".into());
            }
        } else if let Some(p) = local {
            if let Some(version) = line.strip_prefix("  version ") {
                let token = version.trim_matches('"');
                if p.before["version"].as_str() != Some(token) {
                    return Err(format!("Stale Yarn version {token}."));
                }
                replace(
                    edit,
                    token,
                    p.after["version"]
                        .as_str()
                        .ok_or("Missing package version.")?,
                );
            } else if let Some((key, value)) =
                line.strip_prefix("    ").and_then(|s| s.split_once(' '))
            {
                for (_, dependency, old, new) in p.requirements() {
                    if key.trim_matches('"') == dependency && value.trim_matches('"') == old {
                        replace(edit, value.trim_matches('"'), new);
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Entry<'a> {
    #[serde(borrow)]
    resolution: Option<&'a str>,
    version: Option<&'a str>,
    dependencies: BTreeMap<&'a str, &'a str>,
    peer_dependencies: BTreeMap<&'a str, &'a str>,
}

fn berry(edit: &mut Editor, projects: &[Project]) -> Result<()> {
    // Metadata contains numeric scalars, unlike the package records.
    #[derive(Deserialize)]
    struct Lock<'a> {
        __metadata: serde::de::IgnoredAny,
        #[serde(flatten, borrow)]
        packages: BTreeMap<&'a str, Entry<'a>>,
    }
    if edit
        .source
        .lines()
        .flat_map(str::split_whitespace)
        .any(|s| s.starts_with(['&', '*']))
    {
        return Err("Cannot edit shared Yarn YAML scalars.".into());
    }
    let lock: Lock = serde_yaml_ng::from_str(edit.source).map_err(|e| e.to_string())?;
    let mut descriptors = BTreeMap::new();
    for p in projects {
        let dir = if p.directory.is_empty() {
            "."
        } else {
            &p.directory
        };
        let name = p.before["name"].as_str();
        let locator = match name {
            Some(name) => format!("{name}@workspace:{dir}"),
            None if p.directory.is_empty() => {
                let mut roots = lock
                    .packages
                    .values()
                    .filter_map(|e| e.resolution)
                    .filter(|r| r.ends_with("@workspace:."));
                let root = roots.next().ok_or("Missing Yarn root workspace.")?;
                if roots.next().is_some() {
                    return Err("Ambiguous Yarn root workspace.".into());
                }
                root.to_owned()
            }
            None => return Err("Missing workspace name.".into()),
        };
        let entry = lock
            .packages
            .values()
            .find(|e| e.resolution == Some(&locator))
            .ok_or_else(|| format!("Missing {locator}."))?;
        if let Some(token) = entry.version
            && token != "0.0.0-use.local"
            && let Some(new) = p.after["version"].as_str()
        {
            if p.before["version"].as_str() != Some(token) {
                return Err(format!("Stale version for {locator}."));
            }
            replace(edit, token, new);
        }
        for (group, key, old, new) in p.requirements() {
            let target = node::target(projects, key, old)?;
            let deps = if group == "peerDependencies" {
                &entry.peer_dependencies
            } else {
                &entry.dependencies
            };
            let Some(&token) = deps.get(key) else {
                return Err(format!("Missing {locator}/{key}."));
            };
            let updated = if token == old {
                new.to_owned()
            } else if token.strip_prefix("npm:") == Some(old) {
                format!("npm:{new}")
            } else {
                return Err(format!("Stale requirement {key}."));
            };
            replace(edit, token, &updated);
            if group != "peerDependencies" {
                descriptors.insert(
                    format!("{key}@{token}"),
                    (format!("{key}@{updated}"), target),
                );
            }
        }
    }
    for (old, (new, target)) in descriptors {
        let (header, entry) = lock
            .packages
            .iter()
            .find(|(k, _)| k.split(", ").any(|s| s == old))
            .ok_or_else(|| format!("Missing {old}."))?;
        let dir = entry
            .resolution
            .and_then(|r| r.rsplit_once("@workspace:"))
            .map(|(_, d)| d);
        if !dir.is_some_and(|d| node::points_to("", d, target)) {
            return Err(format!("Unexpected resolution for {old}."));
        }
        let token = header.split(", ").find(|s| *s == old).unwrap();
        replace(edit, token, &new);
    }
    edit.replacements.sort_by_key(|(r, _)| r.start);
    edit.replacements.dedup();
    Ok(())
}

pub(super) fn update(edit: &mut Editor, format: &mut String, projects: &[Project]) -> Result<()> {
    *format =
        super::unsupported_version("yarn.lock", edit.source).unwrap_or_else(|| "unknown".into());
    match format.as_str() {
        "1" if edit.source.lines().any(|s| s == "# yarn lockfile v1") => classic(edit, projects),
        "4" | "5" | "6" | "7" | "8" | "9" | "10" => berry(edit, projects),
        _ => Err("Unsupported Yarn lockfile.".into()),
    }
}
