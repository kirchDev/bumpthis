use crate::{Config, Updater, VersionFile, file_text, version_files::presets};
use bumpthis_core::{Diagnostic, ReleaseVersion, TargetVersion, VersionTarget};
use bumpthis_git::{RootFile, TagFormat, reachable_tags_at};
use std::{collections::BTreeMap, path::Path};

fn at(dir: &Path, file: &str) -> String {
    dir.strip_prefix(".")
        .unwrap_or(dir)
        .join(file)
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

pub(crate) fn check_paths(dir: &Path) -> [String; 2] {
    ["go.mod", "debian/changelog"].map(|file| at(dir, file))
}

pub(crate) fn add_manifest_fields(
    config: &Config,
    root: &Path,
    head: &str,
    files: &mut BTreeMap<String, Vec<VersionFile>>,
) -> Result<(), Diagnostic> {
    let paths = config
        .components
        .values()
        .map(|component| component.path.as_path())
        .chain(config.components.is_empty().then_some(Path::new(".")))
        .flat_map(|dir| ["pom.xml", "Chart.yaml", "manifest.json"].map(|name| at(dir, name)))
        .collect();
    for (path, tracked) in crate::manifest_files(root, Some(head), &paths)? {
        if files.contains_key(&path) {
            continue;
        }
        let file = if path.rsplit('/').next() == Some("manifest.json") {
            let chrome = file_text(&path, &tracked)
                .ok()
                .and_then(|source| serde_json::from_str::<serde_json::Value>(source).ok())
                .is_some_and(|json| matches!(json["manifest_version"].as_u64(), Some(2 | 3)));
            if !chrome {
                continue;
            }
            presets::file(path.clone(), Updater::Json, Some("$.version"))
        } else {
            presets::manifest(&path).unwrap()
        };
        let target = super::file_target(&file).unwrap();
        let Some(owner) = super::file_owner(config, &file) else {
            continue;
        };
        if super::settings(config, owner, target).is_some_and(|s| !s.enabled) {
            continue;
        }
        files.insert(
            path,
            vec![VersionFile {
                component: config
                    .components
                    .contains_key(owner)
                    .then(|| owner.to_owned()),
                ..file
            }],
        );
    }
    Ok(())
}

fn tag_format(config: &Config, name: &str) -> Result<TagFormat, Diagnostic> {
    let component = config.components.get(name);
    TagFormat::for_component(
        component.map(|c| c.name.as_str()),
        Some(component.map_or(&config.tag_template, |c| &c.tag_template)),
    )
}

pub(super) fn check_go(
    config: &Config,
    dir: &Path,
    path: &str,
    file: Option<&RootFile>,
    result: &mut TargetVersion,
) -> Result<(), Diagnostic> {
    let Some(value) = &result.version else {
        return Ok(());
    };
    let module = file
        .and_then(|file| file_text(path, file).ok())
        .and_then(|source| {
            source.lines().find_map(|line| {
                let mut words = line.split("//").next()?.split_whitespace();
                if words.next()? != "module" {
                    return None;
                }
                words.next().map(|p| p.trim_matches(['"', '`']))
            })
        });
    let Some(module) = module else {
        result.block(
            &format!("{path} has no readable module directive."),
            "Set a module directive in the tracked module file.",
        );
        return Ok(());
    };
    let major = value.split('.').next().unwrap();
    let corrected = go_module_path(module, major);
    let module_dir = dir.strip_prefix(".").unwrap_or(dir);
    let tag_dir = if !matches!(major, "v0" | "v1") && module_dir.ends_with(major) {
        module_dir.parent().unwrap()
    } else {
        module_dir
    };
    let expected_template = at(tag_dir, "v{version}");
    let format = tag_format(config, &result.component)?;
    let actual = format.tag(&result.main_version);
    let expected = at(tag_dir, value);
    let mut reasons = Vec::new();
    let mut fixes = Vec::new();
    if module != corrected {
        reasons.push(format!("{path} declares `module {module}`."));
        fixes.push(format!("Use `module {corrected}` and update its imports."));
    }
    if format.tag("{version}") != expected_template {
        reasons.push(format!(
            "Go cannot resolve configured tag '{actual}' as '{expected}'."
        ));
        fixes.push(format!("Use `tag-template = \"{expected_template}\"`."));
    }
    if value.strip_prefix('v') != Some(result.main_version.as_str()) {
        reasons.push(format!("Go derives its module version from the release tag, so '{actual}' cannot represent '{value}'."));
        fixes.push(
            "Use a main version Go can resolve directly and remove the Go channel mapping.".into(),
        );
    }
    if !reasons.is_empty() {
        result.block(&reasons.join(" "), &fixes.join(" "));
    }
    Ok(())
}

fn go_module_path(module: &str, major: &str) -> String {
    let gopkg = module.starts_with("gopkg.in/");
    let (path, unstable) = if gopkg {
        module
            .strip_suffix("-unstable")
            .map_or((module, ""), |p| (p, "-unstable"))
    } else {
        (module, "")
    };
    let path_without_major = [".v", "/v"]
        .into_iter()
        .find_map(|sep| {
            let (prefix, suffix) = path.rsplit_once(sep)?;
            (!suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (!gopkg && b == b'.'))
                && (sep == "/v" || gopkg))
                .then_some(prefix)
        })
        .unwrap_or(path);
    if gopkg {
        format!("{path_without_major}.{major}{unstable}")
    } else if matches!(major, "v0" | "v1") {
        path_without_major.to_owned()
    } else {
        format!("{path_without_major}/{major}")
    }
}

pub(super) fn check_debian(path: &str, file: Option<&RootFile>, result: &mut TargetVersion) {
    let Some(upstream) = &result.version else {
        return;
    };
    let previous = file
        .and_then(|file| file_text(path, file).ok())
        .and_then(|source| source.lines().find(|line| !line.trim().is_empty()))
        .and_then(|line| line.split_once(" ("))
        .and_then(|(_, tail)| tail.split_once(')').map(|(version, _)| version))
        .filter(|version| !version.is_empty());
    let Some(previous) = previous else {
        result.block(
            &format!("{path} has no readable changelog version."),
            "Record the current package version in the tracked Debian changelog.",
        );
        return;
    };
    let (epoch, rest) = previous
        .find(':')
        .map_or(("", previous), |i| previous.split_at(i + 1));
    let revision = if rest.contains('-') { "-1" } else { "" };
    let value = format!("{epoch}{upstream}{revision}");
    result.suggestion = Some(format!("Use {value} in the next stanza of {path}."));
    result.version = Some(value);
}

pub(super) fn check_nuget(
    root: &Path,
    head: &str,
    config: &Config,
    result: &mut TargetVersion,
) -> Result<(), Diagnostic> {
    let Some(version) = &result.version else {
        return Ok(());
    };
    let format = tag_format(config, &result.component)?;
    let base = version.split('+').next().unwrap();
    if let Some(other) = reachable_tags_at(root, head)?.into_iter().find(|tag| {
        let Some(previous) = format.version_text(tag) else {
            return false;
        };
        if previous == result.main_version {
            return false;
        }
        let Some(prior) =
            ReleaseVersion::parse(previous).or_else(|| ReleaseVersion::parse_preview(previous))
        else {
            return false;
        };
        let prior = super::render_one(config, &result.component, VersionTarget::Nuget, &prior);
        prior.and_then(|prior| prior.version).is_some_and(|prior| {
            (version.contains('+') || prior.contains('+')) && prior.split('+').next() == Some(base)
        })
    }) {
        result.block(
            &format!("NuGet drops build metadata, so this version and tag '{other}' both resolve to {base}."),
            "Choose a distinct SemVer release version or configure a compatible channel mapping.",
        );
    }
    Ok(())
}
