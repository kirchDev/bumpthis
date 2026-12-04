use bumpthis_core::{Diagnostic, changelog::render_changelog};
use serde_json::{Value, json};

use crate::{
    output,
    prediction::{ForecastArgs, Prediction, predict},
    repository::RepositoryArgs,
};

fn json_data(prediction: &Prediction) -> Value {
    let preview = render_changelog(prediction.version_text(), &prediction.report);
    let mut data = prediction.json_summary();
    data["markdown"] = preview.markdown.into();
    data["entries"] = json!(preview.entries);
    data
}

pub fn document(args: RepositoryArgs) -> Result<Value, Value> {
    predict(args.into(), "changelog")
        .map(|prediction| output::success_document("changelog", json_data(&prediction)))
        .map_err(|error| output::failure_document("changelog", &error))
}

pub fn run(args: ForecastArgs, json: bool) -> Result<(), Diagnostic> {
    let prediction = predict(args, "changelog")?;
    if json {
        output::success("changelog", json_data(&prediction));
    } else {
        let preview = render_changelog(prediction.version_text(), &prediction.report);
        print!("{}", preview.markdown);
    }
    Ok(())
}
