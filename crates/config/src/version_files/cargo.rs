use super::{DeTable, Editor, Result, Versions, requirement, string, table};

pub(super) fn dependencies(
    path: &str,
    root: &DeTable,
    versions: &Versions,
    edit: &mut Editor,
) -> Result<()> {
    for deps in dependency_groups(root)? {
        edit_dependencies(path, deps, versions, edit)?;
    }
    if let Some(workspace) = root.get("workspace") {
        for deps in dependency_groups(table(workspace)?)? {
            edit_dependencies(path, deps, versions, edit)?;
        }
    }
    Ok(())
}

pub(super) fn dependency_groups<'a, 's>(root: &'a DeTable<'s>) -> Result<Vec<&'a DeTable<'s>>> {
    let mut sections = vec![root];
    if let Some(targets) = root.get("target") {
        for target in table(targets)?.values() {
            sections.push(table(target)?);
        }
    }
    let mut groups = Vec::new();
    for section in sections {
        for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
            if let Some(deps) = section.get(key) {
                groups.push(table(deps)?);
            }
        }
    }
    Ok(groups)
}

fn edit_dependencies(
    path: &str,
    deps: &DeTable,
    versions: &Versions,
    edit: &mut Editor,
) -> Result<()> {
    for (key, spec) in deps {
        let mut name = key.get_ref().as_ref();
        let version = if let Some(detail) = spec.get_ref().as_table() {
            if let Some(alias) = detail.get("package") {
                name = string(alias)?;
            }
            if detail.contains_key("git") || detail.contains_key("registry") {
                continue;
            }
            if let Some(location) = detail.get("path")
                && let Some(target) = versions.get(name)
                && relative_manifest(path, string(location)?).as_deref() != Some(target.path)
            {
                continue;
            }
            let Some(version) = detail.get("version") else {
                continue;
            };
            version
        } else {
            spec
        };
        if let Some(new) = versions.get(name) {
            requirement(edit, version.span(), string(version)?, 0, new.version)?;
        }
    }
    Ok(())
}

pub(super) fn inherits(root: &DeTable) -> bool {
    root.get("package")
        .and_then(|p| p.get_ref().get("version"))
        .and_then(|v| v.get_ref().get("workspace"))
        .and_then(|w| w.get_ref().as_bool())
        == Some(true)
}

pub(super) type Workspaces<'a> = std::collections::BTreeMap<&'a str, &'a DeTable<'a>>;

pub(super) fn relative_manifest(manifest: &str, directory: &str) -> Option<String> {
    super::graph::relative_manifest(manifest, directory, "Cargo.toml")
}

pub(super) fn owner(path: &str, root: &DeTable, manifests: &Workspaces) -> Result<String> {
    use std::path::Path;
    let parent = Path::new(path).parent().unwrap();
    // An explicit package.workspace can name a non-ancestor workspace.
    let workspace = root
        .get("package")
        .and_then(|p| p.get_ref().get("workspace"));
    if let Some(node) = workspace {
        let owner = relative_manifest(path, string(node)?)
            .ok_or("Workspace owner lies outside the release repository.")?;
        if manifests
            .get(owner.as_str())
            .is_some_and(|t| t.contains_key("workspace"))
        {
            return Ok(owner);
        }
    } else {
        for dir in parent.ancestors() {
            let path = dir
                .join("Cargo.toml")
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            if manifests
                .get(path.as_str())
                .is_some_and(|t| t.contains_key("workspace"))
            {
                return Ok(path);
            }
        }
    }
    Err("Cannot resolve the Cargo workspace owner.".into())
}

pub(super) fn shared_versions<'a>(
    manifests: &Workspaces,
    targets: &'a std::collections::BTreeMap<String, super::ReleaseVersion>,
    owners: Option<&[String]>,
) -> std::result::Result<
    std::collections::BTreeMap<String, &'a super::ReleaseVersion>,
    super::Diagnostic,
> {
    let mut shared = std::collections::BTreeMap::new();
    for (&path, root) in manifests {
        if !inherits(root) {
            continue;
        }
        let owner = owner(path, root, manifests).map_err(|why| super::invalid(path, why))?;
        let target = targets.get(path);
        if !owners.map_or(target.is_some(), |owners| owners.contains(&owner)) {
            if target.is_some() {
                return Err(super::invalid(
                    path,
                    format!("Specify --workspace-owner {owner} for the inherited version."),
                ));
            }
            continue;
        }
        let new = target.ok_or_else(|| {
            super::invalid(
                path,
                format!("Changing {owner} also changes {path}. Include every inheriting package."),
            )
        })?;
        if shared
            .insert(owner.clone(), new)
            .is_some_and(|previous| previous != new)
        {
            return Err(super::invalid(
                &owner,
                "Inheriting members request different versions.",
            ));
        }
    }
    for owner in owners.unwrap_or_default() {
        if !shared.contains_key(owner) {
            return Err(super::invalid(
                owner,
                "No requested package inherits this workspace version.",
            ));
        }
    }
    Ok(shared)
}

pub(super) fn release_dependencies(
    path: &str,
    root: &DeTable,
    manifests: &Workspaces,
    include_dev: bool,
) -> Result<Vec<super::graph::Dependency>> {
    use super::graph::Dependency;
    let mut sections = vec![root];
    if let Some(targets) = root.get("target") {
        for target in table(targets)?.values() {
            sections.push(table(target)?);
        }
    }
    let mut found = Vec::new();
    for section in sections {
        for key in ["dependencies", "build-dependencies", "dev-dependencies"] {
            if key == "dev-dependencies" && !include_dev {
                continue;
            }
            let Some(deps) = section.get(key) else {
                continue;
            };
            for (alias, spec) in table(deps)? {
                let name = alias.get_ref().as_ref();
                let inherited = spec
                    .get_ref()
                    .get("workspace")
                    .and_then(|v| v.get_ref().as_bool())
                    == Some(true);
                let (base, spec) = if inherited {
                    let owner = owner(path, root, manifests)?;
                    let spec = manifests[owner.as_str()]
                        .get("workspace")
                        .and_then(|w| w.get_ref().get("dependencies"))
                        .and_then(|deps| deps.get_ref().get(name))
                        .ok_or_else(|| format!("Missing workspace dependency '{name}'."))?;
                    (owner, spec)
                } else {
                    (path.to_owned(), spec)
                };
                let detail = spec.get_ref();
                if detail.get("git").is_some() {
                    continue;
                }
                if let Some(dir) = detail.get("path") {
                    if let Some(path) = relative_manifest(&base, string(dir)?) {
                        found.push(Dependency::Manifest(path));
                    }
                } else if detail.get("registry").is_none() {
                    let name = detail
                        .get("package")
                        .map(string)
                        .transpose()?
                        .unwrap_or(name);
                    found.push(Dependency::Name(name.into()));
                }
            }
        }
    }
    Ok(found)
}
