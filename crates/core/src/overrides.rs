//! Release instructions carried by commit messages. PR bodies use the same
//! block parser when diagnosing instructions missing from the Git history.

/// Mark notes and their delimiters so footer readers treat them as ordinary body text.
pub(crate) fn note_lines<'a>(
    lines: impl Iterator<Item = &'a str>,
) -> impl Iterator<Item = (&'a str, bool)> {
    let mut inside = false;
    lines.map(move |line| {
        let marker = line.trim();
        inside |= marker == "BEGIN_RELEASE_NOTES";
        let note = inside;
        if marker == "END_RELEASE_NOTES" {
            inside = false;
        }
        (line, note)
    })
}

/// The final Git trailer paragraph, independent of the subject's convention.
pub fn trailer<'a>(message: &'a str, key: &str) -> Option<&'a str> {
    trailers(message, key).last().copied()
}

/// All values for a repeated key in the final Git trailer paragraph.
pub fn trailers<'a>(message: &'a str, key: &str) -> Vec<&'a str> {
    let mut result = Vec::new();
    let mut trailers = false;
    for (line, note) in note_lines(message.trim_end().lines().skip(1)) {
        if note {
            trailers = false;
            result.clear();
            continue;
        }
        if line.trim().is_empty() {
            trailers = true;
            result.clear();
            continue;
        }
        if !trailers {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        let Some((token, value)) = line.split_once(": ").or_else(|| line.split_once(" #")) else {
            trailers = false;
            result.clear();
            continue;
        };
        if token != "BREAKING CHANGE"
            && (token.is_empty()
                || !token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            trailers = false;
            result.clear();
        } else if token.eq_ignore_ascii_case(key) {
            result.push(value.trim());
        }
    }
    result
}

/// Whether the final trailer block explicitly names this component. A missing
/// footer leaves attribution to the caller's path and empty-commit rules.
pub fn release_component_matches(message: &str, component: &str) -> Option<bool> {
    let targets = trailers(message, "Release-Component");
    if targets.is_empty() {
        return None;
    }
    Some(
        targets
            .into_iter()
            .flat_map(|value| value.split(','))
            .any(|name| name.trim() == component),
    )
}

/// Select a forced version for a changed path owner or an explicitly named component.
pub fn release_as_for<'a>(message: &'a str, component: &str, owns_path: bool) -> Option<&'a str> {
    trailer(message, "Release-As")
        .filter(|_| owns_path || release_component_matches(message, component) == Some(true))
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Blocks {
    pub replacements: Option<Vec<String>>,
    pub notes: Vec<String>,
}

impl Blocks {
    pub fn parse(text: &str) -> Self {
        let mut blocks = Self::default();
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let end = match line.trim() {
                "BEGIN_COMMIT_OVERRIDE" => "END_COMMIT_OVERRIDE",
                "BEGIN_RELEASE_NOTES" => "END_RELEASE_NOTES",
                _ => continue,
            };
            let mut body = Vec::new();
            for line in lines.by_ref() {
                if line.trim() == end {
                    if end == "END_COMMIT_OVERRIDE" {
                        blocks.replacements.get_or_insert_with(Vec::new).extend(
                            body.into_iter()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned),
                        );
                    } else {
                        blocks.notes.push(body.join("\n"));
                    }
                    break;
                }
                body.push(line);
            }
        }
        blocks
    }
}
