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
        Updater::R => r"(?m)^Version:[ \t]*([0-9]+(?:[.-][0-9]+)+)[ \t]*\r?$".into(),
        Updater::Ocaml if file.path.ends_with("dune-project") => {
            r"(?m)^\(version[ \t]+(<version>)\)".into()
        }
        Updater::Ocaml => r#"(?m)^version:[ \t]*"(<version>)""#.into(),
        Updater::Bazel => {
            return scoped(
                source,
                r"(?ms)^module\s*\(([^)]*)\)",
                r#"(?:^|,)\s*version\s*=\s*["'](<version>)["']"#,
            );
        }
        Updater::Elixir
            if source
                .lines()
                .any(|line| line.trim_start().starts_with("@version ")) =>
        {
            r#"(?m)^[ \t]*@version[ \t]+"(<version>)""#.into()
        }
        Updater::Elixir => {
            return scoped(
                source,
                r"(?ms)^[ \t]*defp?\s+project(?:\(\))?\s*(?:do|,\s*do:)\s*\[([^\]]*)\]",
                r#"(?:^|,)\s*version:\s*"(<version>)""#,
            );
        }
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

fn scoped(source: &str, block: &str, pattern: &str) -> Result<Range<usize>> {
    let block = unique(source, block)?;
    let field = unique(&source[block.clone()], pattern)?;
    Ok(block.start + field.start..block.start + field.end)
}

type Changes = Vec<(Range<usize>, String)>;

pub(super) fn replacements(file: &VersionFile, source: &str, version: &str) -> Result<Changes> {
    let pattern = match file.updater {
        Updater::Expo | Updater::Sfdx => return mobile::changes(file, source, version),
        Updater::Dart => {
            let span = unique(
                source,
                r#"(?m)^version:[ \t]*["']?(<version>)["']?[ \t]*(?:#.*)?\r?$"#,
            )?;
            let old = &source[span.clone()];
            let new = if let Some((_, build)) = version.split_once('+') {
                build
                    .parse::<u64>()
                    .map_err(|_| "Expected a numeric Dart build number.")?;
                version.to_owned()
            } else if let Some((base, build)) = old.split_once('+') {
                if base == version {
                    old.to_owned()
                } else {
                    let build = build
                        .parse::<u64>()
                        .ok()
                        .and_then(|b| b.checked_add(1))
                        .ok_or("Expected a numeric Dart build number.")?;
                    format!("{version}+{build}")
                }
            } else {
                version.to_owned()
            };
            return Ok(vec![(span, new)]);
        }
        Updater::KrmBlueprint => r#"\bcnrm/[^\s"']+/v(<version>)"#,
        Updater::TerraformModule => {
            r#"(?m)^[ \t]*module_name[ \t]*=[ \t]*"[^"\r\n]*/v(<version>)""#
        }
        _ => unreachable!(),
    };
    let regex = Regex::new(&pattern.replace("<version>", VERSION)).unwrap();
    let changes: Changes = regex
        .captures_iter(source)
        .map(|c| (c.get(1).unwrap().range(), version.to_owned()))
        .collect();
    if changes.is_empty() {
        return Err("Missing module version.".into());
    }
    Ok(changes)
}

mod mobile;
