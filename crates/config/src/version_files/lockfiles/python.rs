use super::{
    Editor,
    local::{self, Release, Releases},
};
use crate::version_files::{DeTable, DeValue, Result, Spanned, python::normalized, string, table};

use std::collections::BTreeMap;

fn field<'a>(t: &'a DeTable, key: &str) -> Option<&'a str> {
    t.get(key)?.get_ref().as_str()
}

fn directory<'a>(source: &'a DeTable) -> Option<&'a str> {
    ["editable", "virtual", "directory"]
        .iter()
        .find_map(|k| field(source, k))
        .or_else(|| {
            (field(source, "type") == Some("directory"))
                .then(|| field(source, "url"))
                .flatten()
        })
}

fn change(
    edit: &mut Editor,
    token: &Spanned<DeValue>,
    release: &Release,
    constraint: bool,
) -> Result<()> {
    let value = string(token)?;
    let old = if constraint {
        value.trim_start_matches(['=', '~', '^'])
    } else {
        value
    };
    if old != release.old {
        return Err(format!("Stale local version for {}: {value}", release.name));
    }
    edit.replace(
        token.span(),
        value,
        value.len() - old.len()..value.len(),
        &release.new,
    )
}

// uv groups dependency references under arrays (dependencies, extras and dev groups).
fn uv_edges(
    edit: &mut Editor,
    node: &Spanned<DeValue>,
    lock: &str,
    releases: &Releases,
    unique: &BTreeMap<String, Option<&Release>>,
) -> Result<()> {
    if let Some(array) = node.get_ref().as_array() {
        for item in array {
            uv_edges(edit, item, lock, releases, unique)?;
        }
    } else if let Some(t) = node.get_ref().as_table() {
        if let Some(name) = field(t, "name") {
            let source = t.get("source").map(table).transpose()?.unwrap_or(t);
            let r = if let Some(dir) = directory(source) {
                local::resolve(releases, lock, dir, "pyproject.toml")
            } else if ["source", "registry", "url", "git", "index", "path"]
                .iter()
                .any(|k| t.contains_key(*k))
            {
                None
            } else {
                unique.get(&normalized(name)).copied().flatten()
            };
            if let Some(r) = r {
                if normalized(name) != r.name {
                    return Err(format!("Unexpected local dependency {name}."));
                }
                if let Some(v) = t.get("version") {
                    change(edit, v, r, false)?;
                }
                if let Some(v) = t.get("specifier") {
                    change(edit, v, r, true)?;
                }
            }
        } else {
            for child in t.values() {
                uv_edges(edit, child, lock, releases, unique)?;
            }
        }
    }
    Ok(())
}

pub(super) fn update(
    edit: &mut Editor,
    lock: &str,
    format: &mut String,
    releases: &Releases,
    manifests: &[&str],
    owner: Option<(&str, &str)>,
) -> Result<()> {
    let doc = DeTable::parse(edit.source)
        .map_err(|e| e.to_string())?
        .into_inner();
    let uv = lock.ends_with("uv.lock");
    *format = if uv {
        doc.get("version")
            .and_then(|v| v.get_ref().as_integer())
            .ok_or("Missing uv lock version.")?
            .to_string()
    } else {
        field(
            table(doc.get("metadata").ok_or("Missing Poetry metadata.")?)?,
            "lock-version",
        )
        .ok_or("Missing Poetry lock-version.")?
        .into()
    };
    if !(if uv {
        format == "1"
    } else {
        matches!(format.as_str(), "1.1" | "2.0" | "2.1")
    }) {
        return Err("Unsupported lockfile.".into());
    }
    if !uv && let Some((before, after)) = owner {
        let old = super::hashes::poetry(before)?;
        let new = super::hashes::poetry(after)?;
        if old != new {
            let token = table(&doc["metadata"])?
                .get("content-hash")
                .ok_or("Missing Poetry content-hash.")?;
            if string(token)? != old {
                return Err("Stale Poetry content-hash.".into());
            }
            edit.replace(token.span(), &old, 0..old.len(), &new)?;
        }
    }
    let packages = doc
        .get("package")
        .and_then(|v| v.get_ref().as_array())
        .ok_or("Missing package array.")?;
    let mut unique = BTreeMap::new();
    for entry in packages {
        let pkg = table(entry)?;
        let name = normalized(field(pkg, "name").ok_or("Missing package name.")?);
        let release = pkg
            .get("source")
            .map(table)
            .transpose()?
            .and_then(directory)
            .and_then(|dir| local::resolve(releases, lock, dir, "pyproject.toml"));
        unique
            .entry(name)
            .and_modify(|r| *r = None)
            .or_insert(release);
    }
    let mut matched = std::collections::BTreeSet::new();
    for entry in packages {
        let pkg = table(entry)?;
        let Some(dir) = pkg
            .get("source")
            .map(table)
            .transpose()?
            .and_then(directory)
        else {
            continue;
        };
        if let Some(r) = local::resolve(releases, lock, dir, "pyproject.toml") {
            if field(pkg, "name").map(normalized).as_ref() != Some(&r.name) {
                return Err(format!("Unexpected package at {dir}."));
            }
            change(
                edit,
                pkg.get("version").ok_or("Missing package version.")?,
                r,
                false,
            )?;
            matched.insert(&r.name);
        }
        if uv {
            for k in [
                "dependencies",
                "optional-dependencies",
                "dev-dependencies",
                "metadata",
            ] {
                if let Some(v) = pkg.get(k) {
                    uv_edges(edit, v, lock, releases, &unique)?;
                }
            }
        } else if let Some(deps) = pkg.get("dependencies") {
            for (key, node) in table(deps)? {
                let node = node.get_ref().get("version").unwrap_or(node);
                if let Some(Some(r)) = unique.get(&normalized(key.get_ref()))
                    && let Some(spec) = node.get_ref().as_str()
                    && spec.trim_start_matches(['^', '~', '=']) == r.old
                {
                    change(edit, node, r, true)?;
                }
            }
        }
    }
    if uv
        && manifests
            .iter()
            .filter_map(|path| releases.get(*path))
            .any(|r| !matched.contains(&r.name))
    {
        return Err("Missing local uv package.".into());
    }
    Ok(())
}

pub(super) fn directories(source: &str) -> Vec<String> {
    let Ok(doc) = DeTable::parse(source) else {
        return vec![];
    };
    doc.get_ref()
        .get("package")
        .and_then(|v| v.get_ref().as_array())
        .into_iter()
        .flatten()
        .filter_map(|p| {
            p.get_ref()
                .get("source")?
                .get_ref()
                .as_table()
                .and_then(directory)
                .map(str::to_owned)
        })
        .collect()
}
