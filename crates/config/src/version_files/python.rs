use super::{DeTable, DeValue, Editor, Result, Spanned, Versions, string, table};

pub(super) fn normalized(name: &str) -> String {
    name.split(['-', '_', '.'])
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("-")
}

pub(super) fn dependencies(root: &DeTable, versions: &Versions, edit: &mut Editor) -> Result<()> {
    let Some(project) = root.get("project") else {
        return Ok(());
    };
    let project = table(project)?;
    if let Some(list) = project.get("dependencies") {
        requirements(list, versions, edit)?;
    }
    if let Some(groups) = project.get("optional-dependencies") {
        for list in table(groups)?.values() {
            requirements(list, versions, edit)?;
        }
    }
    Ok(())
}

fn requirements(list: &Spanned<DeValue>, versions: &Versions, edit: &mut Editor) -> Result<()> {
    for node in list
        .get_ref()
        .as_array()
        .ok_or("Expected an array of PEP 508 requirements.")?
        .iter()
    {
        let value = string(node)?;
        let spec = value.split(';').next().unwrap().trim();
        let end = spec
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
            .unwrap_or(spec.len());
        let Some(new) = versions
            .get(&normalized(&spec[..end]))
            .map(|t| t.rendered.unwrap_or(t.version.as_str()))
        else {
            continue;
        };
        let mut rest = spec[end..].trim();
        if rest.starts_with('[') {
            rest = rest
                .split_once(']')
                .ok_or("Invalid dependency extras.")?
                .1
                .trim();
        }
        if rest.is_empty()
            || rest
                .strip_prefix('@')
                .is_some_and(|s| s.trim().starts_with("file:"))
        {
            continue;
        }
        if let Some(group) = rest.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            rest = group.trim();
        }
        let old = rest
            .strip_prefix("==")
            .or_else(|| rest.strip_prefix("~="))
            .map(str::trim)
            .filter(|s| version_token(s))
            .ok_or_else(|| format!("Cannot preserve internal dependency constraint '{value}'."))?;
        if rest.starts_with("~=") && new.contains('+') {
            return Err(format!(
                "Cannot preserve a compatible-release requirement with local version {new}."
            ));
        }
        let start = old.as_ptr() as usize - value.as_ptr() as usize;
        edit.replace(node.span(), value, start..start + old.len(), new)?;
    }
    Ok(())
}

pub(super) fn check_static(root: &DeTable) -> Result<()> {
    if let Some(fields) = root.get("project").and_then(|p| p.get_ref().get("dynamic")) {
        for field in fields
            .get_ref()
            .as_array()
            .ok_or("Expected project.dynamic to be an array.")?
            .iter()
        {
            if string(field)? == "version" {
                return Err("Cannot update a dynamic project.version.".into());
            }
        }
    }
    Ok(())
}

// The whole operand must be a version token. In particular, never strip a
// wildcard, a second comparison or an environment marker to make it fit.
pub(super) fn version_token(value: &str) -> bool {
    let v = value.strip_prefix(['v', 'V']).unwrap_or(value);
    v.starts_with(|c: char| c.is_ascii_digit())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+_!".contains(&b))
}

pub(super) fn release_dependencies(
    path: &str,
    root: &DeTable,
    include_dev: bool,
) -> Result<Vec<super::graph::Dependency>> {
    use super::graph::{Dependency, relative_manifest};
    let mut lists = Vec::new();
    if let Some(project) = root.get("project") {
        let project = table(project)?;
        lists.extend(project.get("dependencies"));
        if let Some(extras) = project.get("optional-dependencies") {
            for (group, requirements) in table(extras)? {
                if include_dev
                    || !matches!(
                        normalized(group.get_ref()).as_str(),
                        "dev" | "test" | "tests" | "testing"
                    )
                {
                    lists.push(requirements);
                }
            }
        }
    }
    if let Some(build) = root.get("build-system") {
        lists.extend(table(build)?.get("requires"));
    }
    if include_dev && let Some(groups) = root.get("dependency-groups") {
        lists.extend(table(groups)?.values());
    }
    let mut found = Vec::new();
    for list in lists {
        for node in list
            .get_ref()
            .as_array()
            .ok_or("Expected an array of Python requirements.")?
        {
            // Dependency-group includes refer to another group collected above.
            if node.get_ref().get("include-group").is_some() {
                continue;
            }
            let spec = string(node)?.split(';').next().unwrap().trim();
            let name = spec
                .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
                .next()
                .unwrap();
            if let Some((_, url)) = spec.split_once('@') {
                if let Some(dir) = url.trim().strip_prefix("file:")
                    && let Some(path) = relative_manifest(path, dir, "pyproject.toml")
                {
                    found.push(Dependency::Manifest(path));
                }
            } else {
                found.push(Dependency::Name(normalized(name)));
            }
        }
    }
    Ok(found)
}
