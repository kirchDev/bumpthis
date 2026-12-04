use bumpthis_core::{
    Diagnostic,
    changelog::{Changelog, render_grouped_changelog},
};
use serde_json::{Value, json};

use crate::{
    output,
    prediction::{Prediction, predict},
    repository::RepositoryArgs,
};

pub(super) fn notes<'a>(
    prediction: &'a Prediction,
    heading: Option<&str>,
) -> Changelog<'a, String> {
    let pulls = &prediction.state.pull_requests;
    render_grouped_changelog(heading, &prediction.report, |id| pulls.entry(id))
}

fn json_data(prediction: &Prediction) -> Value {
    let preview = notes(prediction, prediction.version_text());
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

pub fn run(args: crate::notes::Args, json: bool) -> Result<(), Diagnostic> {
    let prediction = args.predict("changelog")?;
    if json {
        output::success("changelog", json_data(&prediction));
    } else {
        let preview = notes(&prediction, prediction.version_text());
        print!("{}", preview.markdown);
    }
    Ok(())
}
