use crate::{Commit, Diagnostic, parse::parse_checked};

const TYPES: [&str; 11] = [
    "build", "chore", "ci", "docs", "feat", "fix", "perf", "refactor", "revert", "style", "test",
];

/// Check syntax and return an advisory for a valid but unfamiliar type.
/// The caller's policy determines whether the advisory prevents acceptance.
pub fn lint_message(message: &str) -> Result<(Commit, Option<Diagnostic>), Diagnostic> {
    let header = message.lines().next().unwrap_or_default();
    let commit = parse_checked(message).map_err(|reason| {
        let subject = header
            .split_once(':')
            .map_or(header, |(_, subject)| subject)
            .trim();
        let subject = if subject.is_empty() {
            "correct the search results"
        } else {
            subject
        };
        Diagnostic::new(
            "lint.invalid_message",
            reason,
            format!("Example: fix: {subject}"),
        )
    })?;
    if TYPES
        .iter()
        .any(|kind| commit.kind.eq_ignore_ascii_case(kind))
    {
        return Ok((commit, None));
    }

    // Only a one-edit match is close enough to suggest a likely spelling.
    let kind = commit.kind.to_ascii_lowercase();
    let correction = TYPES
        .iter()
        .find(|candidate| {
            kind.len().abs_diff(candidate.len()) <= 1 && strsim::osa_distance(&kind, candidate) == 1
        })
        .unwrap_or(&"chore");
    let corrected = format!("{correction}{}", &header[commit.kind.len()..]);
    let warning = Diagnostic::new(
        "lint.unknown_type",
        format!(
            "Type '{}' is outside the conventional type list.",
            commit.kind
        ),
        format!(
            "Choose a type from {}. Example: {corrected}",
            TYPES.join(", ")
        ),
    );
    Ok((commit, Some(warning)))
}
