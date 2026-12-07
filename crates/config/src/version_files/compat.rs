//! Version-bearing markers accepted by release-me and release-please.
use super::{Result, semver};
use crate::{Updater, VersionFile};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

type Replacements = Vec<(Range<usize>, String)>;

static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?").unwrap()
});
static MAJOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+\b").unwrap());
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[0-9]+\b").unwrap());
static RELEASE_ME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:#|//)\s*release-me:\s*version\s*$").unwrap());
static RELEASE_PLEASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"x-release-please-(start-)?(version-date|version|major|minor|patch|date|end)\b")
        .unwrap()
});

fn unique<'a>(pattern: &Regex, line: &'a str) -> Result<Option<regex::Match<'a>>> {
    let mut matches = pattern.find_iter(line);
    let first = matches.next();
    if matches.next().is_some() {
        return Err("Multiple possible version targets.".into());
    }
    Ok(first)
}

pub(super) fn version_literal(value: &str) -> Result<&str> {
    unique(&VERSION, value)?
        .map(|m| m.as_str())
        .filter(|v| semver(v))
        .ok_or_else(|| "Expected one version literal.".into())
}

/// A dotted revision such as 1.2.3.4 is one field, not an embedded 1.2.3.
pub(super) fn embedded_version(value: &str) -> Result<Option<&str>> {
    let mut matches = VERSION.find_iter(value).filter_map(|m| {
        let candidate = m.as_str().trim_end_matches('.');
        let before = &value[..m.start()];
        let after = &value[m.end()..];
        let extends_left = before
            .strip_suffix('.')
            .is_some_and(|s| s.ends_with(|c: char| c.is_ascii_digit()));
        let extends_right = after
            .strip_prefix('.')
            .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()));
        (!extends_left
            && !extends_right
            && !after.starts_with(|c: char| c.is_ascii_alphanumeric())
            && semver(candidate))
        .then_some(candidate)
    });
    let first = matches.next();
    if matches.next().is_some() {
        return Err("Multiple possible version targets.".into());
    }
    Ok(first.filter(|v| *v != value.strip_prefix('v').unwrap_or(value)))
}

pub(super) fn release_me(source: &str, version: &str) -> Result<Replacements> {
    let mut edits = Vec::new();
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        if let Some(marker) = RELEASE_ME.find(line) {
            let m = unique(&VERSION, &line[..marker.start()])?
                .ok_or("Missing version before release-me marker.")?;
            edits.push((start + m.start()..start + m.end(), version.into()));
        }
        start += line.len();
    }
    if edits.is_empty() {
        return Err("Missing release-me version marker.".into());
    }
    Ok(edits)
}

pub(super) fn release_please(
    file: &VersionFile,
    source: &str,
    version: &str,
    date: Option<&str>,
) -> Result<Replacements> {
    let mut edits = Vec::new();
    if file.updater == Updater::ReleasePlease {
        let default = match file.path.rsplit('.').next() {
            Some("json") => Some((Updater::Json, "$.version")),
            Some("yaml" | "yml") => Some((Updater::Yaml, "$.version")),
            Some("toml") => Some((Updater::Toml, "$.version")),
            Some("xml") => Some((Updater::Xml, "/*/version")),
            _ => None,
        };
        if let Some((updater, key)) = default
            && let Some(span) = super::structured::optional_span(source, updater, key)?
        {
            edits.push((span, version.into()));
        }
    }
    let parts: Vec<_> = version.split(['.', '+', '-']).take(3).collect();
    let mut block = None;
    let mut block_targets = 0;
    let mut offset = 0;
    let format = file.key.as_deref().unwrap_or("%Y-%m-%d");
    let date_pattern = Regex::new(
        &regex::escape(format)
            .replace("%Y", "[0-9]{4}")
            .replace("%m", "[0-9]{2}")
            .replace("%d", "[0-9]{2}"),
    )
    .map_err(|e| e.to_string())?;
    for line in source.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let mut markers = RELEASE_PLEASE.captures_iter(line);
        let marker = markers.next();
        if markers.next().is_some() {
            return Err("Multiple release-please markers on one line.".into());
        }
        let mut scope = block;
        let mut required = false;
        let mut end = false;
        if let Some(marker) = marker {
            let name = marker.get(2).unwrap().as_str();
            if marker.get(1).is_some() {
                if block.is_some() || name == "end" {
                    return Err("Invalid release-please block start.".into());
                }
                block = Some(name);
                block_targets = 0;
                continue;
            } else if name == "end" {
                if block.is_none() {
                    return Err("Unexpected release-please block end.".into());
                }
                end = true;
            } else {
                scope = Some(name);
                required = true;
            }
        }
        let Some(scope) = scope else { continue };
        let mut replace = |pattern: &Regex, new: &str| -> Result<()> {
            if let Some(m) = unique(pattern, line)? {
                let span = start + m.start()..start + m.end();
                // A shorthand file may also select this token via its default field.
                if !edits.iter().any(|(r, v)| *r == span && v == new) {
                    edits.push((span, new.into()));
                }
                block_targets += 1;
            } else if required {
                return Err(format!("Missing {scope} target on marked line."));
            }
            Ok(())
        };
        match scope {
            "major" => replace(&MAJOR, parts[0])?,
            "minor" => replace(&NUMBER, parts[1])?,
            "patch" => replace(&NUMBER, parts[2])?,
            "version" => replace(&VERSION, version)?,
            "date" | "version-date" => {
                let date =
                    crate::changelog::format_date(date.ok_or("Missing commit date.")?, format)
                        .map_err(|e| e.message)?;
                replace(&date_pattern, &date)?;
                if scope == "version-date" {
                    replace(&VERSION, version)?;
                }
            }
            _ => unreachable!(),
        }
        if end {
            if block_targets == 0 {
                return Err("Missing version in release-please block.".into());
            }
            block = None;
        }
    }
    if block.is_some() {
        return Err("Unclosed release-please block.".into());
    }
    if edits.is_empty() {
        return Err("No release-please version target found.".into());
    }
    Ok(edits)
}
