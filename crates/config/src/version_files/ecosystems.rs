//! Locate literal version fields without reformatting source files.
use super::Result;
use crate::{Updater, VersionFile};
use regex::Regex;
use std::ops::Range;

const PYTHON_VERSION: &str = r"(?i:v?(?:[0-9]+!)?[0-9]+(?:\.[0-9]+)*(?:[-_.]?(?:a|b|c|rc|alpha|beta|pre|preview)[-_.]?[0-9]*)?(?:-[0-9]+|[-_.]?(?:post|rev|r)[-_.]?[0-9]*)?(?:[-_.]?dev[-_.]?[0-9]*)?(?:\+[a-z0-9]+(?:[-_.][a-z0-9]+)*)?)";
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
    let regex = Regex::new(
        &pattern
            .replace("<python>", PYTHON_VERSION)
            .replace("<version>", VERSION),
    )
    .map_err(|e| e.to_string())?;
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
            r"(?m)^\(version[ \t]+([a-zA-Z0-9.+_~:-]+)\)".into()
        }
        Updater::Ocaml => r#"(?m)^version:[ \t]*"([a-zA-Z0-9.+_~:-]+)""#.into(),
        Updater::Bazel | Updater::Elixir => return script_version(file.updater, source),
        Updater::Go => {
            if source.contains('`') {
                return Err("Unsupported raw Go string in version file.".into());
            }
            let clean = super::mobile::script_source(source, Updater::Go);
            let name = key(file, Some("Version"))?;
            let span = unique(
                &clean,
                &format!(
                    r#"(?m)^[ \t]*(?:const|var)[ \t]+{name}(?:[ \t]+string)?[ \t]*=[ \t]*"(<version>)"[ \t]*;?[ \t]*\r?$"#
                ),
            )?;
            if !top_level(&clean[..span.start - 1]) {
                return Err("Expected a package-level Go declaration.".into());
            }
            return Ok(span);
        }
        Updater::GemfileLock => {
            format!(
                r"(?m)^ {{4}}{} \(([0-9]+(?:\.[0-9A-Za-z]+)*)(?:-[A-Za-z0-9_][A-Za-z0-9_.-]*)?\)[ \t]*\r?$",
                key(file, None)?
            )
        }
        Updater::Ruby => {
            let field = if file.path.ends_with(".gemspec") {
                r"[A-Za-z_][A-Za-z0-9_]*\.version"
            } else {
                "VERSION"
            };
            format!(
                r#"(?m)^[ \t]*{field}[ \t]*=[ \t]*["']([0-9]+(?:\.[0-9A-Za-z]+)*(?:[-+][A-Za-z0-9.+-]+)?)["']"#
            )
        }
        Updater::Python if file.path.ends_with("setup.cfg") => {
            let section = Regex::new(r"(?m)^\[metadata\][ \t]*\r?$")
                .unwrap()
                .find(source)
                .ok_or("Missing metadata section.")?;
            let rest = &source[section.end()..];
            let end = rest.find("\n[").unwrap_or(rest.len());
            let span = unique(
                &rest[..end],
                r"(?m)^[ \t]*version[ \t]*=[ \t]*(<python>)[ \t]*\r?$",
            )?;
            return Ok(section.end() + span.start..section.end() + span.end);
        }
        Updater::Python if file.path.ends_with("setup.py") => {
            r#"(?m)(?:^[ \t]*|[(,][ \t]*)version[ \t]*=[ \t]*["'](<python>)["']"#.into()
        }
        Updater::Python => {
            r#"(?m)^[ \t]*__version__[ \t]*=[ \t]*["'](<python>)["'][ \t]*(?:#.*)?\r?$"#.into()
        }
        _ => unreachable!("only source formats use literal selectors"),
    };
    unique(source, &pattern)
}

// Tokenize strings as a unit so their commas and delimiters have no structural effect.
fn tokens() -> &'static Regex {
    static TOKENS: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r#"(?s)"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[()\[\]{},]"#).unwrap()
    });
    &TOKENS
}

fn top_level(source: &str) -> bool {
    let mut depth = 0i64;
    for token in tokens().find_iter(source) {
        match token.as_str() {
            "{" | "[" | "(" => depth += 1,
            "}" | "]" | ")" => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

fn script_version(updater: Updater, source: &str) -> Result<Range<usize>> {
    if source.contains("\"\"\"") || source.contains("'''") {
        return Err("Unsupported multiline string in version file.".into());
    }
    let clean = super::mobile::script_source(source, updater);
    let (head, field) = if updater == Updater::Bazel {
        (
            r"(?m)^[ \t]*module\s*\(",
            r#"^\s*version\s*=\s*["'](<version>)["']\s*$"#,
        )
    } else {
        if clean.lines().any(|line| {
            line.trim_start().starts_with("@version")
                && line.trim_start()["@version".len()..].starts_with(char::is_whitespace)
        }) {
            return unique(
                &clean,
                r#"(?m)^[ \t]*@version[ \t]+"(<version>)"[ \t]*\r?$"#,
            );
        }
        (
            r"(?m)^[ \t]*defp?\s+project(?:\(\))?\s*(?:do|,\s*do:)\s*\[",
            r#"^\s*version:\s*"(<version>)"\s*$"#,
        )
    };
    let head = Regex::new(head).unwrap();
    let mut blocks = head.find_iter(&clean);
    let block = blocks
        .next()
        .ok_or("Missing project or module declaration.")?;
    if blocks.next().is_some() {
        return Err("Ambiguous project or module declaration.".into());
    }
    let mut stack = vec![if updater == Updater::Bazel { ")" } else { "]" }];
    let field = Regex::new(&field.replace("<version>", VERSION)).unwrap();
    let mut start = block.end();
    let mut found = None;
    for token in tokens().find_iter(&clean[start..]) {
        let end = block.end() + token.start();
        let symbol = token.as_str();
        if stack.len() == 1 && (symbol == "," || Some(&symbol) == stack.last()) {
            if let Some(value) = field.captures(&clean[start..end]).and_then(|c| c.get(1))
                && found
                    .replace(start + value.start()..start + value.end())
                    .is_some()
            {
                return Err("Ambiguous version field.".into());
            }
            start = end + 1;
        }
        match symbol {
            "(" => stack.push(")"),
            "[" => stack.push("]"),
            "{" => stack.push("}"),
            ")" | "]" | "}" => {
                if stack.pop() != Some(symbol) {
                    return Err("Unbalanced project declaration.".into());
                }
                if stack.is_empty() {
                    return found.ok_or_else(|| "Missing literal version field.".into());
                }
            }
            _ => {}
        }
    }
    Err("Unterminated project declaration.".into())
}

/// KRM attribution is a single annotation on the resource's metadata.
pub(super) fn blueprint_span(source: &str) -> Result<Range<usize>> {
    let yaml: yaml_serde::Value = yaml_serde::from_str(source).map_err(|e| e.to_string())?;
    let doc = serde_json::to_value(yaml).map_err(|e| e.to_string())?;
    let path = serde_json_path::JsonPath::parse(
        "$.metadata.annotations['cnrm.cloud.google.com/blueprint']",
    )
    .unwrap();
    let node = path
        .query_located(&doc)
        .exactly_one()
        .map_err(|_| "Missing KRM attribution annotation.")?;
    let value = node
        .node()
        .as_str()
        .ok_or("Expected a literal blueprint attribution.")?;
    let version = value
        .strip_prefix("cnrm/")
        .and_then(|v| v.rsplit_once("/v"))
        .filter(|(name, version)| !name.is_empty() && super::semver(version))
        .map(|(_, version)| version)
        .ok_or("Invalid blueprint attribution version.")?;
    let token = super::structured::yaml(source, node.location())?;
    let literal = super::structured::literal(source, token, value)?;
    Ok(literal.end - version.len()..literal.end)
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
        Updater::KrmBlueprint => return Ok(vec![(blueprint_span(source)?, version.to_owned())]),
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
