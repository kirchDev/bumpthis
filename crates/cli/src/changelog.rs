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

#[derive(clap::Args)]
pub struct ChangelogArgs {
    #[command(flatten)]
    notes: crate::notes::Args,
    /// Send only the entries from this reviewed Markdown preview to the configured LLM.
    #[arg(long, value_name = "PREVIEW.md")]
    summarize: Option<std::path::PathBuf>,
}

pub(super) fn notes<'a>(
    prediction: &'a Prediction,
    heading: Option<&str>,
) -> Changelog<'a, String> {
    let pulls = &prediction.state.pull_requests;
    let overrides = &prediction.overrides;
    let report = overrides.rendered.as_ref().unwrap_or(&prediction.report);
    let mut changelog = render_grouped_changelog(heading, report, |id| {
        if overrides.replacements.contains_key(id) {
            None
        } else {
            pulls.entry(id)
        }
    });
    for entry in &mut changelog.entries {
        if overrides.replacements.contains_key(entry.id) {
            entry.pull_request = pulls.entry(entry.id).map(|(number, _)| number);
        }
    }
    if heading.is_some() {
        for note in &overrides.notes {
            changelog.markdown.push('\n');
            changelog.markdown.push_str(note);
            changelog.markdown.push('\n');
        }
    }
    changelog
}

fn json_data(prediction: &Prediction, preview: Changelog<'_, String>) -> Value {
    let mut data = prediction.json_summary();
    data["markdown"] = preview.markdown.into();
    data["entries"] = json!(preview.entries);
    data
}

pub fn document(args: RepositoryArgs) -> Result<Value, Value> {
    predict(args.into(), "changelog")
        .map(|prediction| {
            let preview = notes(&prediction, prediction.version_text());
            output::success_document("changelog", json_data(&prediction, preview))
        })
        .map_err(|error| output::failure_document("changelog", &error))
}

pub fn run(args: ChangelogArgs, json: bool) -> Result<(), Diagnostic> {
    let prediction = args.notes.predict("changelog")?;
    let mut preview = notes(&prediction, prediction.version_text());
    if let Some(path) = args.summarize
        && !preview.entries.is_empty()
    {
        match crate::summary::generate(&path, &preview.markdown) {
            Ok(summary) => crate::summary::insert(&mut preview.markdown, &summary),
            Err(reason) => eprintln!("Warning: {reason}. Returning canonical release notes."),
        }
    }
    if json {
        output::success("changelog", json_data(&prediction, preview));
    } else {
        print!("{}", preview.markdown);
    }
    Ok(())
}
