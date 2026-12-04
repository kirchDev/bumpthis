//! One schema and one set of defaults for all native formats.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component as PathComponent, PathBuf},
};

use bumpthis_core::{Bump, BumpRules, Diagnostic, VersionScheme};
use bumpthis_git::{StableVersion, TagFormat, VersionLine};
use serde::Deserialize;

#[derive(Clone, Debug)]
pub struct Config {
    pub verification: Verification,
    pub notifications: BTreeMap<String, NotificationService>,
    pub publish: BTreeMap<String, Registry>,
    pub changelog_files: BTreeMap<String, String>,
    pub changelog_aggregation: Option<ChangelogAggregation>,
    pub(crate) unmapped: Vec<crate::foreign::Unmapped>,
    /// Manifest and tag evidence for automatically discovered components.
    pub detection: Vec<String>,
    pub bump_dependents: bool,
    pub include_dev_dependencies: bool,
    /// Components that advance together, keyed by group name.
    pub linked_groups: BTreeMap<String, Vec<String>>,
    /// Internal component names required by each dependent.
    pub dependencies: BTreeMap<String, BTreeSet<String>>,
    pub maintenance_branches: BTreeMap<String, VersionLine>,
    pub version_scheme: VersionScheme,
    pub initial_version: StableVersion,
    /// Template for a release of the repository as a whole.
    pub tag_template: String,
    pub rules: BumpRules,
    pub lint_type_policy: LintTypePolicy,
    /// Named components, keyed by their name in the config file.
    pub components: BTreeMap<String, Component>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            verification: Verification::default(),
            notifications: BTreeMap::new(),
            publish: BTreeMap::new(),
            changelog_files: BTreeMap::new(),
            changelog_aggregation: None,
            unmapped: Vec::new(),
            detection: Vec::new(),
            bump_dependents: false,
            include_dev_dependencies: false,
            linked_groups: BTreeMap::new(),
            dependencies: BTreeMap::new(),
            maintenance_branches: BTreeMap::new(),
            version_scheme: VersionScheme::default(),
            initial_version: StableVersion::parse("0.1.0").unwrap(),
            tag_template: "v{version}".into(),
            rules: BumpRules::default(),
            lint_type_policy: LintTypePolicy::default(),
            components: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct Verification {
    pub sign_tags: bool,
    pub artifacts: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationService {
    Slack,
    Matrix,
    Discord,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Registry {
    CratesIo,
    Npm,
}

#[derive(Clone, Debug)]
pub struct Component {
    pub version_scheme: VersionScheme,
    pub path: PathBuf,
    pub rules: Option<BumpRules>,
    pub tag_template: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LintTypePolicy {
    #[default]
    Warn,
    Error,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangelogAggregation {
    ByComponent,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub(crate) struct Settings {
    verification: Verification,
    notifications: BTreeMap<String, NotificationService>,
    publish: BTreeMap<String, Registry>,
    changelog_files: BTreeMap<String, String>,
    changelog_aggregation: Option<ChangelogAggregation>,
    linked_groups: BTreeMap<String, Vec<String>>,
    bump_dependents: bool,
    include_dev_dependencies: bool,
    maintenance_branches: BTreeMap<String, String>,
    version_scheme: VersionScheme,
    initial_version: Option<String>,
    tag_template: Option<String>,
    breaking_as_minor_before_one: Option<bool>,
    feature_as_patch_before_one: Option<bool>,
    type_bumps: BTreeMap<String, String>,
    lint_type_policy: LintTypePolicy,
    pub(super) components: BTreeMap<String, ComponentSettings>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct ComponentSettings {
    pub(super) version_scheme: Option<VersionScheme>,
    #[serde(skip)]
    pub(super) rules: Option<BumpRules>,
    pub(super) path: Option<PathBuf>,
    pub(super) tag_template: Option<String>,
}

fn bump(value: &str, key: &str) -> Result<Bump, Diagnostic> {
    match value {
        "none" => Ok(Bump::None),
        "patch" => Ok(Bump::Patch),
        "minor" => Ok(Bump::Minor),
        "major" => Ok(Bump::Major),
        _ => Err(Diagnostic::new(
            "config.invalid_setting",
            format!("{key}: unknown bump '{value}'"),
            "Choose none, patch, minor or major for this type.",
        )),
    }
}

fn invalid_template(key: &str, error: Diagnostic) -> Diagnostic {
    Diagnostic::new(
        error.code,
        format!("{key}: {}", error.message),
        error.suggestion,
    )
}

impl Settings {
    pub(crate) fn resolve(self) -> Result<Config, Diagnostic> {
        for name in self.notifications.keys() {
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    format!("notifications: invalid target name '{name}'"),
                    "Give each target a nonempty name using lowercase ASCII letters, digits or underscores.",
                ));
            }
        }
        let mut config = Config {
            verification: self.verification,
            notifications: self.notifications,
            publish: self.publish,
            changelog_files: self.changelog_files,
            changelog_aggregation: self.changelog_aggregation,
            linked_groups: self.linked_groups,
            version_scheme: self.version_scheme,
            bump_dependents: self.bump_dependents,
            include_dev_dependencies: self.include_dev_dependencies,
            lint_type_policy: self.lint_type_policy,
            ..Config::default()
        };
        if let Some(version) = self.initial_version {
            config.initial_version = StableVersion::parse(&version).ok_or_else(|| {
                Diagnostic::new(
                    "config.invalid_setting",
                    format!("initial-version: expected a stable version, got '{version}'"),
                    "Set initial-version to a stable version such as 0.1.0.",
                )
            })?;
        }
        if let Some(template) = self.tag_template {
            TagFormat::for_component(None, Some(&template))
                .map_err(|e| invalid_template("tag-template", e))?;
            config.tag_template = template;
        }
        if let Some(value) = self.breaking_as_minor_before_one {
            config.rules.breaking_as_minor_before_one = value;
        }
        if let Some(value) = self.feature_as_patch_before_one {
            config.rules.feature_as_patch_before_one = value;
        }
        for (kind, value) in self.type_bumps {
            config
                .rules
                .set_type_bump(&kind, bump(&value, &format!("type-bumps.{kind}"))?);
        }
        for (pattern, range) in self.maintenance_branches {
            let line = VersionLine::parse(&range)
                .filter(|_| !pattern.trim().is_empty())
                .ok_or_else(|| {
                    Diagnostic::new(
                        "config.invalid_setting",
                        format!("maintenance-branches.{pattern}: invalid pattern or range '{range}'"),
                        "Map a nonempty branch pattern to an increasing range such as [1.0.0, 2.0.0).",
                    )
                })?;
            config.maintenance_branches.insert(pattern, line);
        }
        let mut paths = BTreeSet::new();
        let mut formats = Vec::new();
        for (name, component) in self.components {
            if name.trim().is_empty() {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    "components: expected a nonempty component name",
                    "Give each component a nonempty name.",
                ));
            }
            let path = component.path.unwrap_or_else(|| PathBuf::from(&name));
            if path.as_os_str().is_empty()
                || path
                    .components()
                    .any(|part| !matches!(part, PathComponent::Normal(_) | PathComponent::CurDir))
            {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    format!("components.{name}.path: invalid path {}", path.display()),
                    "Set the component path relative to the repository root without any parent (..) segments.",
                ));
            }
            let normalized: PathBuf = path
                .components()
                .filter(|part| *part != PathComponent::CurDir)
                .collect();
            if !paths.insert(normalized) {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    format!("components.{name}.path: duplicate root {}", path.display()),
                    "Give each component a distinct repository-relative path.",
                ));
            }
            let tag_template = component
                .tag_template
                .unwrap_or_else(|| "{component}-v{version}".into());
            formats.push(
                TagFormat::for_component(Some(&name), Some(&tag_template))
                    .map_err(|e| invalid_template(&format!("components.{name}.tag-template"), e))?,
            );
            config.components.insert(
                name,
                Component {
                    path,
                    tag_template,
                    version_scheme: component.version_scheme.unwrap_or(config.version_scheme),
                    rules: component.rules,
                },
            );
        }
        for (component, names) in &config.verification.artifacts {
            let mut assets = BTreeSet::new();
            if !(config.components.contains_key(component)
                || component == "." && config.components.is_empty())
                || names.is_empty()
                || names.iter().any(|name| {
                    !name.starts_with(|c: char| c.is_ascii_alphanumeric())
                        || name.ends_with('.')
                        || !name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                        || ["", ".spdx.json", ".intoto.json", ".sigstore.json"]
                            .iter()
                            .any(|suffix| !assets.insert(format!("{name}{suffix}")))
                })
            {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    format!("Invalid verification.artifacts entry for '{component}'."),
                    "Choose a release component and distinct artifact filenames without paths or overlapping evidence names.",
                ));
            }
        }
        for name in config.publish.keys() {
            if !(config.components.contains_key(name)
                || name == "." && config.components.is_empty())
            {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    format!("publish: unknown component '{name}'."),
                    "Choose a configured component, or . for a repository-wide release.",
                ));
            }
        }
        TagFormat::validate_namespaces(&formats)?;
        config.validate_linked_groups()?;
        Ok(config)
    }
}

/// Match a whole branch name. Each star spans any sequence of characters.
fn matches_branch(pattern: &str, branch: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap();
    let Some(last) = parts.next_back() else {
        return first == branch;
    };
    let Some(mut middle) = branch
        .strip_prefix(first)
        .and_then(|s| s.strip_suffix(last))
    else {
        return false;
    };
    for part in parts {
        let Some((_, rest)) = middle.split_once(part) else {
            return false;
        };
        middle = rest;
    }
    true
}

impl Config {
    fn validate_linked_groups(&self) -> Result<(), Diagnostic> {
        let mut assigned = BTreeSet::new();
        for (group, members) in &self.linked_groups {
            let invalid = |why: String| {
                Diagnostic::new(
                    "config.invalid_linked_group",
                    format!("linked-groups.{group}: {why}"),
                    "Give each group a name and list distinct configured components using the same version scheme. Each component may belong to one group.",
                )
            };
            if group.trim().is_empty() || members.is_empty() {
                return Err(invalid(
                    "expected a group name and at least one member".into(),
                ));
            }
            for name in members {
                let component = self
                    .components
                    .get(name)
                    .ok_or_else(|| invalid(format!("unknown component '{name}'")))?;
                if !assigned.insert(name) {
                    return Err(invalid(format!(
                        "component '{name}' appears more than once"
                    )));
                }
                if component.version_scheme != self.components[&members[0]].version_scheme {
                    return Err(invalid(format!(
                        "component '{name}' has a different version scheme"
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn rules_for<'a>(&'a self, component: Option<&'a Component>) -> &'a BumpRules {
        component
            .and_then(|c| c.rules.as_ref())
            .unwrap_or(&self.rules)
    }
    pub fn branch_line(&self, branch: &str) -> Result<Option<&VersionLine>, Diagnostic> {
        let mut matches = self
            .maintenance_branches
            .iter()
            .filter(|(pattern, _)| matches_branch(pattern, branch));
        let Some((pattern, line)) = matches.next() else {
            return Ok(None);
        };
        if let Some((other_pattern, other)) = matches.find(|(_, other)| *other != line) {
            return Err(Diagnostic::new(
                "config.conflicting_lines",
                format!(
                    "Branch '{branch}' matches both '{pattern}' ({line}) and '{other_pattern}' ({other})."
                ),
                "Adjust the maintenance-branches patterns so the branch selects one version range.",
            ));
        }
        Ok(Some(line))
    }
}
