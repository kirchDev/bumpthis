use bumpthis_core::Diagnostic;

use crate::{prediction::predict, repository::RepositoryArgs};

pub fn run(args: RepositoryArgs) -> Result<(), Diagnostic> {
    predict(args, "next")?.print_summary();
    Ok(())
}
