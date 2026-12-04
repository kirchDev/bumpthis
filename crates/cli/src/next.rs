use bumpthis_core::Diagnostic;

use crate::{prediction::predict, repository::RepositoryArgs};

pub fn run(args: RepositoryArgs, json: bool) -> Result<(), Diagnostic> {
    let prediction = predict(args, "next")?;
    if json {
        crate::output::success("next", prediction.json_summary());
    } else {
        prediction.print_summary();
    }
    Ok(())
}

/// The MCP tool returns the same success or failure document as next --json.
pub fn document(args: RepositoryArgs) -> Result<serde_json::Value, serde_json::Value> {
    predict(args, "next")
        .map(|prediction| crate::output::success_document("next", prediction.json_summary()))
        .map_err(|error| crate::output::failure_document("next", &error))
}
