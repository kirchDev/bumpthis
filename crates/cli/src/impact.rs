use bumpthis_config::Config;
use bumpthis_core::Diagnostic;
use bumpthis_git::{ReleaseState, TagFormat, VersionLine};
use bumpthis_mcp::ImpactRequest;
use serde_json::{Value, json};
use std::path::{Component, PathBuf};

use crate::{
    lint, output,
    repository::{RepositoryArgs, component_history, report_import},
};

pub fn document(request: ImpactRequest) -> Result<Value, Value> {
    preview(request)
        .map(|data| output::success_document("impact", data))
        .map_err(|error| output::failure_document("impact", &error))
}

fn preview(request: ImpactRequest) -> Result<Value, Diagnostic> {
    let (commit, warning) = lint::checked_message(&request.message)?;
    let args = RepositoryArgs::from(request.repository);
    let preview = bumpthis_config::load_preview(&args.path)?;
    let config = &preview.config;
    let _advisory = lint::apply_type_policy(warning, config.lint_type_policy)?;
    let line = args.maintenance.resolve(&args.path, config)?;
    let mut rows = Vec::new();
    for (name, state) in affected_history(&args, config, request.paths.as_deref(), line.as_ref())? {
        let impact = state.impact_of_change(
            &args.path,
            &request.message,
            &commit,
            &config.initial_version,
            config.rules_for(config.components.get(name)),
        )?;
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
        rows.push(json!({
            "name": name,
            "beforeNextVersion": impact.before.map(|v| v.to_string()),
            "afterNextVersion": impact.after.map(|v| v.to_string()),
            "bump": impact.bump.to_string(),
        }));
    }
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    Ok(json!({"components":rows}))
}

fn affected_history<'a>(
    args: &'a RepositoryArgs,
    config: &'a Config,
    paths: Option<&[PathBuf]>,
    line: Option<&VersionLine>,
) -> Result<Vec<(&'a str, ReleaseState)>, Diagnostic> {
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
            let affected = history.affected_roots(paths);
            for (name, settings) in &config.components {
                if affected.contains(&settings.path) {
                    report_import(config, Some(name))?;
                    let format =
                        TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
                    let state = history.read_in_line(&format, &settings.path, line)?;
                    rows.push((name.as_str(), state));
                }
            }
        } else if !paths.is_empty() {
            report_import(config, None)?;
            let format = TagFormat::for_component(None, Some(&config.tag_template))?;
            let state = args.selected_history(config, &format, None, line)?;
            rows.push((".", state));
        }
    } else {
        report_import(config, args.component.as_deref())?;
        let (format, component) = args.select(config, "impact").map_err(|mut err| {
            if err.code == "cli.component_required" {
                err.suggestion = "Supply paths to preview every affected component or component to select one by name.".into();
            }
            err
        })?;
        let state = args.selected_history(config, &format, component, line)?;
        let name = args
            .component
            .as_ref()
            .or_else(|| config.components.keys().next())
            .map_or(".", String::as_str);
        rows.push((name, state));
    }
    Ok(rows)
}
