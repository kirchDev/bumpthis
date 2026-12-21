use super::{Editor, ReleaseVersion, Result, Versions, literal_requirement_version};
use js_semver::{Range, Version};
use serde::{
    Deserialize, Deserializer,
    de::{Error as _, MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Package<'a> {
    pub name: Option<String>,
    #[serde(borrow)]
    pub(super) version: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "dependencies")]
    dependencies: BTreeMap<String, &'a RawValue>,
    #[serde(default, borrow, deserialize_with = "dependencies")]
    dev_dependencies: BTreeMap<String, &'a RawValue>,
    #[serde(default, borrow, deserialize_with = "dependencies")]
    peer_dependencies: BTreeMap<String, &'a RawValue>,
    #[serde(default, borrow, deserialize_with = "dependencies")]
    optional_dependencies: BTreeMap<String, &'a RawValue>,
}

// Reject ambiguous dependency declarations instead of letting the last key win.
pub(super) fn dependencies<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<BTreeMap<String, &'de RawValue>, D::Error> {
    struct Dependencies;
    impl<'de> Visitor<'de> for Dependencies {
        type Value = BTreeMap<String, &'de RawValue>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a dependency object")
        }
        fn visit_map<A: MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut deps = BTreeMap::new();
            while let Some((name, raw)) = map.next_entry::<String, &RawValue>()? {
                if deps.contains_key(&name) {
                    return Err(A::Error::custom(format!("duplicate dependency '{name}'")));
                }
                deps.insert(name, raw);
            }
            Ok(deps)
        }
    }
    input.deserialize_map(Dependencies)
}

fn text(raw: &RawValue, source: &str) -> Result<(std::ops::Range<usize>, String)> {
    let raw = raw.get();
    // RawValue borrows its complete token directly from the input.
    let start = raw.as_ptr() as usize - source.as_ptr() as usize;
    let value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    Ok((start..start + raw.len(), value))
}

impl Package<'_> {
    pub(super) fn release_dependencies(
        &self,
        path: &str,
        include_dev: bool,
    ) -> Result<Vec<super::graph::Dependency>> {
        use super::graph::{Dependency, relative_manifest};
        let mut found = Vec::new();
        for group in [
            Some(&self.dependencies),
            Some(&self.optional_dependencies),
            Some(&self.peer_dependencies),
            include_dev.then_some(&self.dev_dependencies),
        ]
        .into_iter()
        .flatten()
        {
            for (key, raw) in group {
                let spec: String = serde_json::from_str(raw.get()).map_err(|e| e.to_string())?;
                let workspace_spec = spec.strip_prefix("workspace:").unwrap_or(&spec);
                let local = spec
                    .strip_prefix("file:")
                    .or_else(|| spec.strip_prefix("link:"))
                    .or_else(|| {
                        (workspace_spec.starts_with("./") || workspace_spec.starts_with("../"))
                            .then_some(workspace_spec)
                    });
                if let Some(dir) = local {
                    if let Some(target) = relative_manifest(path, dir, "package.json") {
                        found.push(Dependency::Manifest(target));
                    }
                } else if let Some(alias) = spec
                    .strip_prefix("npm:")
                    .or_else(|| spec.strip_prefix("workspace:"))
                {
                    let name = alias
                        .rsplit_once('@')
                        .filter(|(name, _)| !name.is_empty())
                        .map_or_else(
                            || if spec.starts_with("npm:") { alias } else { key },
                            |(name, _)| name,
                        );
                    found.push(Dependency::Name(name.into()));
                } else if !spec.contains([':', '/']) {
                    found.push(Dependency::Name(key.clone()));
                }
            }
        }
        Ok(found)
    }

    pub(super) fn edit(
        &self,
        path: &str,
        edit: &mut Editor,
        new: Option<&ReleaseVersion>,
        versions: Option<&Versions>,
    ) -> Result<()> {
        if let Some(new) = new {
            let (span, old) = text(
                self.version.ok_or("Missing literal package version.")?,
                edit.source,
            )?;
            if !super::semver(&old) {
                return Err(format!(
                    "Expected a literal package version, found '{old}'."
                ));
            }
            edit.replace(span, &old, 0..old.len(), new.as_str())?;
        }
        let Some(versions) = versions else {
            return Ok(());
        };
        let preview = versions
            .values()
            .any(|target| target.version.preview_channel().is_some());
        for (group, development_only) in [
            (&self.dependencies, false),
            (&self.dev_dependencies, true),
            (&self.peer_dependencies, false),
            (&self.optional_dependencies, false),
        ] {
            for (key, raw) in group {
                let (span, value) = text(raw, edit.source)?;
                let workspace = value.strip_prefix("workspace:");
                let alias = workspace
                    .or_else(|| value.strip_prefix("npm:"))
                    .and_then(|s| s.rsplit_once('@'))
                    .filter(|(name, _)| !name.is_empty());
                let (name, spec) = alias.unwrap_or((key.as_str(), workspace.unwrap_or(&value)));
                if preview {
                    let local = value
                        .strip_prefix("file:")
                        .or_else(|| value.strip_prefix("link:"))
                        .or_else(|| {
                            (spec.starts_with("./") || spec.starts_with("../")).then_some(spec)
                        });
                    let target = if let Some(dir) = local {
                        let manifest = super::graph::relative_manifest(path, dir, "package.json");
                        versions
                            .iter()
                            .find(|(_, v)| Some(v.path) == manifest.as_deref())
                    } else if spec.contains([':', '/']) {
                        None
                    } else {
                        versions.get_key_value(name)
                    };
                    if let Some((package, target)) = target {
                        if target.version.preview_channel().is_none()
                            && workspace.is_none()
                            && local.is_none()
                        {
                            continue;
                        }
                        let pinned = if package == key {
                            target.version.to_string()
                        } else {
                            format!("npm:{package}@{}", target.version)
                        };
                        edit.replace(span, &value, 0..value.len(), &pinned)?;
                    } else if new.is_some() && workspace.is_some() && !development_only {
                        return Err(format!(
                            "No release version for workspace dependency '{key}'."
                        ));
                    }
                    continue;
                }
                let Some(version) = versions.get(name) else {
                    continue;
                };
                if value.starts_with("file:")
                    || value.starts_with("link:")
                    || (workspace.is_some()
                        && (matches!(spec, "^" | "~")
                            || spec.starts_with("./")
                            || spec.starts_with("../")))
                {
                    continue;
                }
                if spec == "*" {
                    continue;
                }
                let new = version.version;
                if let Some(old) = literal_requirement_version(spec) {
                    edit.replace(
                        span,
                        &value,
                        value.len() - old.len()..value.len(),
                        new.as_str(),
                    )?;
                } else {
                    self.check_range(key, &value, spec, new)?;
                }
            }
        }
        Ok(())
    }

    fn check_range(
        &self,
        dependency: &str,
        value: &str,
        spec: &str,
        new: &ReleaseVersion,
    ) -> Result<()> {
        let reason = match Range::parse(spec) {
            Ok(range) => {
                if Version::parse(new.as_str()).is_ok_and(|version| range.satisfies(&version)) {
                    return Ok(());
                }
                "does not satisfy"
            }
            Err(_) => "cannot be checked against invalid",
        };
        let package = self
            .name
            .as_ref()
            .map_or_else(String::new, |name| format!(" in package '{name}'"));
        Err(format!(
            "Version '{new}' {reason} internal dependency constraint '{value}' for '{dependency}'{package}."
        ))
    }
}
