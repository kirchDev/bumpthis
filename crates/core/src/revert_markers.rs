//! Revert evidence shared by Git history and the linear browser history.
use crate::{FooterSeparator, parse};

pub fn is_object_id(text: &str) -> bool {
    (4..=64).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_hexdigit())
}

#[derive(Default)]
pub struct RevertMarkers {
    targets: Vec<String>,
    pub mainlines: Vec<String>,
}

// Accept an explicit ID in the revert header, a conventional trailer, or
// Git's generated body. Never infer a target from the quoted subject.
pub fn revert_markers(message: &str) -> Option<RevertMarkers> {
    let mut lines = message.lines();
    let header = lines.next()?;
    let mut markers = RevertMarkers::default();
    if let Some(prefix) = header.get(..6)
        && prefix.eq_ignore_ascii_case("revert")
        && let Ok(c) = parse(message)
        && c.kind.eq_ignore_ascii_case("revert")
    {
        if is_object_id(&c.description) {
            markers.targets.push(c.description.to_ascii_lowercase());
        }
        for f in c.footers {
            if f.separator == FooterSeparator::Colon
                && is_object_id(&f.value)
                && ["Refs", "Reverts"]
                    .iter()
                    .any(|name| f.token.eq_ignore_ascii_case(name))
            {
                markers.targets.push(f.value.to_ascii_lowercase());
            }
        }
    } else if !(header.ends_with('"')
        && (header.starts_with("Revert \"") || header.starts_with("Reapply \"")))
    {
        return None;
    }
    let mut lines = lines.peekable();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("This reverts commit ") {
            let id = if let Some(id) = rest.strip_suffix(", reversing") {
                // Git records the selected -m parent on the following line.
                let parent = lines
                    .peek()
                    .and_then(|line| line.strip_prefix("changes made to ")?.strip_suffix('.'));
                markers
                    .mainlines
                    .push(parent.unwrap_or_default().to_ascii_lowercase());
                id
            } else {
                rest.strip_suffix('.').unwrap_or(rest)
            };
            markers.targets.push(id.to_ascii_lowercase());
        }
    }
    Some(markers)
}

impl RevertMarkers {
    /// Git disambiguates the shortest reference before checking the others.
    pub fn prefix(&self) -> Option<&str> {
        let shortest = self.targets.iter().min_by_key(|s| s.len())?;
        self.targets
            .iter()
            .all(|s| is_object_id(s) && s.starts_with(shortest))
            .then_some(shortest)
    }

    pub fn matches(&self, id: &str) -> bool {
        self.targets.iter().all(|marker| id.starts_with(marker))
    }
}
