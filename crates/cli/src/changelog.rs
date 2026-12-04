use bumpthis_core::{Diagnostic, changelog::render_changelog};

use crate::prediction::{ForecastArgs, predict};

pub fn run(args: ForecastArgs, json: bool) -> Result<(), Diagnostic> {
    let prediction = predict(args, "changelog")?;
    let preview = render_changelog(prediction.version_text(), &prediction.report);
    if json {
        let mut data = prediction.json_summary();
        data["markdown"] = preview.markdown.into();
        data["entries"] = serde_json::json!(preview.entries);
        crate::output::success("changelog", data);
    } else {
        print!("{}", preview.markdown);
    }
    Ok(())
}
