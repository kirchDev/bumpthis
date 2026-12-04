use bumpthis_core::Diagnostic;

use crate::{prediction::ForecastArgs, prediction::predict};

pub fn run(args: ForecastArgs, json: bool) -> Result<(), Diagnostic> {
    let prediction = predict(args, "next")?;
    if json {
        crate::output::success("next", prediction.json_summary());
    } else {
        prediction.print_summary();
    }
    Ok(())
}

/// The MCP tool returns the same success or failure document as next --json.
pub fn document(args: ForecastArgs) -> Result<serde_json::Value, serde_json::Value> {
    predict(args, "next")
        .map(|prediction| crate::output::success_document("next", prediction.json_summary()))
        .map_err(|error| crate::output::failure_document("next", &error))
}
