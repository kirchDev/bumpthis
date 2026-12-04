use crate::{lint::print_warning, repository::RepositoryArgs};
use bumpthis_core::{Diagnostic, Location, lint_message};

pub fn run(args: RepositoryArgs, json: bool) -> Result<(), Diagnostic> {
    let preview = bumpthis_config::load_preview(&args.path)?;
    let state = args.history(&preview.config, "doctor")?;
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    let mut findings = Vec::new();
    for commit in state.commits {
        if let Ok((_, Some(warning))) = lint_message(&commit.message) {
            let finding = warning.at(Location::Commit(commit.id));
            if json {
                findings.push(finding);
            } else {
                print_warning(&finding);
            }
        }
    }
    if json {
        crate::output::success("doctor", serde_json::json!({"findings": findings}));
    }
    Ok(())
}
