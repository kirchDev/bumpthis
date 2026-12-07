use crate::{
    Commit, Diagnostic,
    parse::{parse_checked, valid_type},
};

pub(crate) const TYPES: [&str; 11] = [
    "build", "chore", "ci", "docs", "feat", "fix", "perf", "refactor", "revert", "style", "test",
];

fn split_breaking_marker(prefix: &str) -> (&str, bool) {
    let prefix = prefix.trim();
    match prefix.strip_suffix('!') {
        Some(rest) => (rest.trim_end(), true),
        None => (prefix, false),
    }
}

fn corrected_header(header: &str) -> String {
    // A scope can itself contain a colon, as in "feat(ui:menu)!:open".
    let separator = header
        .split_once('(')
        .filter(|(kind, _)| valid_type(split_breaking_marker(kind).0))
        .and_then(|(_, rest)| rest.split_once(')'))
        .filter(|(scope, _)| !scope.contains(": "))
        .map(|(_, rest)| rest.trim_start())
        .map(|rest| rest.strip_prefix('!').unwrap_or(rest).trim_start())
        .filter(|rest| rest.starts_with(':'))
        .map(|rest| header.len() - rest.len())
        .or_else(|| header.find(':'));
    let (prefix, subject) = match separator {
        Some(i) => (
            &header[..i],
            header[i + 1..]
                .strip_prefix(' ')
                .unwrap_or(&header[i + 1..]),
        ),
        None => {
            let (prefix, rest) = header
                .split_once(char::is_whitespace)
                .unwrap_or((header, ""));
            let kind = prefix.split(['(', '!']).next().unwrap_or_default();
            if prefix != kind || TYPES.iter().any(|t| t.eq_ignore_ascii_case(kind)) {
                (prefix, rest)
            } else {
                ("fix", header)
            }
        }
    };
    let (prefix, breaking) = split_breaking_marker(prefix);
    let (kind, scope) = prefix.split_once('(').unwrap_or((prefix, ""));
    let (kind, breaking_before_scope) = split_breaking_marker(kind);
    let mut result = String::from(if valid_type(kind) { kind } else { "fix" });
    let scope = scope.replace(['(', ')'], "");
    if !scope.trim().is_empty() {
        result.push('(');
        result.push_str(&scope);
        result.push(')');
    }
    if breaking || breaking_before_scope {
        result.push('!');
    }
    result.push_str(": ");
    result.push_str(if subject.trim().is_empty() {
        "describe the change"
    } else {
        subject
    });
    result
}

fn corrected_message(message: &str, header: &str) -> String {
    let mut example = corrected_header(header);
    let tail = &message[header.len()..];
    if message
        .lines()
        .nth(1)
        .is_some_and(|line| !line.trim().is_empty())
    {
        example.push_str(if tail.starts_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        });
    }
    example.push_str(tail);
    example
}

/// Check syntax and return an advisory for a valid but unfamiliar type.
/// The caller's policy determines whether the advisory prevents acceptance.
pub fn lint_message(message: &str) -> Result<(Commit, Option<Diagnostic>), Diagnostic> {
    let header = message.lines().next().unwrap_or_default();
    let commit = parse_checked(message).map_err(|reason| {
        Diagnostic::new(
            "lint.invalid_message",
            reason,
            format!("Example: {}", corrected_message(message, header)),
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
