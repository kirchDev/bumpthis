//! Inspect the same version literals that the release updaters edit.
use super::{Document, Editor, cargo, graph, invalid, markers};
use crate::{Component, Config, file_text, manifest_files};
use bumpthis_core::{Diagnostic, Location, ReleaseVersion, StableVersion};
use bumpthis_git::{Release, manifest_sources};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
};

/// Committed release preparation reads its target tree. Doctor previews tracked
/// files in the working copy, including local edits.
pub fn version_drift(
    root: &Path,
    head: &str,
    working: bool,
    config: &Config,
    component: Option<&Component>,
    release: &Release,
) -> Result<Vec<Diagnostic>, Diagnostic> {
    let dir = component.map_or(Path::new("."), |c| c.path.as_path());
    let native = graph::manifest_paths(dir);
    let mut paths: BTreeSet<_> = native.iter().cloned().collect();
    let mut findings = Vec::new();
    let mut configured = markers::configured_files(config, root, head)?;
    for (path, selectors) in &mut configured {
        if config.version_drift_exclude.contains(path) {
            continue;
        }
        let file = Path::new(path);
        if !file
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err(invalid(
                path,
                "Expected a repository-relative version file.",
            ));
        }
        let inferred = inferred_owner(config, file);
        if inferred.is_none()
            && component.is_some()
            && selectors.iter().any(|s| s.component.is_none())
        {
            findings.push(
                Diagnostic::new(
                    "config.invalid_setting",
                    format!("No component owns configured version file '{path}'."),
                    "Set the entry's component or move the file under its component root.",
                )
                .at(Location::File(path.clone())),
            );
        }
        selectors
            .retain(|s| s.component.as_deref().or(inferred) == component.map(|c| c.name.as_str()));
        if !selectors.is_empty() {
            paths.insert(path.clone());
        }
    }
    configured.retain(|_, selectors| !selectors.is_empty());
    paths.retain(|p| !config.version_drift_exclude.contains(p));
    let committed = manifest_files(root, Some(head), &paths)?;
    let released = manifest_files(
        root,
        Some(&release.commit),
        &native
            .iter()
            .filter(|p| paths.contains(*p))
            .cloned()
            .collect(),
    )?;
    paths.retain(|p| {
        configured.contains_key(p) || committed.contains_key(p) || released.contains_key(p)
    });
    let checkout;
    let files = if working {
        checkout = manifest_files(root, None, &paths)?;
        &checkout
    } else {
        &committed
    };
    let mut differences = BTreeMap::<String, BTreeMap<usize, Difference>>::new();
    for path in paths {
        let Some(file) = files.get(&path) else {
            findings.push(invalid(&path, "Missing version file."));
            continue;
        };
        let source = match file_text(&path, file) {
            Ok(source) => source,
            Err(error) => {
                findings.push(error);
                continue;
            }
        };
        if native.contains(&path) {
            match native_difference(
                root,
                head,
                working,
                &path,
                source,
                released.get(&path),
                &release.version,
            ) {
                Ok(Some((literal_path, difference))) => {
                    differences
                        .entry(literal_path)
                        .or_default()
                        .insert(difference.start(), difference);
                }
                Ok(None) => (),
                Err(error) => findings.push(error),
            }
        }
        if let Some(selectors) = configured.get(&path) {
            if let [file] = selectors.as_slice()
                && file.updater == crate::Updater::Plugin
            {
                let found =
                    super::plugin::Assigned::new(root, (!working).then_some(head), config, file)
                        .and_then(|plugin| plugin.read(source));
                match found {
                    Ok(found) if found != release.version.as_str() => {
                        differences.entry(path.clone()).or_default().insert(
                            0,
                            Difference {
                                field: "version".into(),
                                found,
                                expected: release.version.to_string(),
                                span: None,
                            },
                        );
                    }
                    Ok(_) => (),
                    Err(error) => findings.push(error),
                }
                continue;
            }
            let mut rendered = Vec::new();
            let component_name = component.map_or(".", |c| c.name.as_str());
            for file in selectors {
                let target =
                    crate::version_targets::file_target(file.updater, &path).and_then(|target| {
                        crate::version_targets::render_one(
                            config,
                            component_name,
                            target,
                            &release.version.clone().into(),
                        )
                    });
                if let Some(blocker) = target.as_ref().and_then(|t| t.blocker.clone()) {
                    findings.push(blocker);
                    continue;
                }
                let version = target
                    .and_then(|t| t.version)
                    .unwrap_or_else(|| release.version.to_string());
                rendered.push((file, version));
            }
            match markers::configured_replacements(
                root,
                &release.commit,
                &path,
                source,
                rendered
                    .iter()
                    .map(|(file, value)| (*file, value.as_str(), false)),
                None,
                Some(config),
            ) {
                Ok(changes) => {
                    for (selector, span, expected) in changes {
                        let prefix = &source[..span.start];
                        let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
                        let column = prefix.rsplit('\n').next().unwrap().chars().count() + 1;
                        let field = selector
                            .key
                            .clone()
                            .unwrap_or_else(|| format!("value at line {line}, column {column}"));
                        differences
                            .entry(path.clone())
                            .or_default()
                            .entry(span.start)
                            .or_insert_with(|| Difference::literal(field, source, span, expected));
                    }
                }
                Err(error) => findings.push(error),
            }
        }
    }
    for (path, fields) in differences {
        let command = if fields.len() == 1
            && (!working || !bumpthis_git::has_edit_conflict(root, |p| p == path)?)
        {
            repair_command(
                root,
                head,
                &path,
                component,
                &release.version,
                fields.first_key_value().unwrap().1,
            )
        } else {
            None
        };
        for difference in fields.into_values() {
            let Difference {
                field,
                found,
                expected,
                ..
            } = difference;
            findings.push(
                Diagnostic::new(
                    "doctor.version_file_drift",
                    format!(
                        "{path} ({field}) contains {found}, expected {expected} from tag {}.",
                        release.tag
                    ),
                    command.as_ref().map_or_else(
                        || format!("Set {field} in {path} to {expected}."),
                        |cmd| {
                            format!("Run `{cmd}` from the repository root with a clean checkout.")
                        },
                    ),
                )
                .at(Location::File(path.clone())),
            );
        }
    }
    Ok(findings)
}

pub(crate) fn inferred_owner<'a>(config: &'a Config, file: &Path) -> Option<&'a str> {
    inferred_owner_with(config, file, |_| true)
}

pub(crate) fn inferred_owner_with<'a>(
    config: &'a Config,
    file: &Path,
    qualified: impl Fn(&Component) -> bool,
) -> Option<&'a str> {
    let mut matches = config
        .components
        .values()
        .filter(|c| c.path == Path::new(".") || file.starts_with(&c.path))
        .map(|c| {
            (
                c.path
                    .components()
                    .filter(|part| *part != std::path::Component::CurDir)
                    .count(),
                c,
            )
        });
    if let Some((depth, first)) = matches.next() {
        let (mut depth, mut owner, mut ambiguous) =
            (depth, qualified(first).then_some(first), false);
        for (next_depth, next) in matches {
            match next_depth.cmp(&depth) {
                std::cmp::Ordering::Greater => {
                    depth = next_depth;
                    owner = qualified(next).then_some(next);
                    ambiguous = false;
                }
                std::cmp::Ordering::Equal if qualified(next) => {
                    ambiguous |= owner.is_some();
                    owner = Some(next);
                }
                std::cmp::Ordering::Equal => {}
                std::cmp::Ordering::Less => {}
            }
        }
        owner.filter(|_| !ambiguous).map(|c| c.name.as_str())
    } else {
        config
            .components
            .first_key_value()
            .filter(|_| config.components.len() == 1)
            .map(|(name, _)| name.as_str())
    }
}

struct Difference {
    field: String,
    found: String,
    expected: String,
    span: Option<Range<usize>>,
}

impl Difference {
    fn start(&self) -> usize {
        self.span.as_ref().map_or(usize::MAX, |r| r.start)
    }

    fn literal(field: String, source: &str, span: Range<usize>, expected: String) -> Self {
        Self {
            field,
            found: source[span.clone()].to_owned(),
            expected,
            span: Some(span),
        }
    }
}

fn native_difference(
    root: &Path,
    head: &str,
    working: bool,
    path: &str,
    source: &str,
    released: Option<&bumpthis_git::RootFile>,
    expected: &StableVersion,
) -> Result<Option<(String, Difference)>, Diagnostic> {
    let name = path.rsplit('/').next().unwrap();
    let parse = |text| Document::parse(name, text).map_err(|why| invalid(path, why));
    let doc = parse(source)?;
    let (field, present) = doc.version_field();
    if !present {
        if let Some(file) = released {
            let previous = parse(file_text(path, file)?)?;
            if previous.version_field().1
                && previous.name().map_err(|why| invalid(path, why))?.is_some()
            {
                return Ok(Some((
                    path.into(),
                    Difference {
                        field: field.into(),
                        found: "no version".into(),
                        expected: expected.to_string(),
                        span: None,
                    },
                )));
            }
        }
        return Ok(None);
    }
    if doc.name().map_err(|why| invalid(path, why))?.is_none() {
        return Ok(None);
    }
    if let Document::Cargo(table) = &doc
        && cargo::inherits(table)
    {
        return inherited_difference(root, head, working, path, expected);
    }
    let mut edit = Editor {
        source,
        replacements: vec![],
    };
    doc.edit(
        path,
        &mut edit,
        Some(&ReleaseVersion::from(expected.clone())),
        &Default::default(),
        None,
        None,
    )
    .map_err(|why| invalid(path, why))?;
    Ok(edit.replacements.pop().map(|(range, value)| {
        (
            path.into(),
            Difference::literal(field.into(), source, range, value),
        )
    }))
}

/// Check the command's committed selectors and planned edit before offering it.
fn repair_command(
    root: &Path,
    head: &str,
    path: &str,
    component: Option<&Component>,
    version: &StableVersion,
    difference: &Difference,
) -> Option<String> {
    let span = difference.span.clone()?;
    let committed = markers::version_files_for_component_at_revision(root, head, None).ok()?;
    let targets = BTreeMap::from([(path.to_owned(), version.clone())]);
    let mut command = "bumpthis update-versions".to_owned();
    let (sources, edits) = if committed.contains_key(path) {
        let selected = if let Some(c) = component {
            command.push_str(&format!(" --component {}", argument(&c.name)));
            markers::version_files_for_component_at_revision(root, head, Some(&c.name)).ok()?
        } else {
            committed
        };
        let mut sources = BTreeMap::new();
        let mut edits = BTreeMap::new();
        markers::plan_version_files(root, head, &targets, &selected, &mut sources, &mut edits)
            .ok()?;
        (sources, edits)
    } else {
        let sources = manifest_sources(root, head, &[path.rsplit('/').next()?].into()).ok()?;
        let edits = super::plan(&sources, &targets, &[]).ok()?;
        (sources, edits)
    };
    let mut repaired = sources.get(path)?.clone();
    if repaired.get(span.clone())? != difference.found {
        return None;
    }
    repaired.replace_range(span, &difference.expected);
    (edits.get(path)? == &repaired)
        .then(|| format!("{command} -- {}", argument(&format!("{path}={version}"))))
}

fn argument(value: &str) -> String {
    if value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"./_-=+".contains(&b))
    {
        value.into()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn inherited_difference(
    root: &Path,
    head: &str,
    working: bool,
    path: &str,
    expected: &StableVersion,
) -> Result<Option<(String, Difference)>, Diagnostic> {
    let sources = manifest_sources(root, head, &["Cargo.toml"].into())?;
    let files = manifest_files(
        root,
        (!working).then_some(head),
        &sources.into_keys().collect(),
    )?;
    let mut tables = Vec::new();
    for (name, file) in &files {
        if let Document::Cargo(t) = Document::parse("Cargo.toml", file_text(name, file)?)
            .map_err(|why| invalid(name, why))?
        {
            tables.push((name.as_str(), t));
        }
    }
    let manifests: cargo::Workspaces = tables.iter().map(|(name, table)| (*name, table)).collect();
    let owner =
        cargo::owner(path, manifests[path], &manifests).map_err(|why| invalid(path, why))?;
    let workspace = super::table(manifests[owner.as_str()].get("workspace").unwrap())
        .map_err(|why| invalid(&owner, why))?;
    let source = file_text(&owner, &files[&owner])?;
    let mut edit = Editor {
        source,
        replacements: vec![],
    };
    super::toml_version(&mut edit, workspace, "package", expected.as_str())
        .map_err(|why| invalid(&owner, why))?;
    Ok(edit.replacements.pop().map(|(span, value)| {
        (
            owner,
            Difference::literal("workspace.package.version".into(), source, span, value),
        )
    }))
}
