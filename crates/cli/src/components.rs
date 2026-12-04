use std::{collections::BTreeSet, path::PathBuf};

use bumpthis_core::Diagnostic;
use bumpthis_git::{TagFormat, read_release_state_in_line};
use serde_json::{Value, json};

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

struct ComponentList {
    predictions: Vec<(String, Prediction)>,
    unassigned: BTreeSet<PathBuf>,
}

fn collect(args: Args) -> Result<ComponentList, Diagnostic> {
    let preview = bumpthis_config::load_preview_from(&args.path, args.config_source.as_deref())?;
    let config = &preview.config;
    crate::repository::report_import(config, None)?;
    let line = args.maintenance.resolve(&args.path, config)?;
    let mut predictions = Vec::new();
    let mut unassigned = BTreeSet::new();
    if config.components.is_empty() {
        let format = TagFormat::for_component(None, Some(&config.tag_template))?;
        let state = read_release_state_in_line(&args.path, &format, line.as_ref())?;
        predictions.push((".".into(), Prediction::from_state(state, config, None)));
    } else {
        let mut history = component_history(&args.path, config)?;
        for (name, settings) in &config.components {
            let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
            let state = history.read_in_line(&format, &settings.path, line.as_ref())?;
            predictions.push((
                name.clone(),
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
    Ok(ComponentList {
        predictions,
        unassigned,
    })
}

impl ComponentList {
    fn json_data(&self) -> Value {
        let rows: Vec<_> = self
            .predictions
            .iter()
            .map(|(name, prediction)| {
                let mut row = prediction.json_summary();
                row["name"] = json!(name);
                row
            })
            .collect();
        let unassigned: Vec<_> = self
            .unassigned
            .iter()
            .map(|path| path.to_string_lossy())
            .collect();
        json!({"components": rows, "unassignedPaths": unassigned})
    }
}

pub fn document(path: PathBuf) -> Result<Value, Value> {
    let args = Args {
        path,
        config_source: None,
        maintenance: LineArgs::default(),
    };
    collect(args)
        .map(|list| crate::output::success_document("components", list.json_data()))
        .map_err(|error| crate::output::failure_document("components", &error))
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    let list = collect(args)?;
    if json {
        crate::output::success("components", list.json_data());
    } else {
        for (name, prediction) in list.predictions {
            let current = prediction.state.current_version();
            let bump = prediction.report.bump;
            match prediction.version {
                Some(version) => println!("{name}  {current} -> {version} ({bump})"),
                None => println!("{name}  {current}  No release pending. ({bump})"),
            }
        }
        for path in list.unassigned {
            println!("Unassigned path: {}", path.display());
        }
    }
    Ok(())
}
