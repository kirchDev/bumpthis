//! Edit literal fields without reserializing build scripts or project files.
use crate::{Updater, VersionFile};
use bumpthis_core::Diagnostic;
use bumpthis_git::{RootFile, TagFormat, read_root_files, release_tag_commits_for_schemes};
use std::ops::Range;
use std::{collections::BTreeMap, path::Path};

type Result<T> = std::result::Result<T, String>;

#[derive(Default)]
struct Fields {
    versions: Vec<Range<usize>>,
    builds: Vec<Range<usize>>,
}

fn span(source: &str, value: &str) -> Range<usize> {
    let start = value.as_ptr() as usize - source.as_ptr() as usize;
    start..start + value.len()
}

/// Return the byte offset after a Ruby heredoc's terminator.
fn heredoc_end(source: &str) -> Option<usize> {
    let (marker, body) = source.strip_prefix("<<")?.split_once('\n')?;
    let indented = marker.starts_with(['-', '~']);
    let marker = if indented { &marker[1..] } else { marker };
    let delimiter = if let Some(quote @ ('\'' | '"' | '`')) = marker.chars().next() {
        marker[1..].split_once(quote)?.0
    } else {
        let end = marker
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(marker.len());
        &marker[..end]
    };
    if delimiter.is_empty() {
        return None;
    }
    let mut end = source.len() - body.len();
    for line in body.split_inclusive('\n') {
        end += line.len();
        let line = line.trim_end_matches(['\r', '\n']);
        let line = if indented { line.trim_start() } else { line };
        if line == delimiter {
            return Some(end);
        }
    }
    Some(source.len())
}

/// Mask comments, multiline strings and out-of-scope text, keeping byte offsets.
pub(super) fn script_source(source: &str, updater: Updater) -> String {
    let bytes = source.as_bytes();
    let mut clean = bytes.to_vec();
    let hash_comments = matches!(updater, Updater::Podspec | Updater::Elixir | Updater::Bazel);
    let mut depth = 0usize;
    let mut in_allprojects = false;
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let mask = match bytes[i] {
            quote @ (b'\'' | b'"') => {
                i += 1;
                while i < bytes.len() {
                    let c = bytes[i];
                    i += 1;
                    if c == quote {
                        break;
                    }
                    if c == b'\\' && i < bytes.len() {
                        i += 1;
                    }
                }
                bytes[start..i].contains(&b'\n').then_some(b'~')
            }
            b'<' if updater == Updater::Podspec
                && let Some(len) = heredoc_end(&source[i..]) =>
            {
                i += len;
                Some(b'~')
            }
            b'{' if updater == Updater::Gradle => {
                if depth == 0 {
                    let header = clean[..i]
                        .trim_ascii_end()
                        .rsplit(|b| matches!(b, b'\n' | b';'))
                        .next()
                        .unwrap_or_default();
                    in_allprojects = header.trim_ascii_start() == b"allprojects";
                }
                depth += 1;
                i += 1;
                // Give an inline allprojects assignment its own line in the masked source.
                Some(if in_allprojects && depth == 1 {
                    b'\n'
                } else {
                    b' '
                })
            }
            b'}' if updater == Updater::Gradle => {
                depth = depth.saturating_sub(1);
                i += 1;
                if depth == 0 && in_allprojects {
                    in_allprojects = false;
                    Some(b'\n')
                } else {
                    Some(b' ')
                }
            }
            b'/' if !hash_comments && bytes[i..].starts_with(b"/*") => {
                i = source[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |n| i + n + 4);
                Some(b' ')
            }
            b'/' if !hash_comments && bytes[i..].starts_with(b"//") => {
                i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
                Some(b' ')
            }
            b'#' if hash_comments => {
                i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
                Some(b' ')
            }
            _ => {
                i += 1;
                None
            }
        };
        if let Some(mask) = mask.or((depth > usize::from(in_allprojects)).then_some(b' ')) {
            for b in &mut clean[start..i] {
                if *b != b'\n' {
                    *b = mask;
                }
            }
        }
    }
    String::from_utf8(clean).expect("only complete tokens were masked with ASCII")
}

fn script_fields(updater: Updater, source: &str, builds_only: bool) -> Result<Fields> {
    let clean = if updater == Updater::GradleProperties {
        source.to_owned()
    } else {
        script_source(source, updater)
    };
    let pod_version;
    let (version_key, build_key) = match updater {
        Updater::Gradle | Updater::GradleProperties => ("version", None),
        Updater::Android => ("versionName", Some("versionCode")),
        Updater::Xcode => ("MARKETING_VERSION", Some("CURRENT_PROJECT_VERSION")),
        Updater::Podspec => {
            let receiver = clean
                .lines()
                .find_map(|line| {
                    let binding = line
                        .trim()
                        .strip_prefix("Pod::Spec.new")?
                        .trim_start()
                        .strip_prefix("do")?
                        .trim_start()
                        .strip_prefix('|')?;
                    binding.split_once('|').map(|(name, _)| name.trim())
                })
                .ok_or("Expected a Pod::Spec.new block with a spec variable.")?;
            pod_version = format!("{receiver}.version");
            (pod_version.as_str(), None)
        }
        _ => return Err(format!("Unknown mobile updater '{updater:?}'.")),
    };
    let mut fields = Fields::default();
    for line in clean.lines() {
        let line = line.trim();
        let end = line
            .find(|c: char| matches!(c, '=' | '(') || c.is_whitespace())
            .unwrap_or(line.len());
        let key = &line[..end];
        let target = if !builds_only && key == version_key {
            &mut fields.versions
        } else if Some(key) == build_key {
            &mut fields.builds
        } else {
            continue;
        };
        let rest = line[end..].trim_start();
        let rest = match rest.strip_prefix('=') {
            Some(value) => value.trim(),
            None if matches!(updater, Updater::Android | Updater::Gradle) => rest,
            None => return Err(format!("Expected '=' after {key}.")),
        };
        let value = if updater == Updater::GradleProperties {
            rest
        } else {
            rest.strip_suffix(';').unwrap_or(rest).trim_end()
        };
        let inner = match value.as_bytes().first() {
            Some(quote @ (b'"' | b'\'')) if updater != Updater::GradleProperties => value[1..]
                .strip_suffix(*quote as char)
                .ok_or_else(|| format!("Expected quoted {key} literal."))?,
            _ if updater == Updater::Podspec
                || (matches!(updater, Updater::Gradle | Updater::Android)
                    && key == version_key) =>
            {
                return Err(format!("Expected quoted {key} literal."));
            }
            _ => value,
        };
        if Some(key) != build_key
            && (!inner.starts_with(|c: char| c.is_ascii_digit())
                || !inner
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b)))
        {
            return Err(format!("Expected literal {key}, found '{value}'."));
        }
        target.push(span(&clean, inner));
    }
    if builds_only {
        return Ok(fields);
    }
    if fields.versions.is_empty() || (build_key.is_some() && fields.builds.is_empty()) {
        return Err(format!("Missing required {updater:?} version field."));
    }
    // Xcode repeats the same settings for each build configuration.
    if updater != Updater::Xcode && (fields.versions.len() > 1 || fields.builds.len() > 1) {
        return Err(format!("Ambiguous {updater:?} version field."));
    }
    Ok(fields)
}

fn plist_fields(source: &str, builds_only: bool) -> Result<Fields> {
    let doc = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    if builds_only
        && !doc
            .root_element()
            .children()
            .filter(|n| n.has_tag_name("dict"))
            .flat_map(|dict| dict.children())
            .any(|n| n.has_tag_name("key") && n.text() == Some("CFBundleVersion"))
    {
        return Ok(Fields::default());
    }
    let field = |key| {
        super::structured::xml_literal(
            source,
            &doc,
            &format!("/plist/dict/key[.='{key}']/following-sibling::*[1][self::string]"),
            |s| Ok(s.trim()),
        )?
        .ok_or_else(|| format!("Missing plist key {key}."))
    };
    let mut fields = Fields {
        versions: vec![],
        builds: vec![field("CFBundleVersion")?],
    };
    if builds_only {
        return Ok(fields);
    }
    let version = field("CFBundleShortVersionString")?;
    if !source[version.clone()].starts_with(|c: char| c.is_ascii_digit()) {
        return Err("Expected a literal CFBundleShortVersionString.".into());
    }
    fields.versions.push(version);
    Ok(fields)
}

fn fields(updater: Updater, source: &str, builds_only: bool) -> Result<Fields> {
    if updater == Updater::Plist {
        plist_fields(source, builds_only)
    } else {
        script_fields(updater, source, builds_only)
    }
}

/// Read the same paths across local release tags once per tagged commit.
pub(super) fn tagged_builds<'a>(
    root: &Path,
    head: &str,
    files: impl Iterator<Item = &'a VersionFile>,
) -> std::result::Result<BTreeMap<String, u64>, Diagnostic> {
    let counters: BTreeMap<_, _> = files
        .filter(|f| {
            matches!(
                f.updater,
                Updater::Android | Updater::Xcode | Updater::Plist
            )
        })
        .map(|f| (f.path.as_str(), f.updater))
        .collect();
    let mut maxima = BTreeMap::<String, u64>::new();
    if counters.is_empty() {
        return Ok(maxima);
    }

    let config = crate::parse(
        root,
        Some(head),
        &read_root_files(root, head, &crate::NAMES)?,
    )?;
    let mut formats = vec![(
        TagFormat::for_component(None, Some(&config.tag_template))?,
        config.release_scheme(None),
    )];
    for (name, component) in &config.components {
        formats.push((
            TagFormat::for_component(Some(name), Some(&component.tag_template))?,
            config.release_scheme(Some(component)),
        ));
    }
    let paths: Vec<_> = counters.keys().copied().collect();
    for commit in release_tag_commits_for_schemes(
        root,
        formats.iter().map(|(format, scheme)| (format, *scheme)),
    )? {
        for (path, file) in read_root_files(root, &commit, &paths)? {
            let invalid = |reason: &str| {
                super::invalid(
                    &path,
                    format!("Cannot read tagged build number at commit {commit}: {reason}"),
                )
            };
            let RootFile::Regular(bytes) = file else {
                return Err(invalid("Expected a regular version file."));
            };
            let source = str::from_utf8(&bytes).map_err(|e| invalid(&e.to_string()))?;
            let updater = counters[path.as_str()];
            let fields = fields(updater, source, true).map_err(|e| invalid(&e))?;
            for range in fields.builds {
                let number = build_number(updater, &source[range]).map_err(|e| invalid(&e))?;
                let previous = maxima.entry(path.clone()).or_default();
                *previous = (*previous).max(number);
            }
        }
    }
    Ok(maxima)
}

fn build_number(updater: Updater, value: &str) -> Result<u64> {
    let field = match updater {
        Updater::Android => "versionCode",
        Updater::Xcode => "CURRENT_PROJECT_VERSION",
        _ => "CFBundleVersion",
    };
    let invalid = || format!("Expected an unsigned integer for {field}, found '{value}'.");
    if updater == Updater::Android
        && value.contains('_')
        && value.starts_with(|c: char| c.is_ascii_digit())
        && value.ends_with(|c: char| c.is_ascii_digit())
    {
        return value.replace('_', "").parse().map_err(|_| invalid());
    }
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    value.parse().map_err(|_| invalid())
}

fn next_build(mode: &str, version: &str, previous: u64) -> Result<u64> {
    match mode {
        "increment" => previous
            .checked_add(1)
            .ok_or("Build number overflow.".into()),
        "semver" => {
            let core = version.split(['+', '-']).next().unwrap();
            let mut numbers = core.split('.');
            let mut part = |name, max| {
                numbers
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|n| *n <= max)
                    .ok_or_else(|| {
                        format!("SemVer {name} must be in 0..={max} for the build number.")
                    })
            };
            let number =
                part("major", 2099)? * 1_000_000 + part("minor", 999)? * 1000 + part("patch", 999)?;
            if number <= previous {
                return Err(format!(
                    "Derived build number {number} must exceed existing build number {previous}. Use increment mode to advance the counter."
                ));
            }
            Ok(number)
        }
        _ => Err(format!("Unknown build number strategy '{mode}'.")),
    }
}

pub(super) fn replacements(
    updater: Updater,
    source: &str,
    version: &str,
    mode: Option<&str>,
    tagged_build: Option<u64>,
) -> Result<Vec<(Range<usize>, String)>> {
    let fields = fields(updater, source, false)?;
    if mode.is_some() && fields.builds.is_empty() {
        return Err(format!("{updater:?} has no build number strategy."));
    }
    let mode = mode.unwrap_or("increment");
    if !matches!(mode, "increment" | "semver") {
        return Err(format!("Unknown build number strategy '{mode}'."));
    }
    let changed = fields
        .versions
        .iter()
        .any(|r| &source[r.clone()] != version);
    let mut edits: Vec<_> = fields
        .versions
        .into_iter()
        .map(|r| (r, version.to_owned()))
        .collect();
    let previous = fields.builds.iter().try_fold(0, |max, r| {
        build_number(updater, &source[r.clone()]).map(|n| n.max(max))
    })?;
    if let Some(tagged_build) = tagged_build
        && !fields.builds.is_empty()
        && changed
    {
        let build = next_build(mode, version, previous.max(tagged_build))?;
        if updater == Updater::Android && build > 2_100_000_000 {
            return Err("Android versionCode exceeds 2100000000.".into());
        }
        edits.extend(fields.builds.into_iter().map(|r| (r, build.to_string())));
    } else {
        edits.extend(
            fields
                .builds
                .into_iter()
                .map(|r| (r.clone(), source[r].into())),
        );
    }
    Ok(edits)
}
