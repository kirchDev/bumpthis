//! Edit literal fields without reserializing build scripts or project files.
use super::Editor;
use std::ops::Range;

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
fn uncomment(source: &str, ruby: bool) -> String {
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

fn script_fields(updater: &str, source: &str) -> Result<Fields> {
    let clean = if updater == "gradle-properties" {
        source.to_owned()
    } else {
        uncomment(source, updater == "podspec")
    };
    let (version_key, build_key) = match updater {
        "gradle" | "gradle-properties" => ("version", None),
        "android" => ("versionName", Some("versionCode")),
        "xcode" => ("MARKETING_VERSION", Some("CURRENT_PROJECT_VERSION")),
        "podspec" => (".version", None),
        _ => return Err(format!("Unknown mobile updater '{updater}'.")),
    };
    let mut fields = Fields::default();
    for line in clean.lines() {
        let line = line.trim();
        let end = line
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(line.len());
        let key = &line[..end];
        let target = if key == version_key || (updater == "podspec" && key.ends_with(".version")) {
            &mut fields.versions
        } else if Some(key) == build_key {
            &mut fields.builds
        } else {
            continue;
        };
        let rest = line[end..].trim_start();
        let rest = match rest.strip_prefix('=') {
            Some(value) => value.trim(),
            None if matches!(updater, "android" | "gradle") => rest,
            None => return Err(format!("Expected '=' after {key}.")),
        };
        let value = rest.strip_suffix(';').unwrap_or(rest).trim_end();
        let inner = match value.as_bytes().first() {
            Some(quote @ (b'"' | b'\'')) if updater != "gradle-properties" => value[1..]
                .strip_suffix(*quote as char)
                .ok_or_else(|| format!("Expected quoted {key} literal."))?,
            _ if updater == "podspec"
                || (matches!(updater, "gradle" | "android") && key == version_key) =>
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
    if fields.versions.is_empty() || (build_key.is_some() && fields.builds.is_empty()) {
        return Err(format!("Missing required {updater} version field."));
    }
    // Xcode repeats the same settings for each build configuration.
    if updater != "xcode" && (fields.versions.len() > 1 || fields.builds.len() > 1) {
        return Err(format!("Ambiguous {updater} version field."));
    }
    Ok(fields)
}

fn plist_fields(source: &str) -> Result<Fields> {
    let doc = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let dict = root
        .first_element_child()
        .filter(|n| root.has_tag_name("plist") && n.has_tag_name("dict"))
        .ok_or("Expected a plist dictionary.")?;
    let mut fields = Fields::default();
    let mut elements = dict.children().filter(|n| n.is_element());
    while let Some(key) = elements.next() {
        let value = elements.next().ok_or("Missing plist dictionary value.")?;
        if !key.has_tag_name("key") {
            return Err("Expected a plist dictionary key.".into());
        }
        let target = match key.text() {
            Some("CFBundleShortVersionString") => &mut fields.versions,
            Some("CFBundleVersion") => &mut fields.builds,
            _ => continue,
        };
        let node = value
            .first_child()
            .filter(|n| value.has_tag_name("string") && n.is_text() && n.next_sibling().is_none())
            .ok_or("Expected a literal plist version string.")?;
        let range = node.range();
        if !target.is_empty() || Some(&source[range.clone()]) != node.text() {
            return Err("Expected a unique literal plist version string.".into());
        }
        target.push(range);
    }
    if fields.versions.is_empty() || fields.builds.is_empty() {
        return Err("Expected CFBundleShortVersionString and CFBundleVersion.".into());
    }
    Ok(fields)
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

pub(super) fn update(
    updater: &str,
    source: &str,
    version: &str,
    mode: Option<&str>,
) -> Result<String> {
    let fields = if updater == "plist" {
        plist_fields(source)?
    } else {
        script_fields(updater, source)?
    };
    if mode.is_some() && fields.builds.is_empty() {
        return Err(format!("{updater} has no build number strategy."));
    }
    let mut edit = Editor {
        source,
        replacements: vec![],
    };
    for range in fields.versions {
        if &source[range.clone()] != version {
            edit.replacements.push((range, version.into()));
        }
    }
    if !fields.builds.is_empty() {
        let previous = fields
            .builds
            .iter()
            .map(|r| {
                source[r.clone()]
                    .parse::<u64>()
                    .map_err(|_| "Expected an unsigned integer build number.")
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let previous = *previous.iter().max().unwrap();
        if !edit.replacements.is_empty() {
            let build = next_build(mode.unwrap_or("increment"), version, previous)?;
            if updater == "android" && build > 2_100_000_000 {
                return Err("Android versionCode exceeds 2100000000.".into());
            }
            for range in fields.builds {
                edit.replacements.push((range, build.to_string()));
            }
        }
    }
    Ok(edit.finish().unwrap_or_else(|| source.into()))
}
#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! fixture {
        ($updater:literal, $name:literal) => {{
            let before = include_str!(concat!("../../tests/fixtures/mobile/before/", $name));
            let after = include_str!(concat!("../../tests/fixtures/mobile/after/", $name));
            assert_eq!(update($updater, before, "1.5.0", None).unwrap(), after);
        }};
    }

    #[test]
    fn mobile_dsl_literals() {
        fixture!("android", "build.gradle");
        fixture!("android", "build.gradle.kts");
        for (old, new) in [
            ("version '1.4.0'", "version '1.5.0'"),
            ("version = \"1.4.0\"", "version = \"1.5.0\""),
        ] {
            assert_eq!(update("gradle", old, "1.5.0", None).unwrap(), new);
        }
    }

    #[test]
    fn mobile_apple_files() {
        fixture!("xcode", "project.pbxproj");
        fixture!("plist", "Info.plist");
        fixture!("podspec", "Example.podspec");
    }

    #[test]
    fn mobile_gradle_properties() {
        let before = include_str!("../../tests/fixtures/mobile/before/gradle.properties");
        let after = include_str!("../../tests/fixtures/mobile/after/gradle.properties");
        assert_eq!(
            update("gradle-properties", before, "1.5.0", None).unwrap(),
            after
        );
    }
}
