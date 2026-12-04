use std::{collections::BTreeSet, path::PathBuf};

use bumpthis_core::Diagnostic;
use bumpthis_git::{TagFormat, read_release_state_in_line};

use crate::{
    prediction::Prediction,
    repository::{LineArgs, component_history},
};

#[derive(clap::Args)]
pub struct Args {
    /// Foreign configuration filename to import when several sources exist.
    #[arg(long, value_name = "FILENAME")]
    pub config_source: Option<String>,
    /// Repository to inspect.
    #[arg(long, default_value = ".")]
    path: PathBuf,
    #[command(flatten)]
    maintenance: LineArgs,
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    let preview = bumpthis_config::load_preview_from(&args.path, args.config_source.as_deref())?;
    let config = &preview.config;
    crate::repository::report_import(config, None)?;
    let line = args.maintenance.resolve(&args.path, config)?;
    let mut predictions = Vec::new();
    let mut unassigned = BTreeSet::new();
    if config.components.is_empty() {
        let format = TagFormat::for_component(None, Some(&config.tag_template))?;
        let state = read_release_state_in_line(&args.path, &format, line.as_ref())?;
        predictions.push((".", Prediction::from_state(state, config, None)));
    } else {
        let mut history = component_history(&args.path, config)?;
        for (name, settings) in &config.components {
            let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
            let state = history.read_in_line(&format, &settings.path, line.as_ref())?;
            predictions.push((
                name.as_str(),
                Prediction::from_state(state, config, Some(settings)),
            ));
        }
        unassigned = history.unassigned().clone();
    }
    for (_, prediction) in &predictions {
        prediction.check_line(line.as_ref())?;
    }
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    if json {
        let rows: Vec<_> = predictions
            .iter()
            .map(|(name, prediction)| {
                let mut row = prediction.json_summary();
                row["name"] = serde_json::json!(name);
                row
            })
            .collect();
        let unassigned: Vec<_> = unassigned
            .iter()
            .map(|path| path.to_string_lossy())
            .collect();
        crate::output::success(
            "components",
            serde_json::json!({"components": rows, "unassignedPaths": unassigned}),
        );
    } else {
        for (name, prediction) in predictions {
            let current = prediction.state.current_version();
            let bump = prediction.report.bump;
            match prediction.version {
                Some(version) => println!("{name}  {current} -> {version} ({bump})"),
                None => println!("{name}  {current}  No release pending. ({bump})"),
            }
        }
        for path in unassigned {
            println!("Unassigned path: {}", path.display());
        }
    }
    Ok(())
}
