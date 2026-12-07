//! Locate literal version fields without reformatting source files.
use super::Result;
use crate::{Updater, VersionFile};
use regex::Regex;
use std::ops::Range;

const VERSION: &str = r"[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?(?:\+[A-Za-z0-9.-]+)?";

fn key(file: &VersionFile, default: Option<&str>) -> Result<String> {
    file.key
        .as_deref()
        .or(default)
        .filter(|s| !s.is_empty())
        .map(regex::escape)
        .ok_or_else(|| format!("{:?} needs a key.", file.updater))
}

fn unique(text: &str, pattern: &str) -> Result<Range<usize>> {
    let regex = Regex::new(&pattern.replace("<version>", VERSION)).map_err(|e| e.to_string())?;
    let mut matches = regex.captures_iter(text);
    let span = matches
        .next()
        .ok_or("Missing literal version field.")?
        .get(1)
        .unwrap()
        .range();
    if matches.next().is_some() {
        return Err("Ambiguous literal version field.".into());
    }
    Ok(span)
}

pub(super) fn literal(file: &VersionFile, source: &str) -> Result<Range<usize>> {
    let pattern = match file.updater {
        Updater::Go => format!(
            r#"(?m)^[ \t]*(?:(?:const|var)[ \t]+)?{}(?:[ \t]+string)?[ \t]*=[ \t]*"(<version>)""#,
            key(file, Some("Version"))?
        ),
        Updater::GemfileLock => {
            format!(r"(?m)^ {{4}}{} \((<version>)\)[ \t]*\r?$", key(file, None)?)
        }
        Updater::Ruby => r#"(?m)^[ \t]*VERSION[ \t]*=[ \t]*["'](<version>)["']"#.into(),
        Updater::Python if file.path.ends_with("setup.cfg") => {
            let section = Regex::new(r"(?m)^\[metadata\][ \t]*\r?$")
                .unwrap()
                .find(source)
                .ok_or("Missing metadata section.")?;
            let rest = &source[section.end()..];
            let end = rest.find("\n[").unwrap_or(rest.len());
            let span = unique(
                &rest[..end],
                r"(?m)^[ \t]*version[ \t]*=[ \t]*(<version>)[ \t]*(?:[#;].*)?\r?$",
            )?;
            return Ok(section.end() + span.start..section.end() + span.end);
        }
        Updater::Python if file.path.ends_with("setup.py") => {
            r#"(?m)(?:^[ \t]*|[(,][ \t]*)version[ \t]*=[ \t]*["'](<version>)["']"#.into()
        }
        Updater::Python => r#"(?m)^[ \t]*__version__[ \t]*=[ \t]*["'](<version>)["']"#.into(),
        _ => unreachable!("only source formats use literal selectors"),
    };
    unique(source, &pattern)
}
