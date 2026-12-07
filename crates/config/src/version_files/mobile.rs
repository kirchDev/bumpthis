//! Edit literal fields without reserializing build scripts or project files.
use crate::{Updater, VersionFile};
use bumpthis_core::Diagnostic;
use bumpthis_git::{RootFile, TagFormat, read_root_files, release_tag_commits};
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

/// Keep byte offsets stable while removing script comments from consideration.
pub(super) fn uncomment(source: &str, ruby: bool) -> String {
    let bytes = source.as_bytes();
    let mut clean = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        match bytes[i] {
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
                // A multiline string may contain lines resembling assignments.
                if bytes[start..i].contains(&b'\n') {
                    for byte in &mut clean[start..i] {
                        if *byte != b'\n' {
                            *byte = b'~';
                        }
                    }
                }
                continue;
            }
            b'/' if !ruby && bytes[i..].starts_with(b"/*") => {
                i = source[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |n| i + n + 4);
            }
            b'/' if !ruby && bytes[i..].starts_with(b"//") => {
                i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
            }
            b'#' if ruby => i = source[i..].find('\n').map_or(bytes.len(), |n| i + n),
            _ => {
                i += 1;
                continue;
            }
        }
        for b in &mut clean[start..i] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    }
    String::from_utf8(clean).expect("only complete comments were replaced with ASCII")
}

fn script_fields(updater: Updater, source: &str, builds_only: bool) -> Result<Fields> {
    let clean = if updater == Updater::GradleProperties {
        source.to_owned()
    } else {
        uncomment(source, updater == Updater::Podspec)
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
            .find(|c: char| c == '=' || c.is_whitespace())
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
        if !inner.starts_with(|c: char| c.is_ascii_digit())
            || !inner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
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
            ) && matches!(f.key.as_deref(), None | Some("increment"))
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
    let mut formats = vec![TagFormat::for_component(None, Some(&config.tag_template))?];
    for (name, component) in &config.components {
        formats.push(TagFormat::for_component(
            Some(name),
            Some(&component.tag_template),
        )?);
    }
    let paths: Vec<_> = counters.keys().copied().collect();
    for commit in release_tag_commits(root, &formats)? {
        for (path, file) in read_root_files(root, &commit, &paths)? {
            let RootFile::Regular(bytes) = file else {
                continue;
            };
            let Ok(source) = str::from_utf8(&bytes) else {
                continue;
            };
            let Ok(fields) = fields(counters[path.as_str()], source, true) else {
                continue;
            };
            for range in fields.builds {
                let digits = &source[range];
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let number = digits.parse::<u64>().map_err(|_| {
                    super::invalid(
                        &path,
                        format!("Tagged build number overflows at commit {commit}."),
                    )
                })?;
                let previous = maxima.entry(path.clone()).or_default();
                *previous = (*previous).max(number);
            }
        }
    }
    Ok(maxima)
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
                    "Derived build number {number} must exceed existing build number {previous}."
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
        source[r.clone()]
            .parse::<u64>()
            .map(|n| n.max(max))
            .map_err(|_| "Expected an unsigned integer build number.")
    })?;
    if let Some(tagged_build) = tagged_build
        && !fields.builds.is_empty()
        && changed
    {
        let previous = if mode == "increment" {
            previous.max(tagged_build)
        } else {
            previous
        };
        let build = next_build(mode, version, previous)?;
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
