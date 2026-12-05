use super::{Editor, Sources, Targets};
use crate::version_files::{DeTable, Result, cargo, string, table};
use bumpthis_core::Diagnostic;
use std::collections::{BTreeMap, BTreeSet};

fn field<'a>(package: &'a DeTable, key: &str) -> Result<&'a str> {
    string(package.get(key).ok_or_else(|| format!("Missing {key}."))?)
}

#[derive(Default)]
pub(super) struct Plan {
    pub releases: BTreeMap<String, (String, String, String)>,
    // Each consumer lock also records transitive local path dependencies.
    pub affected: BTreeMap<String, BTreeSet<String>>,
}

pub(super) fn plan(
    sources: &Sources,
    targets: &Targets<impl AsRef<str>>,
) -> std::result::Result<Plan, Diagnostic> {
    let docs = sources
        .iter()
        .filter(|(p, _)| p.rsplit('/').next() == Some("Cargo.toml"))
        .map(|(p, s)| {
            Ok((
                p.as_str(),
                DeTable::parse(s)
                    .map_err(|e| crate::version_files::invalid(p, e.to_string()))?
                    .into_inner(),
            ))
        })
        .collect::<std::result::Result<BTreeMap<_, _>, Diagnostic>>()?;
    let roots = docs.iter().map(|(&k, v)| (k, v)).collect();
    let mut plan = Plan::default();
    for (&path, doc) in &docs {
        let Some(new) = targets.get(path) else {
            continue;
        };
        let metadata = || -> Result<_> {
            let pkg = table(doc.get("package").ok_or("Missing package.")?)?;
            let name = field(pkg, "name")?;
            let old = if cargo::inherits(doc) {
                let owner = cargo::owner(path, doc, &roots)?;
                let workspace = table(&docs[owner.as_str()]["workspace"])?;
                field(
                    table(
                        workspace
                            .get("package")
                            .ok_or("Missing workspace.package.")?,
                    )?,
                    "version",
                )?
            } else {
                field(pkg, "version")?
            };
            Ok((name.to_owned(), old.to_owned(), new.as_ref().to_owned()))
        };
        plan.releases.insert(
            path.to_owned(),
            metadata().map_err(|e| crate::version_files::invalid(path, e))?,
        );
    }
    let mut consumers = BTreeMap::<String, Vec<&str>>::new();
    for (&path, doc) in &docs {
        let mut local_edges = || -> Result<()> {
            for group in cargo::dependency_groups(doc)? {
                for (key, spec) in group {
                    let Some(mut detail) = spec.get_ref().as_table() else {
                        continue;
                    };
                    let mut base = path.to_owned();
                    if detail.get("workspace").and_then(|v| v.get_ref().as_bool()) == Some(true) {
                        base = cargo::owner(path, doc, &roots)?;
                        let Some(inherited) = docs[base.as_str()]
                            .get("workspace")
                            .and_then(|w| w.get_ref().get("dependencies"))
                            .and_then(|d| d.get_ref().get(key.get_ref().as_ref()))
                            .and_then(|v| v.get_ref().as_table())
                        else {
                            continue;
                        };
                        detail = inherited;
                    }
                    if let Some(relative) = detail.get("path")
                        && let Some(dep) = cargo::relative_manifest(&base, string(relative)?)
                    {
                        consumers.entry(dep).or_default().push(path);
                    }
                }
            }
            if doc
                .get("package")
                .and_then(|p| p.get_ref().get("workspace"))
                .is_some()
            {
                let owner = cargo::owner(path, doc, &roots)?;
                if let Some((&owner, _)) = docs.get_key_value(owner.as_str()) {
                    consumers.entry(path.to_owned()).or_default().push(owner);
                }
            }
            Ok(())
        };
        local_edges().map_err(|e| crate::version_files::invalid(path, e))?;
    }
    for target in plan.releases.keys() {
        let mut pending = vec![target.as_str()];
        while let Some(path) = pending.pop() {
            if plan
                .affected
                .entry(path.to_owned())
                .or_default()
                .insert(target.clone())
                && let Some(next) = consumers.get(path)
            {
                pending.extend(next);
            }
        }
    }
    Ok(plan)
}

pub(super) fn update(
    edit: &mut Editor,
    format: &mut String,
    manifests: &[&str],
    releases: &BTreeMap<String, (String, String, String)>,
) -> Result<()> {
    let lock = DeTable::parse(edit.source)
        .map_err(|e| e.to_string())?
        .into_inner();
    let version = lock
        .get("version")
        .and_then(|v| v.get_ref().as_integer())
        .ok_or("Missing format version.")?;
    *format = version.to_string();
    if format != "4" {
        return Err("Expected Cargo.lock v4.".into());
    }
    let packages = lock
        .get("package")
        .and_then(|v| v.get_ref().as_array())
        .ok_or("Missing package array.")?;
    let packages = packages.iter().map(table).collect::<Result<Vec<_>>>()?;
    let mut changes = BTreeMap::new();
    for &path in manifests {
        let Some((name, old, new)) = releases.get(path) else {
            continue;
        };
        let (name, old, new) = (name.as_str(), old.as_str(), new.as_str());
        let locals: Vec<_> = packages
            .iter()
            .filter(|p| !p.contains_key("source") && field(p, "name") == Ok(name))
            .collect();
        let [local] = locals.as_slice() else {
            return Err(format!("Expected one local package {name}."));
        };
        if field(local, "version")? != old {
            return Err(format!("Stale version for {name}, expected {old}."));
        }
        edit.replace(local["version"].span(), old, 0..old.len(), new)?;
        changes.insert(name, (old, new));
    }
    let mut identities = BTreeMap::<_, Vec<_>>::new();
    for pkg in &packages {
        let name = field(pkg, "name")?;
        let source = pkg.get("source").map(string).transpose()?;
        identities
            .entry(name)
            .or_default()
            .push((field(pkg, "version")?, source));
    }
    for pkg in &packages {
        let Some(edges) = pkg.get("dependencies") else {
            continue;
        };
        for edge in edges
            .get_ref()
            .as_array()
            .ok_or("Invalid Cargo dependencies.")?
        {
            let value = string(edge)?;
            let mut parts = value.splitn(3, ' ');
            let name = parts.next().unwrap();
            let Some(&(old, new)) = changes.get(name) else {
                continue;
            };
            let version = parts.next();
            let origin = parts.next();
            let candidates: Vec<_> = identities[name]
                .iter()
                .filter(|(v, s)| {
                    version.is_none_or(|wanted| wanted == *v)
                        && origin.is_none_or(|wanted| {
                            s.is_some_and(|source| {
                                wanted
                                    .strip_prefix('(')
                                    .and_then(|s| s.strip_suffix(')'))
                                    .is_some_and(|v| {
                                        v == source
                                            || source
                                                .split_once('#')
                                                .is_some_and(|(base, _)| base == v)
                                    })
                            })
                        })
                })
                .collect();
            // The local path identity has no source qualifier, even when a
            // registry package has the same name and version.
            let (_, source) = match candidates.as_slice() {
                [id] => **id,
                _ if version == Some(old) && origin.is_none() => (old, None),
                _ => return Err(format!("Unresolved or ambiguous dependency {value}.")),
            };
            if version.is_some() && source.is_none() {
                edit.replace(edge.span(), value, name.len() + 1..value.len(), new)?;
            } else if let Some(source) = source
                && version == Some(new)
                && origin.is_none()
                && new != old
            {
                edit.replace(
                    edge.span(),
                    value,
                    0..value.len(),
                    &format!("{value} ({source})"),
                )?;
            }
        }
    }
    Ok(())
}
