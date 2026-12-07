use bumpthis_core::Diagnostic;

use crate::prediction::{ForecastArgs, predict, predict_with_config};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    forecast: ForecastArgs,
    /// Compare the committed Rust library API with its last release.
    #[arg(long)]
    check_api: bool,
    /// Write prediction variables for the selected CI runner.
    #[arg(long, value_enum)]
    ci_output: Option<crate::ci_output::Provider>,
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    let (prediction, config) = predict_with_config(&args.forecast, "next")?;
    if let Some(provider) = args.ci_output {
        provider.write(&prediction)?;
    }
    let check = args
        .check_api
        .then(|| crate::api_check::compare(&args.forecast.repository, &prediction, &config));
    if json {
        let mut data = prediction.json_summary();
        if let Some(check) = check {
            data["apiCheck"] = check.json();
        }
        crate::output::success("next", data);
    } else {
        prediction.print_summary();
        if let Some(check) = check {
            check.print();
        }
    }
    Ok(())
}

/// The MCP tool returns the same success or failure document as next --json.
pub fn document(args: ForecastArgs) -> Result<serde_json::Value, serde_json::Value> {
    predict(args, "next")
        .map(|prediction| crate::output::success_document("next", prediction.json_summary()))
        .map_err(|error| crate::output::failure_document("next", &error))
}
