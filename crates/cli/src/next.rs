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
