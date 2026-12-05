use bumpthis_config::Config;
use bumpthis_core::{Bump, ChangeImpact, Diagnostic, StableVersion, pending_releases};
use bumpthis_git::{CommitKind, ReleaseState, TagFormat, VersionLine};
use bumpthis_mcp::ImpactRequest;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, PathBuf},
};

use crate::{
    lint, output,
    prediction::{Prediction, linked},
    repository::{RepositoryArgs, component_history, report_import},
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
        }
    }
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ComponentImpact {
    name: String,
    before_next_version: Option<String>,
    after_next_version: Option<String>,
    bump: String,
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
    kind: Option<CommitKind>,
}

fn preview(
    args: &RepositoryArgs,
    message: &str,
    paths: Option<&[PathBuf]>,
) -> Result<Vec<ComponentImpact>, Diagnostic> {
    let (_, warning) = lint::checked_message(message)?;
    let preview = bumpthis_config::load_preview(&args.path)?;
    let config = &preview.config;
    let _advisory = lint::apply_type_policy(warning, config.lint_type_policy)?;
    let line = args.maintenance.resolve(&args.path, config)?;
    let mut forecasts = BTreeMap::new();
    let mut before = BTreeSet::new();
    let mut after = BTreeSet::new();
    let mut proposal = BTreeSet::new();
    for ComponentProposal { name, state, kind } in
        affected_history(args, config, message, paths, line.as_ref())?
    {
        let baseline = state.last_release.as_ref().map(|r| &r.version);
        let component = config.components.get(name);
        let initial_version = config.initial_version_for(component);
        let patch = StableVersion::next_release(baseline, initial_version, Bump::Patch);
        let scheme = component.map_or(config.version_scheme, |c| c.version_scheme);
        let projected =
            |version| crate::prediction::version_for_scheme(version, &state, scheme, None);
        let patch = projected(patch)?;
        let baseline = baseline.cloned();
        let current = Prediction::from_state(state, config, component, &Default::default())?;
        let forced_before = current.overrides.forced.is_some();
        let (after_version, bump, forced_after) = if let Some(kind) = kind {
            let mut state = current.state;
            state.propose_with_kind(&args.path, message, kind)?;
            let projected = Prediction::from_state(state, config, component, &Default::default())?;
            let bump = projected
                .report
                .commits
                .last()
                .expect("proposal included")
                .bump;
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
                touched: kind.is_some(),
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
        let group = || members.iter().map(|name| &forecasts[name.as_str()]);
        let highest = |a: &(bool, &StableVersion), b: &(bool, &StableVersion)| {
            a.0.cmp(&b.0).then_with(|| a.1.precedence(b.1))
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
            forecasts
                .get_mut(name.as_str())
                .expect("configured member")
                .impact = ChangeImpact {
                before: before.clone(),
                after: after.clone(),
                bump,
            };
        }
    }
    let mut rows = Vec::new();
    for (name, forecast) in forecasts {
        let impact = forecast.impact;
        if !forecast.touched && !proposal.contains(name) && impact.before == impact.after {
            continue;
        }
        if let Some(line) = &line {
            for version in impact.before.iter().chain(&impact.after) {
                if !line.contains(version) {
                    return Err(Diagnostic::new(
                        "release.out_of_line",
                        format!("Predicted version {version} for '{name}' is outside {line}."),
                        "Move the out-of-line change to a branch that supports its release.",
                    ));
                }
            }
        }
        rows.push(ComponentImpact {
            name: name.to_owned(),
            before_next_version: impact.before.map(|v| v.to_string()),
            after_next_version: impact.after.map(|v| v.to_string()),
            bump: impact.bump.to_string(),
        });
    }
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    Ok(rows)
}

fn affected_history<'a>(
    args: &'a RepositoryArgs,
    config: &'a Config,
    message: &str,
    paths: Option<&[PathBuf]>,
    line: Option<&VersionLine>,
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
            let mut history = component_history(&args.path, config)?;
            let affected = history.proposed_changes(
                message,
                paths,
                config
                    .components
                    .iter()
                    .map(|(name, c)| (name.as_str(), c.path.as_path())),
            )?;
            for (name, settings) in &config.components {
                let kind = affected.get(name.as_str()).copied();
                if kind.is_some()
                    || !config.dependencies.is_empty()
                    || !config.linked_groups.is_empty()
                {
                    report_import(config, Some(name))?;
                    let format =
                        TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
                    let state = history.read_in_line(&format, &settings.path, line)?;
                    rows.push(ComponentProposal { name, state, kind });
                }
            }
        } else if !paths.is_empty()
            || bumpthis_core::overrides::release_as_for(message, ".").is_some()
        {
            report_import(config, None)?;
            let format = TagFormat::for_component(None, Some(&config.tag_template))?;
            let state = args.selected_history(config, &format, None, line)?;
            rows.push(ComponentProposal {
                name: ".",
                state,
                kind: Some(CommitKind::Ordinary),
            });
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
        if config.dependencies.is_empty() && config.linked_groups.is_empty() {
            rows.push(ComponentProposal {
                name,
                state: args.selected_history(config, &format, component, line)?,
                kind: Some(CommitKind::Ordinary),
            });
        } else {
            let mut history = component_history(&args.path, config)?;
            for (candidate, settings) in &config.components {
                let format =
                    TagFormat::for_component(Some(candidate), Some(&settings.tag_template))?;
                let state = history.read_in_line(&format, &settings.path, line)?;
                let kind = if candidate == name {
                    Some(CommitKind::Ordinary)
                } else {
                    bumpthis_core::overrides::release_as_for(message, candidate)
                        .map(|_| CommitKind::OverrideOnly)
                };
                rows.push(ComponentProposal {
                    name: candidate,
                    state,
                    kind,
                });
            }
        }
    }
    Ok(rows)
}
