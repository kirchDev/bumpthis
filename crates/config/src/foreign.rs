//! Import declarative release settings without loading external code.
use super::{Config, Files, RootFile, file_text};
use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{StableVersion, TagFormat};
use serde_json::{Map, Value};

mod release_me;
mod release_please;
const RP_CONFIG: &str = "release-please-config.json";
const MANIFEST: &str = ".release-please-manifest.json";

pub(crate) const NAMES: &[&str] = &[
    RP_CONFIG,
    MANIFEST,
    release_me::SOURCE,
    ".releaserc",
    ".releaserc.json",
    ".releaserc.yaml",
    ".releaserc.yml",
    "package.json",
    ".releaserc.js",
    ".releaserc.cjs",
    ".releaserc.mjs",
    ".releaserc.ts",
    ".releaserc.cts",
    ".releaserc.mts",
    "release.config.js",
    "release.config.cjs",
    "release.config.mjs",
    "release.config.ts",
    "release.config.cts",
    "release.config.mts",
];

pub(crate) fn names(source: Option<&str>) -> Result<Vec<&'static str>, Diagnostic> {
    match source {
        None => Ok(NAMES.to_vec()),
        Some(RP_CONFIG | MANIFEST) => Ok(vec![RP_CONFIG, MANIFEST]),
        Some(name) => NAMES
            .iter()
            .copied()
            .find(|&n| n == name)
            .map(|n| vec![n])
            .ok_or_else(|| invalid(name, "unrecognised release configuration source")),
    }
}

// Compare only the release configuration inside a package manifest.
pub(crate) fn sources(mut files: Files) -> Files {
    if let Some(RootFile::Regular(bytes)) = files.get("package.json")
        && let Ok(package) = serde_json::from_slice::<Value>(bytes)
    {
        if let Some(release) = package.get("release") {
            files.insert(
                "package.json".into(),
                RootFile::Regular(release.to_string().into_bytes()),
            );
        } else {
            files.remove("package.json");
        }
    }
    files
}

fn invalid(name: &str, message: impl ToString) -> Diagnostic {
    Diagnostic::new(
        "config.invalid_document",
        message.to_string(),
        "Correct the release configuration or specify its settings in bumpthis.toml.",
    )
    .at(Location::File(name.into()))
}

fn object<'a>(
    name: &str,
    key: &str,
    value: &'a Value,
) -> Result<&'a Map<String, Value>, Diagnostic> {
    value
        .as_object()
        .ok_or_else(|| invalid(name, format!("{key}: expected an object")))
}

fn plain_release_branch(value: &Value) -> bool {
    if value.is_string() {
        return true;
    }
    value.as_object().is_some_and(|branch| {
        branch.get("name").is_some_and(Value::is_string)
            && branch
                .keys()
                .all(|key| matches!(key.as_str(), "name" | "channel"))
    })
}

fn default_analysis(value: &Value) -> bool {
    const ANALYZER: &str = "@semantic-release/commit-analyzer";
    let Some(plugins) = value.as_array() else {
        return false;
    };
    let mut has_analyzer = false;
    for plugin in plugins {
        let name = match plugin.as_array().map(Vec::as_slice) {
            Some([name]) => name.as_str(),
            Some([name, options]) if options.as_object().is_some_and(Map::is_empty) => {
                name.as_str()
            }
            _ => plugin.as_str(),
        };
        match name {
            Some(ANALYZER) => has_analyzer = true,
            Some(
                "@semantic-release/release-notes-generator"
                | "@semantic-release/npm"
                | "@semantic-release/github",
            ) => {}
            _ => return false,
        }
    }
    has_analyzer
}

pub(crate) fn parse(
    root: &std::path::Path,
    revision: Option<&str>,
    files: &Files,
) -> Result<Config, Diagnostic> {
    let candidates: Vec<_> = files
        .keys()
        .filter(|name| !(name.as_str() == MANIFEST && files.contains_key(RP_CONFIG)))
        .cloned()
        .collect();
    if candidates.len() > 1 {
        return Err(Diagnostic::new(
            "config.multiple_files",
            format!(
                "multiple release configuration sources: {}",
                candidates.join(", ")
            ),
            "Select one configuration filename with --config-source, or supply bumpthis.toml.",
        )
        .at(Location::File(candidates[0].clone())));
    }
    if files.contains_key(RP_CONFIG) || files.contains_key(MANIFEST) {
        return release_please::import(files, root, revision);
    }
    let (name, data) = files
        .first_key_value()
        .expect("nonempty foreign configuration");
    if name.starts_with("release.config.")
        || matches!(
            name.rsplit('.').next(),
            Some("js" | "cjs" | "mjs" | "ts" | "cts" | "mts")
        )
    {
        return Err(Diagnostic::new("config.unsupported_source",
            "An executable release configuration can change the version and cannot be imported statically.",
            "Describe the release rules in a declarative configuration file.").at(Location::File(name.clone())));
    }
    let text = file_text(name, data)?;
    if name == release_me::SOURCE {
        let head = if revision.is_none() {
            bumpthis_git::head_commit(root)?
        } else {
            None
        };
        return release_me::import(text, root, revision.or(head.as_deref()));
    }
    let doc: Value = match name.as_str() {
        ".releaserc" | ".releaserc.yaml" | ".releaserc.yml" => {
            serde_yaml_ng::from_str(text).map_err(|e| invalid(name, e))?
        }
        _ => serde_json::from_str(text).map_err(|e| invalid(name, e))?,
    };
    let settings = object(name, "release configuration", &doc)?;
    let mut config = Config {
        initial_version: StableVersion::parse("1.0.0").unwrap(),
        ..Config::default()
    };
    config.rules.breaking_as_minor_before_one = false;
    if let Some(value) = settings.get("tagFormat") {
        let template = value
            .as_str()
            .ok_or_else(|| invalid(name, "tagFormat: expected a string"))?;
        if template.contains("<%") {
            return Err(invalid(
                name,
                "tagFormat: executable template expressions cannot be imported statically",
            ));
        }
        if template.matches("${version}").count() != 1 {
            return Err(invalid(name, "tagFormat requires exactly one ${version}"));
        }
        let template = template.replace("${version}", "{version}");
        TagFormat::for_component(None, Some(&template))
            .map_err(|e| invalid(name, format!("tagFormat: {}", e.message)))?;
        config.tag_template = template;
    }
    for (key, value) in settings {
        let effect = match key.as_str() {
            "tagFormat" => continue,
            "ci" | "debug" | "dryRun" | "repositoryUrl" | "$schema" => Effect::Output,
            "branches"
                if value.as_array().map_or_else(
                    || plain_release_branch(value),
                    |branches| branches.iter().all(plain_release_branch),
                ) =>
            {
                Effect::Output
            }
            "plugins" if default_analysis(value) => Effect::DefaultAnalysis,
            "plugins" => Effect::Plugins,
            _ => Effect::Unknown,
        };
        config
            .unmapped
            .push(Unmapped::new(name, key, value, None, effect));
    }
    Ok(config)
}

#[derive(Clone, Debug)]
pub(crate) struct Unmapped {
    source: String,
    component: Option<String>,
    message: String,
    blocks: bool,
}

enum Effect {
    Output,
    Presentation(String),
    DefaultAnalysis,
    Plugins,
    Unknown,
    Unsupported(&'static str),
}

impl Unmapped {
    fn new(
        source: &str,
        key: &str,
        value: &Value,
        component: Option<&str>,
        effect: Effect,
    ) -> Self {
        let reason = match effect {
            Effect::Output => {
                "controls release metadata or execution outside version calculation".into()
            }
            Effect::DefaultAnalysis => {
                "uses the default commit analyzer without custom release rules".into()
            }
            Effect::Presentation(ref reason) => reason.clone(),
            Effect::Unsupported(reason) => reason.into(),
            Effect::Unknown => "unsupported setting could change the predicted version".into(),
            Effect::Plugins => {
                let names: Vec<_> = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|plugin| {
                        plugin
                            .as_str()
                            .or_else(|| plugin.get("type")?.as_str())
                            .or_else(|| plugin.get(0)?.as_str())
                    })
                    .collect();
                format!(
                    "plugin configuration ({}) can change the predicted version and cannot be evaluated statically",
                    names.join(", ")
                )
            }
        };
        Self {
            source: source.into(),
            component: component.map(str::to_owned),
            message: format!("{source}: {key}: {reason}"),
            blocks: !matches!(
                effect,
                Effect::Output | Effect::DefaultAnalysis | Effect::Presentation(_)
            ),
        }
    }
}

impl Config {
    /// Report settings outside the static import. A component selection limits which
    /// package-local settings can block that prediction. None checks the whole release.
    pub fn import_notice(&self, component: Option<&str>) -> Result<Option<String>, Diagnostic> {
        if self.unmapped.is_empty() {
            return Ok(None);
        }
        let message = self
            .unmapped
            .iter()
            .map(|item| item.message.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let group = component.and_then(|selected| {
            self.linked_groups
                .values()
                .find(|members| members.iter().any(|name| name == selected))
        });
        if let Some(blocker) = self.unmapped.iter().find(|item| {
            item.blocks
                && match (&item.component, component) {
                    (Some(affected), Some(selected)) => {
                        affected == selected
                            || group.is_some_and(|members| members.contains(affected))
                    }
                    _ => true,
                }
        }) {
            return Err(Diagnostic::new(
                "config.unsupported_setting",
                message,
                "Specify the intended release rules in bumpthis.toml to predict this version.",
            )
            .at(Location::File(blocker.source.clone())));
        }
        Ok(Some(message))
    }
}
