//! Plan edits to explicitly requested marker files from the same commit as the manifests.
use super::{Editor, StableVersion, invalid, semver};
use bumpthis_core::Diagnostic;
use bumpthis_git::{RootFile, read_root_files};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
};

fn version_span(source: &str, marker: &str) -> Result<Range<usize>, String> {
    if marker.trim().is_empty() || marker.contains(['\r', '\n']) {
        return Err("Expected a nonempty, single-line marker.".into());
    }
    let mut matches = source.match_indices(marker);
    let (start, _) = matches
        .next()
        .ok_or_else(|| format!("Missing marker '{marker}'."))?;
    if matches.next().is_some() {
        return Err(format!("Duplicate marker '{marker}'."));
    }

    let line_start = source[..start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &source[line_start..start];
    let delimiter = |c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'));
    let mut span = None;
    let mut token_start = 0;
    for (end, separator) in prefix
        .match_indices(delimiter)
        .chain(std::iter::once((prefix.len(), "")))
    {
        let token = &prefix[token_start..end];
        let version = token.strip_prefix('v').unwrap_or(token);
        if semver(version) {
            if span.is_some() {
                return Err(format!("Multiple versions before marker '{marker}'."));
            }
            span = Some(line_start + end - version.len()..line_start + end);
        }
        token_start = end + separator.len();
    }
    span.ok_or_else(|| format!("No version before marker '{marker}'."))
}

/// Read only native marker settings from the commit used for the edit.
pub fn version_markers_at_revision(
    root: &Path,
    head: &str,
) -> Result<BTreeMap<String, Vec<String>>, Diagnostic> {
    Ok(crate::parse(
        root,
        Some(head),
        &read_root_files(root, head, &crate::NAMES)?,
    )?
    .version_markers)
}

pub fn plan_markers(
    root: &Path,
    head: &str,
    targets: &BTreeMap<String, StableVersion>,
    settings: &BTreeMap<String, Vec<String>>,
    sources: &mut BTreeMap<String, String>,
    edits: &mut BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    for (path, version) in targets {
        let markers = settings
            .get(path)
            .ok_or_else(|| invalid(path, "Missing marker configuration."))?;
        if markers.is_empty() {
            return Err(invalid(
                path,
                "Configure at least one marker for this file.",
            ));
        }
        if edits.contains_key(path) {
            return Err(invalid(
                path,
                "A manifest or lockfile edit also changes this marker file.",
            ));
        }
        let file = read_root_files(root, head, &[path])?.remove(path);
        let source = match file {
            Some(RootFile::Regular(bytes)) => String::from_utf8(bytes).ok(),
            _ => None,
        }
        .ok_or_else(|| invalid(path, "Expected a tracked regular UTF-8 marker file."))?;
        let mut editor = Editor {
            source: &source,
            replacements: vec![],
        };
        let mut starts = BTreeSet::new();
        for marker in markers {
            let span = version_span(&source, marker).map_err(|why| invalid(path, why))?;
            if !starts.insert(span.start) {
                return Err(invalid(
                    path,
                    format!("Multiple markers select the same version at '{marker}'."),
                ));
            }
            if &source[span.clone()] != version.as_str() {
                editor.replacements.push((span, version.to_string()));
            }
        }
        if let Some(new) = editor.finish() {
            edits.insert(path.clone(), new);
        }
        sources.insert(path.clone(), source);
    }
    Ok(())
}
