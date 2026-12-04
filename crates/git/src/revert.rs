use std::collections::HashSet;
use std::path::Path;

use bumpthis_core::{
    BumpReport, BumpRules, FooterSeparator, HistoryEffect, RevertTarget, VersionStage,
    bump_history, parse,
};

use super::{Commit, CommitKind, Error, ReleaseState, git, output_text};

impl ReleaseState {
    /// Score this release range and retain the evidence for notes and explanation.
    pub fn bump(&self, stage: VersionStage, rules: &BumpRules) -> BumpReport<String> {
        let history = self.commits.iter().map(|c| {
            let parsed = parse(&c.message);
            let effect = match c.kind {
                CommitKind::Merge { resolution_change }
                    if !resolution_change || parsed.is_err() =>
                {
                    HistoryEffect::IgnoredMerge
                }
                _ => match &c.revert {
                    Some(target) => HistoryEffect::Revert(target.clone()),
                    None => HistoryEffect::Ordinary,
                },
            };
            (c.id.clone(), parsed, effect)
        });
        bump_history(history, stage, rules)
    }
}

fn object_id(text: &str) -> bool {
    (4..=64).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_hexdigit())
}

// Accept an explicit ID in the revert header, a conventional trailer, or
// Git's generated body. Never infer a target from the quoted subject.
fn markers(message: &str) -> Option<Vec<String>> {
    let mut lines = message.lines();
    let header = lines.next()?;
    let mut candidates = Vec::new();
    if let Some(prefix) = header.get(..6)
        && prefix.eq_ignore_ascii_case("revert")
        && let Ok(c) = parse(message)
        && c.kind.eq_ignore_ascii_case("revert")
    {
        if object_id(&c.description) {
            candidates.push(c.description.to_ascii_lowercase());
        }
        for f in c.footers {
            if f.separator == FooterSeparator::Colon
                && ["Refs", "Reverts"]
                    .iter()
                    .any(|name| f.token.eq_ignore_ascii_case(name))
            {
                candidates.push(f.value.to_ascii_lowercase());
            }
        }
    } else if !(header.ends_with('"')
        && (header.starts_with("Revert \"") || header.starts_with("Reapply \"")))
    {
        return None;
    }
    for line in lines {
        if let Some(rest) = line.strip_prefix("This reverts commit ") {
            let id = rest
                .strip_suffix('.')
                .or_else(|| rest.strip_suffix(", reversing"))
                .unwrap_or(rest);
            candidates.push(id.to_ascii_lowercase());
        }
    }
    Some(candidates)
}

fn resolve_target(
    path: &Path,
    revert: &str,
    markers: &[String],
    released: &HashSet<String>,
) -> Result<RevertTarget<String>, Error> {
    let Some(shortest) = markers.iter().min_by_key(|s| s.len()) else {
        return Ok(RevertTarget::Unresolved);
    };
    if !markers
        .iter()
        .all(|s| object_id(s) && s.starts_with(shortest))
    {
        return Ok(RevertTarget::Unresolved);
    }
    // Disambiguate against all objects, even ones outside the release history.
    // If the shortest marker is unique, every longer marker must match that ID.
    let ids = output_text(git(
        path,
        &["rev-parse", &format!("--disambiguate={shortest}")],
    )?)?;
    let mut ids = ids.lines();
    let Some(id) = ids.next() else {
        return Ok(RevertTarget::Unresolved);
    };
    if ids.next().is_some() || id == revert || !markers.iter().all(|s| id.starts_with(s)) {
        return Ok(RevertTarget::Unresolved);
    }
    if output_text(git(path, &["cat-file", "-t", id])?)?.trim_end() != "commit" {
        return Ok(RevertTarget::Unresolved);
    }
    let ancestry = git(path, &["merge-base", "--is-ancestor", id, revert])?;
    if ancestry.output.status.code() == Some(1) {
        return Ok(RevertTarget::Unresolved);
    }
    output_text(ancestry)?;
    Ok(if released.contains(id) {
        RevertTarget::Released(id.to_owned())
    } else {
        RevertTarget::InRange(id.to_owned())
    })
}

pub(super) fn resolve(
    path: &Path,
    commits: &mut [Commit],
    released: &HashSet<String>,
) -> Result<(), Error> {
    for c in commits {
        if let Some(markers) = markers(&c.message) {
            c.revert = Some(resolve_target(path, &c.id, &markers, released)?);
        }
    }
    Ok(())
}
