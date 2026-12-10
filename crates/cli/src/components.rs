use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use bumpthis_core::Diagnostic;
use serde_json::{Value, json};

use crate::{
    prediction::{
        Prediction, component_predictions,
        linked::{GroupRelease, release_plan},
    },
    repository::LineArgs,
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
    #[command(flatten)]
    build: crate::prediction::BuildArgs,
}

struct ComponentList {
    release_plan: Vec<GroupRelease>,
    predictions: BTreeMap<String, Prediction>,
    unassigned: BTreeSet<PathBuf>,
}

fn collect(args: Args) -> Result<ComponentList, Diagnostic> {
    let preview = bumpthis_config::load_preview_from(&args.path, args.config_source.as_deref())?;
    let config = &preview.config;
    crate::repository::report_import(config, None)?;
    let line = args.maintenance.resolve(&args.path, config)?;
    let (predictions, unassigned) =
        component_predictions(&args.path, config, line.as_ref(), None, &args.build)?;
    for prediction in predictions.values() {
        prediction.check_line(line.as_ref())?;
    }
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    Ok(ComponentList {
        release_plan: release_plan(config, |name| predictions[name].version_text())?,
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
        json!({"components": rows, "unassignedPaths": unassigned, "releasePlan": self.release_plan})
    }
}

pub fn document(path: PathBuf) -> Result<Value, Value> {
    let args = Args {
        path,
        config_source: None,
        maintenance: LineArgs::default(),
        build: Default::default(),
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
            prediction
                .state
                .ignored_tags
                .iter()
                .for_each(crate::lint::print_warning);
            let current = prediction.state.current_version();
            let bump = prediction.bump;
            match prediction.version_text() {
                Some(version) => println!("{name}  {current} -> {version} ({bump})"),
                None => println!("{name}  {current}  No release pending. ({bump})"),
            }
        }
        for release in list.release_plan {
            println!(
                "Planned tags for {} ({}):",
                release.group, release.next_version
            );
            for member in release.members {
                println!("  {}  {}", member.component, member.tag);
            }
        }
        for path in list.unassigned {
            println!("Unassigned path: {}", path.display());
        }
    }
    Ok(())
}
