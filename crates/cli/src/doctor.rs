use crate::{lint::print_warning, repository::RepositoryArgs};
use bumpthis_core::{Diagnostic, Location, lint_message};

pub fn run(args: RepositoryArgs) -> Result<(), Diagnostic> {
    let preview = bumpthis_config::load_preview(&args.path)?;
    let state = args.history(&preview.config, "doctor")?;
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    for commit in state.commits {
        if let Ok((_, Some(warning))) = lint_message(&commit.message) {
            print_warning(&warning.at(Location::Commit(commit.id)));
        }
    }
    Ok(())
}
