use bumpthis_core::Diagnostic;

use crate::prediction::{Args, predict};

pub fn run(args: Args) -> Result<(), Diagnostic> {
    predict(args, "next")?.print_summary();
    Ok(())
}
