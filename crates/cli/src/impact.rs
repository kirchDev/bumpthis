use bumpthis_config::Config;
use bumpthis_core::{
    Bump, ChangeImpact, Diagnostic, ReleaseContext, StableVersion, pending_releases,
};
use bumpthis_git::{ComponentHistory, ProposedChange, ReleaseState, TagFormat, VersionLine};
use bumpthis_mcp::ImpactRequest;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, PathBuf},
};

use crate::{
    lint, output,
    prediction::{Prediction, linked, predict_version},
    repository::{RepositoryArgs, component_history, report_import, version_scheme},
};

pub fn document(request: ImpactRequest) -> Result<Value, Value> {
    preview(
        &request.repository.into(),
        &request.message,
        request.paths.as_deref(),
    )
    .map(|rows| output::success_document("impact", json!({ "components": rows })))
    .map_err(|error| output::failure_document("impact", &error))
}

#[derive(clap::Args)]
pub struct Args {
    /// Base checkout to inspect.
    #[arg(long, default_value = ".")]
    path: PathBuf,
    #[command(flatten)]
    maintenance: crate::repository::LineArgs,
}

#[derive(serde::Deserialize)]
struct Proposal {
    message: String,
    paths: Vec<PathBuf>,
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    let proposal: Proposal = serde_json::from_reader(std::io::stdin().lock()).map_err(|error| {
        Diagnostic::new(
            "impact.invalid_proposal",
            error.to_string(),
            "Provide a JSON object with a message string and an array of changed paths on stdin.",
        )
    })?;
    let repository = RepositoryArgs {
        path: args.path,
        component: None,
        config_source: None,
        maintenance: args.maintenance,
    };
    let rows = preview(&repository, &proposal.message, Some(&proposal.paths))?;
    if json {
        output::success("impact", json!({ "components": rows }));
    } else if rows.is_empty() {
        println!("No configured component is affected.");
    } else {
        for row in rows {
            let version = row
                .after_next_version
                .as_deref()
                .unwrap_or("no pending release");
            println!("{}: {version} (proposed bump: {})", row.name, row.bump);
            for target in &row.version_targets {
                println!("{}", target.summary());
            }
        }
    }
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ComponentImpact {
    pub name: String,
    before_next_version: Option<String>,
    pub after_next_version: Option<String>,
    pub bump: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub version_targets: Vec<bumpthis_core::TargetVersion>,
}

struct Forecast {
    touched: bool,
    baseline: Option<StableVersion>,
    impact: ChangeImpact,
    patch: Option<StableVersion>,
    forced_before: bool,
    forced_after: bool,
}

struct ComponentProposal<'a> {
    name: &'a str,
    state: ReleaseState,
    change: Option<ProposedChange<'a>>,
}

pub(crate) fn preview(
    args: &RepositoryArgs,
    message: &str,
    paths: Option<&[PathBuf]>,
) -> Result<Vec<ComponentImpact>, Diagnostic> {
    let preview = bumpthis_config::load_preview_from(&args.path, args.config_source.as_deref())?;
    let rows = preview_changes(
        args,
        &preview.config,
        message,
        paths,
        &ChangeFileUpdates::new(),
        true,
    )?;
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    Ok(rows)
}

pub type ChangeFileUpdates = BTreeMap<String, Option<Vec<u8>>>;

pub(crate) fn preview_changes(
    args: &RepositoryArgs,
    config: &Config,
    message: &str,
    paths: Option<&[PathBuf]>,
    updates: &ChangeFileUpdates,
    lint_title: bool,
) -> Result<Vec<ComponentImpact>, Diagnostic> {
    if lint_title {
        let (_, warning) = lint::checked_message(config, message)?;
        lint::apply_type_policy(warning, config.lint_type_policy)?;
    }
    let line = args.maintenance.resolve(&args.path, config)?;
    let mut forecasts = BTreeMap::new();
    let mut before = BTreeSet::new();
    let mut after = BTreeSet::new();
    let mut proposal = BTreeSet::new();
    let mut history = component_history(&args.path, config)?;
    let is_correction = bumpthis_core::overrides::trailer(message, "Bumpthis-Corrects").is_some();
    let path_owners = history.affected_roots(paths.unwrap_or_default());
    let files = crate::prediction::change_files(
        &args.path,
        config,
        bumpthis_git::head_commit(&args.path)?.as_deref(),
    )?;
    let mut projected_files = files.clone();
    let mut change_components = BTreeSet::new();
    for (path, bytes) in updates {
        let prior = projected_files
            .files
            .iter()
            .position(|f| &f.path == path)
            .map(|i| projected_files.files.remove(i));
        if let Some(prior) = &prior {
            change_components.extend(prior.components.keys().cloned());
        }
        if let Some(bytes) = bytes {
            let mut file = bumpthis_config::changesets::ChangeFile::parse(path, bytes, config)?;
            if let Some(prior) = &prior {
                file.inherit(&[prior], None, "");
            }
            change_components.extend(file.components.keys().cloned());
            projected_files.files.push(file);
        }
    }
    let proposals = affected_history(
        args,
        config,
        &mut history,
        message,
        paths,
        line.as_ref(),
        &change_components,
    )?;
    let last: BTreeMap<_, _> = proposals
        .iter()
        .filter_map(|p| Some((p.name, p.state.last_release.as_ref()?.version.clone())))
        .collect();
    let families = linked::family_baselines(config, |name| last.get(name));
    for ComponentProposal {
        name,
        state,
        change,
    } in proposals
    {
        let family = families.get(name);
        let baseline = family.or(last.get(name));
        let component = config.components.get(name);
        let scheme = version_scheme(config, component);
        let patch = predict_version(
            scheme.implementation(),
            Bump::Patch,
            baseline,
            config.initial_version_for(component),
            &state,
            ReleaseContext {
                date: None,
                tags: &state.version_tags,
            },
        )?;
        let baseline = baseline.cloned();
        let current = Prediction::from_state(
            state,
            config,
            component,
            &Default::default(),
            family,
            &files,
        )?;
        let forced_before = current.overrides.forced.is_some();
        let mut touched = change.is_some();
        let (after_version, bump, forced_after) = if let Some(change) = change {
            let template = component.map_or(&config.tag_template, |c| &c.tag_template);
            let format = TagFormat::for_component(component.map(|_| name), Some(template))?;
            let state = history.read_with_scheme(
                &format,
                component.map(|c| c.path.as_path()),
                line.as_ref(),
                Some((message, change)),
                scheme,
            )?;
            if is_correction {
                let owns_path = component.map_or_else(
                    || paths.is_some_and(|paths| !paths.is_empty()),
                    |component| path_owners.contains(&component.path),
                );
                // A correction can change release text without moving the version.
                touched = owns_path
                    || current.state.corrections.contributing_sources
                        != state.corrections.contributing_sources;
            }
            let projected = Prediction::from_state(
                state,
                config,
                component,
                &Default::default(),
                family,
                &projected_files,
            )?;
            let bump = projected
                .report
                .commits
                .last()
                .expect("proposal included")
                .bump;
            let bump = projected_files
                .files
                .iter()
                .filter(|f| updates.contains_key(&f.path))
                .filter_map(|f| f.components.get(name))
                .copied()
                .max()
                .unwrap_or_default()
                .max(bump);
            (
                projected.version,
                bump,
                projected.overrides.forced.is_some(),
            )
        } else {
            (current.version.clone(), Bump::None, forced_before)
        };
        let impact = ChangeImpact {
            before: current.version,
            after: after_version,
            bump,
        };
        if impact.before.is_some() {
            before.insert(name.to_owned());
        }
        if impact.after.is_some() {
            after.insert(name.to_owned());
        }
        if impact.bump != Bump::None {
            proposal.insert(name.to_owned());
        }
        forecasts.insert(
            name,
            Forecast {
                touched,
                baseline,
                impact,
                patch,
                forced_before,
                forced_after,
            },
        );
    }
    let pending =
        |seeds| pending_releases(&config.dependencies, &config.linked_groups, seeds).components;
    let before = pending(&before);
    let after = pending(&after);
    let proposal = pending(&proposal);
    for (&name, forecast) in &mut forecasts {
        let impact = &mut forecast.impact;
        if before.contains(name) && impact.before.is_none() {
            impact.before = forecast.patch.clone();
        }
        if after.contains(name) && impact.after.is_none() {
            impact.after = forecast.patch.clone();
        }
        if proposal.contains(name) {
            impact.bump = impact.bump.max(Bump::Patch);
        }
    }
    for (group, members) in &config.linked_groups {
        linked::validate_baselines(group, members, |name| {
            forecasts[name].baseline.as_ref().map(StableVersion::as_str)
        })?;
    }
    let groups = config.linked_groups.values().map(|members| (members, true));
    let families = config
        .version_families
        .values()
        .map(|members| (members, false));
    for (members, lockstep) in groups.chain(families) {
        let scheme = config.components[&members[0]]
            .version_scheme
            .implementation();
        let group = || members.iter().map(|name| &forecasts[name.as_str()]);
        let highest = |a: &(bool, &StableVersion), b: &(bool, &StableVersion)| {
            a.0.cmp(&b.0).then_with(|| scheme.compare(a.1, b.1))
        };
        let before = group()
            .filter_map(|f| Some((f.forced_before, f.impact.before.as_ref()?)))
            .max_by(highest)
            .map(|(_, v)| v.clone());
        let after = group()
            .filter_map(|f| Some((f.forced_after, f.impact.after.as_ref()?)))
            .max_by(highest)
            .map(|(_, v)| v.clone());
        let bump = group().map(|f| f.impact.bump).max().unwrap_or_default();
        for name in members {
            let impact = &mut forecasts
                .get_mut(name.as_str())
                .expect("configured member")
                .impact;
            // Members of a family without a release of their own stay idle.
            if lockstep || impact.before.is_some() {
                impact.before = before.clone();
            }
            if lockstep || impact.after.is_some() {
                impact.after = after.clone();
            }
            if lockstep {
                impact.bump = bump;
            }
        }
    }
    let mut rows = Vec::new();
    let root = bumpthis_git::worktree_root(&args.path)?;
    let head = bumpthis_git::head_commit(&root)?;
    for (name, forecast) in forecasts {
        let impact = forecast.impact;
        let scheme = version_scheme(config, config.components.get(name)).implementation();
        if !forecast.touched && !proposal.contains(name) && impact.before == impact.after {
            continue;
        }
        if let Some(line) = &line {
            for version in impact.before.iter().chain(&impact.after) {
                if !line.contains_with(version, scheme) {
                    return Err(Diagnostic::new(
                        "release.out_of_line",
                        format!("Predicted version {version} for '{name}' is outside {line}."),
                        "Move the out-of-line change to a branch that supports its release.",
                    ));
                }
            }
        }
        let version_targets = match (&head, &impact.after) {
            (Some(head), Some(version)) => bumpthis_config::version_targets::assess(
                &root,
                head,
                config,
                name,
                &version.clone().into(),
                true,
            )?,
            _ => Vec::new(),
        };
        let version_targets = version_targets
            .into_iter()
            .filter(|target| {
                target.blocker.is_some()
                    || target.suggestion.is_some()
                    || !target.build_numbers.is_empty()
                    || target.version.as_deref() != Some(&target.main_version)
            })
            .collect();
        rows.push(ComponentImpact {
            version_targets,
            name: name.to_owned(),
            before_next_version: impact.before.map(|v| scheme.version_text(&v).to_owned()),
            after_next_version: impact.after.map(|v| scheme.version_text(&v).to_owned()),
            bump: impact.bump.to_string(),
        });
    }
    Ok(rows)
}

/// Whether a change to one component can move the version of another.
fn has_related_components(config: &Config) -> bool {
    !config.dependencies.is_empty()
        || !config.linked_groups.is_empty()
        || !config.version_families.is_empty()
}

fn affected_history<'a>(
    args: &'a RepositoryArgs,
    config: &'a Config,
    history: &mut ComponentHistory<'_>,
    message: &'a str,
    paths: Option<&[PathBuf]>,
    line: Option<&VersionLine>,
    change_components: &BTreeSet<String>,
) -> Result<Vec<ComponentProposal<'a>>, Diagnostic> {
    let mut rows = Vec::new();
    if let Some(paths) = paths {
        for path in paths {
            if path.as_os_str().is_empty()
                || path
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
            {
                return Err(Diagnostic::new(
                    "mcp.invalid_arguments",
                    format!("Invalid proposed path '{}'.", path.display()),
                    "Supply changed paths relative to the repository root without parent (..) segments.",
                ));
            }
        }
        if !config.components.is_empty() {
            let affected = history.proposed_changes(
                message,
                paths,
                config
                    .components
                    .iter()
                    .map(|(name, c)| (name.as_str(), c.path.as_path())),
            )?;
            let revert = bumpthis_core::revert_markers::revert_markers(message).is_some();
            for (name, settings) in &config.components {
                let mut change = affected.get(name.as_str()).copied().or_else(|| {
                    change_components.contains(name).then_some(ProposedChange {
                        kind: bumpthis_git::CommitKind::OverrideOnly,
                        release_as: None,
                    })
                });
                let related = has_related_components(config);
                if change.is_none() && !related && !revert {
                    continue;
                }
                let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
                let state = history.read_with_scheme(
                    &format,
                    Some(&settings.path),
                    line,
                    None,
                    settings.version_scheme,
                )?;
                if change.is_none() && revert {
                    change = state.proposed_footer_revert(&args.path, message)?;
                }
                if change.is_some() || related {
                    report_import(config, Some(name))?;
                    rows.push(ComponentProposal {
                        name,
                        state,
                        change,
                    });
                }
            }
        } else {
            let format = TagFormat::for_component(None, Some(&config.tag_template))?;
            let state =
                history.read_with_scheme(&format, None, line, None, config.version_scheme)?;
            let ordinary = !paths.is_empty()
                || bumpthis_core::overrides::trailer(message, "Release-As").is_some();
            let change = ProposedChange::for_component(message, ".", !paths.is_empty(), ordinary);
            let change = match change {
                None => state.proposed_footer_revert(&args.path, message)?,
                some => some,
            };
            if change.is_some() {
                report_import(config, None)?;
                rows.push(ComponentProposal {
                    name: ".",
                    state,
                    change,
                });
            }
        }
    } else {
        report_import(config, args.component.as_deref())?;
        let (format, component) = args.select(config, "impact").map_err(|mut err| {
            if err.code == "cli.component_required" {
                err.suggestion = "Supply paths to preview every affected component or component to select one by name.".into();
            }
            err
        })?;
        let name = args
            .component
            .as_ref()
            .or_else(|| config.components.keys().next())
            .map_or(".", String::as_str);
        if !has_related_components(config) {
            rows.push(ComponentProposal {
                name,
                state: history.read_with_scheme(
                    &format,
                    component.map(|c| c.path.as_path()),
                    line,
                    None,
                    version_scheme(config, component),
                )?,
                change: ProposedChange::for_component(message, name, false, true),
            });
        } else {
            for (candidate, settings) in &config.components {
                let format =
                    TagFormat::for_component(Some(candidate), Some(&settings.tag_template))?;
                let state = history.read_with_scheme(
                    &format,
                    Some(&settings.path),
                    line,
                    None,
                    settings.version_scheme,
                )?;
                let change = match ProposedChange::for_component(
                    message,
                    candidate,
                    false,
                    candidate == name,
                ) {
                    None => state.proposed_footer_revert(&args.path, message)?,
                    some => some,
                };
                rows.push(ComponentProposal {
                    name: candidate,
                    state,
                    change,
                });
            }
        }
    }
    Ok(rows)
}
