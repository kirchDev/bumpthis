//! One schema and one set of defaults for all native formats.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component as PathComponent, PathBuf},
};

use bumpthis_core::changelog::ChangelogOptions;
use bumpthis_core::{Bump, BumpRules, CalVerPattern, Diagnostic, ReleaseScheme, VersionScheme};
use bumpthis_git::{StableVersion, TagFormat, VersionLine};
use serde::{Deserialize, Serialize};

/// A repository-relative file and its version selector.
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VersionFile {
    /// Repository-relative path to the version file.
    #[cfg_attr(test, schemars(length(min = 1)))]
    pub path: String,
    /// Format or strategy used to update the version.
    pub updater: Updater,
    /// Name of the component whose version is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    /// Selector used by the chosen updater to find the version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Updater {
    Plugin,
    HelmAppVersion,
    Citation,
    Codemeta,
    Openapi,
    Deno,
    Jsr,
    DockerCompose,
    Kustomize,
    Generic,
    ReleasePlease,
    Json,
    Yaml,
    Toml,
    Xml,
    Plain,
    Marker,
    Go,
    Python,
    Ruby,
    GemfileLock,
    Elixir,
    Ocaml,
    R,
    Bazel,
    TerraformModule,
    KrmBlueprint,
    Dart,
    Expo,
    Sfdx,
    Gradle,
    GradleProperties,
    Android,
    Xcode,
    Plist,
    Podspec,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct ReleaseCommands {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_commit: Option<ReleaseCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(extend("allOf" = [{"properties":{"paths":{"maxItems":0}}}])))]
    pub before_publication: Option<ReleaseCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(extend("allOf" = [{"properties":{"paths":{"maxItems":0}}}])))]
    pub after_publication: Option<ReleaseCommand>,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseCommand {
    /// Program name followed by its literal arguments.
    #[cfg_attr(test, schemars(length(min = 1), extend("items" = {"type":"string","pattern":"^[^\u{0}]*$"}, "allOf" = [{"items":[{"minLength":1}]}])))]
    pub argv: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, schemars(extend("items" = {"type":"string","pattern":"^[^=\u{0}]+$"})))]
    pub env: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, schemars(extend("items" = {"type":"string","pattern":r"^(?!(?:.*/)?(?:\.{1,2}|\.[gG][iI][tT])(?:/|$))[^/:\\\x00]+(?:/[^/:\\\x00]+)*$"})))]
    pub paths: Vec<String>,
}

impl ReleaseCommands {
    fn validate(&self) -> Result<(), Diagnostic> {
        let invalid = |message| {
            Diagnostic::new(
                "config.invalid_setting",
                message,
                "Check the release-commands configuration.",
            )
        };
        let around_publication = || {
            self.before_publication
                .iter()
                .chain(&self.after_publication)
        };
        for command in self.before_commit.iter().chain(around_publication()) {
            if command.argv.first().is_none_or(String::is_empty)
                || command.argv.iter().any(|a| a.contains('\0'))
            {
                return Err(invalid(
                    "Expected a nonempty release command with a program name.",
                ));
            }
            if command
                .env
                .iter()
                .any(|name| name.is_empty() || name.contains(['=', '\0']))
            {
                return Err(invalid(
                    "Expected environment variable names for the release command.",
                ));
            }
            for path in &command.paths {
                if path.contains(['\\', ':', '\0'])
                    || path
                        .split('/')
                        .any(|p| matches!(p, "" | "." | "..") || p.eq_ignore_ascii_case(".git"))
                {
                    return Err(invalid(
                        "Expected repository-relative release command paths.",
                    ));
                }
            }
        }
        if around_publication().any(|c| !c.paths.is_empty()) {
            return Err(invalid("Only before-commit commands can declare paths."));
        }
        Ok(())
    }
}

/// Settings for the automatic dependency-range rewrite.
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct DependencyUpdates {
    /// Repository-relative globs for manifests to skip during dependency-range rewrites.
    #[cfg_attr(test, schemars(extend("items" = {"type":"string","minLength":1})))]
    exclude: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub draft: bool,
    pub major_tag: bool,
    pub signoff: Option<String>,
    pub(crate) commit_rules: Option<crate::commit_rules::CommitRules>,
    pub plugins: BTreeMap<String, crate::plugins::Plugin>,
    pub release_commands: ReleaseCommands,
    pub changeset_dir: String,
    pub comment_mention: String,
    pub prerelease_labels: BTreeMap<String, String>,
    pub changelog: ChangelogOptions,
    pub integration_branches: Vec<String>,
    pub fast_forward_integration_branches: bool,
    pub attachments: BTreeMap<String, Vec<String>>,
    pub verification: Verification,
    pub release_comments: bool,
    /// Unset closes issues where the forge supports it.
    pub close_released_issues: Option<bool>,
    pub notifications: BTreeMap<String, NotificationService>,
    pub publish: BTreeMap<String, Registry>,
    pub trusted_publishing: bool,
    pub npm_pack: NpmPack,
    pub changelog_files: BTreeMap<String, String>,
    pub changelog_aggregation: Option<ChangelogAggregation>,
    pub(crate) unmapped: Vec<crate::foreign::Unmapped>,
    /// Manifest and tag evidence for automatically discovered components.
    pub detection: Vec<String>,
    pub include_empty_commits: bool,
    pub bump_dependents: bool,
    pub include_dev_dependencies: bool,
    pub dependency_update_exclusions: crate::version_files::DependencyUpdateExclusions,
    /// Components that advance together, keyed by group name.
    pub linked_groups: BTreeMap<String, Vec<String>>,
    /// Components that take the next version of one shared line when they release.
    pub version_families: BTreeMap<String, Vec<String>>,
    /// The component whose highest stable release gets the "Latest" label on GitHub and Gitea 29 or later.
    pub latest_release: Option<String>,
    /// Internal component names required by each dependent.
    pub dependencies: BTreeMap<String, BTreeSet<String>>,
    pub maintenance_branches: BTreeMap<String, VersionLine>,
    pub api_minimum: bool,
    pub version_scheme: VersionScheme,
    pub calver_pattern: Option<CalVerPattern>,
    pub version_files: Vec<VersionFile>,
    pub version_targets: crate::version_targets::SettingsByComponent,
    pub version_drift_exclude: BTreeSet<String>,
    pub version_markers: BTreeMap<String, Vec<String>>,
    pub release_as: Option<StableVersion>,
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
            changeset_dir: ".changeset".into(),
            comment_mention: "/bumpthis".into(),
            prerelease_labels: ["alpha", "beta", "rc"]
                .into_iter()
                .map(|name| (name.into(), format!("release: {name}")))
                .collect(),
            changelog: ChangelogOptions::default(),
            integration_branches: Vec::new(),
            fast_forward_integration_branches: false,
            draft: false,
            major_tag: false,
            signoff: None,
            commit_rules: None,
            plugins: BTreeMap::new(),
            release_commands: Default::default(),
            attachments: BTreeMap::new(),
            verification: Verification::default(),
            release_comments: false,
            close_released_issues: None,
            notifications: BTreeMap::new(),
            publish: BTreeMap::new(),
            trusted_publishing: false,
            npm_pack: NpmPack::default(),
            changelog_files: BTreeMap::new(),
            changelog_aggregation: None,
            unmapped: Vec::new(),
            detection: Vec::new(),
            include_empty_commits: false,
            bump_dependents: false,
            include_dev_dependencies: false,
            dependency_update_exclusions: Default::default(),
            linked_groups: BTreeMap::new(),
            version_families: BTreeMap::new(),
            latest_release: None,
            dependencies: BTreeMap::new(),
            maintenance_branches: BTreeMap::new(),
            api_minimum: false,
            version_scheme: VersionScheme::default(),
            calver_pattern: None,
            version_files: Vec::new(),
            version_targets: BTreeMap::new(),
            version_drift_exclude: BTreeSet::new(),
            version_markers: BTreeMap::new(),
            release_as: None,
            initial_version: StableVersion::parse("0.1.0").unwrap(),
            tag_template: "v{version}".into(),
            rules: BumpRules::default(),
            lint_type_policy: LintTypePolicy::default(),
            components: BTreeMap::new(),
        }
    }
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct Verification {
    /// Sign release tags with the configured OpenPGP key.
    pub sign_tags: bool,
    /// Release asset filenames to verify and attach for each component.
    #[cfg_attr(test, schemars(transform = schema::artifact_names))]
    pub artifacts: BTreeMap<String, Vec<String>>,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationService {
    Slack,
    Matrix,
    Discord,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Registry {
    CratesIo,
    Npm,
    #[serde(untagged)]
    Plugin(#[cfg_attr(test, schemars(regex(pattern = "^plugin:.+$")))] String),
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NpmPack {
    #[default]
    Auto,
    Npm,
    Pnpm,
}

#[derive(Clone, Debug)]
pub struct Component {
    pub draft: bool,
    pub major_tag: bool,
    pub initial_version: Option<StableVersion>,
    pub name: String,
    pub release_as: Option<StableVersion>,
    pub changelog: ChangelogOptions,
    pub api_minimum: bool,
    pub version_scheme: VersionScheme,
    pub calver_pattern: CalVerPattern,
    pub path: PathBuf,
    pub rules: Option<BumpRules>,
    pub tag_template: String,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LintTypePolicy {
    #[default]
    Warn,
    Error,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangelogAggregation {
    ByComponent,
}

// YAML's string deserializer also accepts plain numbers and booleans.
fn schema_reference<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let value = serde_json::Value::deserialize(input)?;
    String::deserialize(value).map_err(serde::de::Error::custom)
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Deserialize, Serialize, Default)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub(crate) struct Settings {
    /// Editor schema URL. The loader never fetches it.
    #[serde(
        rename = "$schema",
        deserialize_with = "schema_reference",
        skip_serializing_if = "String::is_empty"
    )]
    #[cfg_attr(test, schemars(with = "String"))]
    pub(super) schema: String,
    /// Create draft releases.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) draft: bool,
    /// Maintain a moving tag for the major version.
    #[serde(skip_serializing_if = "is_default")]
    major_tag: bool,
    /// Identity for the Signed-off-by trailer on release commits.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        test,
        schemars(regex(
            pattern = r"^(?![\s\S]*[\x00-\x1f\x7f-\x9f])(?:\s*[^\s<>][^<>]* <[^\s<>@]+@[^\s<>]+>)?$"
        ))
    )]
    pub(super) signoff: Option<String>,
    /// Pinned registry programs and WebAssembly modules.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    plugins: BTreeMap<String, crate::plugins::Plugin>,
    #[serde(skip_serializing_if = "is_default")]
    /// Custom commands for release preparation and publication.
    release_commands: ReleaseCommands,
    /// Repository-relative directory containing changeset Markdown files.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        test,
        schemars(regex(
            pattern = r"^(?!(?:[^/]+/)*(?:\.{1,2}|\.[gG][iI][tT])(?:/|$))[^/:\\\x00-\x1f\x7f-\x9f]+(?:/[^/:\\\x00-\x1f\x7f-\x9f]+)*$"
        ))
    )]
    changeset_dir: Option<String>,
    /// Command prefix recognized in pull request comments.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(regex(pattern = r"^\S+$")))]
    comment_mention: Option<String>,
    /// Pull request label that requests each prerelease channel.
    #[cfg_attr(test, schemars(extend("propertyNames" = {
        "pattern": "^[a-zA-Z0-9-]+$",
        "not": {"anyOf": [{"enum": ["nightly", "snapshot"]}, {"pattern": "^0[0-9]+$"}]}
    })))]
    #[serde(skip_serializing_if = "Option::is_none")]
    prerelease_labels: Option<BTreeMap<String, String>>,
    #[serde(flatten)]
    pub(super) changelog: ChangelogOptions,
    /// Tag signing and release artifact settings.
    #[serde(skip_serializing_if = "is_default")]
    verification: Verification,
    /// Files to attach to each component release without verification evidence.
    #[cfg_attr(test, schemars(transform = schema::artifact_names))]
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    attachments: BTreeMap<String, Vec<String>>,
    /// Notification service for each named destination.
    #[cfg_attr(test, schemars(extend("propertyNames" = {"pattern": "^[a-z0-9_]+$"})))]
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    notifications: BTreeMap<String, NotificationService>,
    /// Comment on merged pull requests and their closed issues after publication.
    #[serde(skip_serializing_if = "is_default")]
    release_comments: bool,
    /// Close the issues that released pull requests into an integration branch fix. Defaults to true.
    #[serde(skip_serializing_if = "Option::is_none")]
    close_released_issues: Option<bool>,
    /// Package registry for each released component.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    publish: BTreeMap<String, Registry>,
    /// Use trusted publishing for the configured package registries.
    #[serde(skip_serializing_if = "is_default")]
    trusted_publishing: bool,
    /// Tool that packs npm packages. "auto" uses pnpm in a committed pnpm workspace and npm elsewhere.
    #[serde(skip_serializing_if = "is_default")]
    npm_pack: NpmPack,
    /// Changelog destination for each component.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    changelog_files: BTreeMap<String, String>,
    /// Layout for a changelog shared by multiple components.
    #[serde(skip_serializing_if = "Option::is_none")]
    changelog_aggregation: Option<ChangelogAggregation>,
    /// Head branches whose promotion merges keep individual commit entries in release notes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    integration_branches: Vec<String>,
    /// Fast-forward existing integration branches after a complete stable release.
    #[serde(skip_serializing_if = "is_default")]
    fast_forward_integration_branches: bool,
    /// Groups of components that always release together.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, schemars(extend(
        "propertyNames" = {"pattern": r"\S"},
        "allOf" = [{"additionalProperties": {"type": "array", "minItems": 1, "uniqueItems": true}}]
    )))]
    linked_groups: BTreeMap<String, Vec<String>>,
    /// Groups whose releasing members take the next shared version.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, schemars(extend(
        "propertyNames" = {"pattern": r"\S"},
        "allOf" = [{"additionalProperties": {"type": "array", "minItems": 1, "uniqueItems": true}}]
    )))]
    version_families: BTreeMap<String, Vec<String>>,
    /// Component whose highest stable release gets the Latest label on GitHub and Gitea 29 or later.
    #[serde(skip_serializing_if = "Option::is_none")]
    latest_release: Option<String>,
    /// Include commits that change no files in release calculations.
    #[serde(skip_serializing_if = "is_default")]
    include_empty_commits: bool,
    /// Release dependent components when an internal dependency changes.
    #[serde(skip_serializing_if = "is_default")]
    bump_dependents: bool,
    /// Include development dependencies when determining dependents.
    #[serde(skip_serializing_if = "is_default")]
    include_dev_dependencies: bool,
    /// Automatic dependency-range rewrite settings.
    #[serde(skip_serializing_if = "is_default")]
    dependency_updates: DependencyUpdates,
    /// Map branch patterns to the version ranges they maintain.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, schemars(extend(
        "propertyNames" = {"pattern": r"\S"},
        "allOf" = [{"additionalProperties": {"type": "string", "pattern": schema::maintenance_range_pattern()}}]
    )))]
    maintenance_branches: BTreeMap<String, String>,
    /// Use the Rust API check to set the minimum release bump for a single SemVer library.
    #[serde(skip_serializing_if = "is_default")]
    api_minimum: bool,
    /// Version numbering scheme for releases.
    #[serde(skip_serializing_if = "is_default")]
    version_scheme: VersionScheme,
    /// CalVer fields: YYYY (full year) or YY (year minus 2000), optional M or 0M (month)
    /// with optional D or 0D (day), or W or 0W (ISO week and week-year). A leading 0
    /// pads the field to two digits. Optional MINOR and MICRO counters follow the date.
    /// Examples: YYYY.M.MICRO (default), YY.0M, YYYY.0M.0D, YY.0W.MINOR.MICRO.
    #[cfg_attr(test, schemars(regex(pattern = schema::CALVER_PATTERN)))]
    #[serde(skip_serializing_if = "Option::is_none")]
    calver_pattern: Option<String>,
    /// Literal version markers to update in each repository-relative file.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, schemars(extend("propertyNames" = {"minLength": 1})))]
    version_markers: BTreeMap<String, Vec<String>>,
    /// Files and selectors to update with the release version.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) version_files: Vec<VersionFile>,
    /// Platform versions and channel mappings for named components or ".".
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    version_targets: crate::version_targets::SettingsByComponent,
    /// Repository-relative paths to omit from version drift reports.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    #[cfg_attr(test, schemars(with = "Vec<String>"))]
    version_drift_exclude: BTreeSet<String>,
    /// Explicit stable version for the next release.
    #[cfg_attr(test, schemars(regex(pattern = schema::configured_version_pattern(schema::RELEASE_AS))))]
    #[serde(skip_serializing_if = "Option::is_none")]
    release_as: Option<String>,
    /// Stable version used for the first qualifying release.
    #[cfg_attr(test, schemars(regex(pattern = schema::configured_version_pattern(schema::INITIAL_VERSION))))]
    initial_version: Option<String>,
    /// Release tag template containing exactly one {version} placeholder.
    #[cfg_attr(test, schemars(regex(pattern = r"^[^{}]*\{version\}[^{}]*$")))]
    tag_template: Option<String>,
    /// Use a minor bump for breaking changes below version 1.0.0.
    breaking_as_minor_before_one: Option<bool>,
    /// Use a patch bump for nonbreaking features below version 1.0.0.
    feature_as_patch_before_one: Option<bool>,
    /// Release impact assigned to each commit type.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, schemars(with = "BTreeMap<String, Bump>"))]
    type_bumps: BTreeMap<String, String>,
    /// Lint severity for commit types outside the conventional list.
    lint_type_policy: LintTypePolicy,
    /// Release settings keyed by component name.
    #[cfg_attr(test, schemars(extend("propertyNames" = {"pattern": r"\S"})))]
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) components: BTreeMap<String, ComponentSettings>,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct ComponentSettings {
    /// Create draft releases.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) draft: Option<bool>,
    /// Maintain a moving tag for the major version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) major_tag: Option<bool>,
    #[serde(flatten)]
    pub(super) changelog: ChangelogOptions,
    /// Stable version used for the first qualifying release.
    #[cfg_attr(test, schemars(regex(pattern = schema::configured_version_pattern(schema::INITIAL_VERSION))))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) initial_version: Option<String>,
    /// Explicit stable version for the next release.
    #[cfg_attr(test, schemars(regex(pattern = schema::configured_version_pattern(schema::RELEASE_AS))))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) release_as: Option<String>,
    /// Version numbering scheme for releases.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) version_scheme: Option<VersionScheme>,
    /// Override the inherited CalVer pattern for this component.
    /// YYYY or YY, then optional M or 0M with optional D or 0D, or W or 0W,
    /// then optional MINOR, MICRO, or MINOR.MICRO. Example: YYYY.0M.0D.MICRO.
    #[cfg_attr(test, schemars(regex(pattern = schema::CALVER_PATTERN)))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) calver_pattern: Option<String>,
    /// Use the Rust API check to set the minimum release bump for this SemVer library.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(super) api_minimum: bool,
    /// Use a minor bump for breaking changes below version 1.0.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) breaking_as_minor_before_one: Option<bool>,
    /// Use a patch bump for nonbreaking features below version 1.0.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) feature_as_patch_before_one: Option<bool>,
    /// Repository-relative root directory of the component.
    #[cfg_attr(test, schemars(length(min = 1), extend("not" = {"type": "string", "pattern": r"^/|(^|/)\.\.(/|$)"})))]
    pub(super) path: Option<PathBuf>,
    /// Release tag template containing exactly one {version} placeholder.
    #[cfg_attr(
        test,
        schemars(regex(
            pattern = r"^[^{}]*(?:\{component\}[^{}]*\{version\}|\{version\}(?:[^{}]*\{component\})?)[^{}]*$"
        ))
    )]
    pub(super) tag_template: Option<String>,
}

fn release_as(
    value: Option<&str>,
    scheme: VersionScheme,
) -> Result<Option<StableVersion>, Diagnostic> {
    value
        .map(|value| {
            scheme.implementation().parse_stable(value).ok_or_else(|| {
                Diagnostic::new(
                    "config.invalid_setting",
                    format!("release-as: expected a stable version, got '{value}'"),
                    format!(
                        "Set release-as to a stable version such as {}.",
                        scheme.implementation().stable_example()
                    ),
                )
            })
        })
        .transpose()
}

fn bump(value: &str, key: &str) -> Result<Bump, Diagnostic> {
    Bump::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(value))
        .map_err(|_| {
            Diagnostic::new(
                "config.invalid_setting",
                format!("{key}: unknown bump '{value}'"),
                "Choose none, patch, minor or major for this type.",
            )
        })
}

fn invalid_template(key: &str, error: Diagnostic) -> Diagnostic {
    Diagnostic::new(
        error.code,
        format!("{key}: {}", error.message),
        error.suggestion,
    )
}

fn initial_version(
    value: &str,
    key: &str,
    scheme: VersionScheme,
) -> Result<StableVersion, Diagnostic> {
    scheme.implementation().parse_initial(value).ok_or_else(|| {
        Diagnostic::new(
            "config.invalid_setting",
            format!("{key}: expected a stable version, got '{value}'"),
            format!(
                "Set initial-version to a final {} version such as {}.",
                scheme.as_str(),
                scheme.implementation().default_initial()
            ),
        )
    })
}

fn calver_pattern(value: &str, key: &str, enabled: bool) -> Result<CalVerPattern, Diagnostic> {
    let invalid = |reason| {
        Diagnostic::new(
            "config.invalid_calver_pattern",
            format!("{key}: invalid CalVer pattern '{value}': {reason}."),
            "Use a CalVer pattern such as YYYY.M.MICRO or YY.0W.MINOR.MICRO.",
        )
    };
    if !enabled {
        return Err(invalid("calver-pattern requires version-scheme = 'calver'"));
    }
    value.parse().map_err(invalid)
}

impl Settings {
    /// Discovery and declarative imports supply release defaults and named components.
    pub(super) fn from_import(config: &Config) -> Self {
        Self {
            draft: config.draft,
            major_tag: config.major_tag,
            release_comments: config.release_comments,
            signoff: config.signoff.clone(),
            plugins: config.plugins.clone(),
            release_commands: config.release_commands.clone(),
            changeset_dir: (config.changeset_dir != ".changeset")
                .then(|| config.changeset_dir.clone()),
            comment_mention: (config.comment_mention != "/bumpthis")
                .then(|| config.comment_mention.clone()),
            prerelease_labels: (config.prerelease_labels != Config::default().prerelease_labels)
                .then(|| config.prerelease_labels.clone()),
            include_empty_commits: config.include_empty_commits,
            linked_groups: config.linked_groups.clone(),
            version_families: config.version_families.clone(),
            latest_release: config.latest_release.clone(),
            dependency_updates: DependencyUpdates {
                exclude: config
                    .dependency_update_exclusions
                    .patterns()
                    .map(str::to_owned)
                    .collect(),
            },
            version_files: config.version_files.clone(),
            version_targets: config.version_targets.clone(),
            changelog: config.changelog.clone(),
            integration_branches: config.integration_branches.clone(),
            fast_forward_integration_branches: config.fast_forward_integration_branches,
            api_minimum: config.api_minimum,
            version_scheme: config.version_scheme,
            calver_pattern: config.calver_pattern.map(|pattern| pattern.to_string()),
            release_as: config.release_as.as_ref().map(ToString::to_string),
            initial_version: Some(config.initial_version.to_string()),
            tag_template: Some(config.tag_template.clone()),
            breaking_as_minor_before_one: Some(config.rules.breaking_as_minor_before_one),
            feature_as_patch_before_one: Some(config.rules.feature_as_patch_before_one),
            components: config
                .components
                .iter()
                .map(|(name, c)| {
                    (
                        name.clone(),
                        ComponentSettings {
                            draft: (c.draft != config.draft).then_some(c.draft),
                            major_tag: (c.major_tag != config.major_tag).then_some(c.major_tag),
                            initial_version: c.initial_version.as_ref().map(ToString::to_string),
                            release_as: c.release_as.as_ref().map(ToString::to_string),
                            changelog: c.changelog.clone(),
                            api_minimum: c.api_minimum,
                            version_scheme: (c.version_scheme != config.version_scheme)
                                .then_some(c.version_scheme),
                            calver_pattern: (c.version_scheme == VersionScheme::CalVer
                                && c.calver_pattern != config.calver_pattern.unwrap_or_default())
                            .then(|| c.calver_pattern.to_string()),
                            path: Some(c.path.clone()),
                            tag_template: Some(c.tag_template.clone()),
                            breaking_as_minor_before_one: c
                                .rules
                                .as_ref()
                                .map(|r| r.breaking_as_minor_before_one),
                            feature_as_patch_before_one: c
                                .rules
                                .as_ref()
                                .map(|r| r.feature_as_patch_before_one),
                        },
                    )
                })
                .collect(),
            ..Self::default()
        }
    }

    pub(crate) fn resolve(self) -> Result<Config, Diagnostic> {
        if self.version_files.iter().any(|file| file.path.is_empty())
            || self.version_markers.contains_key("")
        {
            return Err(Diagnostic::new(
                "config.invalid_setting",
                "A configured version file has an empty path.",
                "Set the version file path to a repository-relative filename.",
            ));
        }
        for file in &self.version_files {
            if let Some(name) = &file.component
                && !self.components.contains_key(name)
            {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    format!(
                        "Unknown version-files component '{name}' for '{}'.",
                        file.path
                    ),
                    "Choose a configured component.",
                ));
            }
        }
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
        crate::changelog::validate(&self.changelog)?;
        let signoff = self.signoff.filter(|value| !value.is_empty());
        if let Some(identity) = &signoff {
            let valid = identity
                .strip_suffix('>')
                .and_then(|s| s.rsplit_once(" <"))
                .is_some_and(|(name, email)| {
                    !name.trim().is_empty()
                        && !name.contains(['<', '>'])
                        && !email.contains(['<', '>'])
                        && !email.contains(char::is_whitespace)
                        && email
                            .split_once('@')
                            .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty())
                });
            if !valid || identity.contains(char::is_control) {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    "Invalid signoff identity.",
                    "Set signoff to a single Name <email> identity.",
                ));
            }
        }
        for (name, plugin) in &self.plugins {
            plugin.validate(name)?;
        }
        self.release_commands.validate()?;
        let mut config = Config {
            plugins: self.plugins,
            release_commands: self.release_commands,
            signoff,
            draft: self.draft,
            major_tag: self.major_tag,
            release_as: release_as(self.release_as.as_deref(), self.version_scheme)?,
            initial_version: self.version_scheme.implementation().default_initial(),
            changelog: self.changelog,
            integration_branches: self.integration_branches,
            fast_forward_integration_branches: self.fast_forward_integration_branches,
            attachments: self.attachments,
            verification: self.verification,
            notifications: self.notifications,
            release_comments: self.release_comments,
            close_released_issues: self.close_released_issues,
            publish: self.publish,
            trusted_publishing: self.trusted_publishing,
            npm_pack: self.npm_pack,
            changelog_files: self.changelog_files,
            changelog_aggregation: self.changelog_aggregation,
            linked_groups: self.linked_groups,
            version_families: self.version_families,
            latest_release: self.latest_release,
            api_minimum: self.api_minimum,
            version_scheme: self.version_scheme,
            calver_pattern: self
                .calver_pattern
                .as_deref()
                .map(|pattern| {
                    calver_pattern(
                        pattern,
                        "calver-pattern",
                        self.version_scheme == VersionScheme::CalVer || !self.components.is_empty(),
                    )
                })
                .transpose()?,
            version_drift_exclude: self.version_drift_exclude,
            version_markers: self.version_markers,
            version_files: self.version_files,
            version_targets: self.version_targets,
            include_empty_commits: self.include_empty_commits,
            bump_dependents: self.bump_dependents,
            include_dev_dependencies: self.include_dev_dependencies,
            dependency_update_exclusions:
                crate::version_files::DependencyUpdateExclusions::compile(
                    &self.dependency_updates.exclude,
                )?,
            lint_type_policy: self.lint_type_policy,
            ..Config::default()
        };
        if let Some(dir) = self.changeset_dir {
            if dir.split('/').any(|p| {
                matches!(p, "" | "." | "..")
                    || p.eq_ignore_ascii_case(".git")
                    || p.contains(['\\', ':'])
                    || p.chars().any(char::is_control)
            }) {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    "Invalid changeset-dir.",
                    "Choose a directory relative to the repository root.",
                ));
            }
            config.changeset_dir = dir;
        }
        if let Some(mention) = self.comment_mention {
            if mention.is_empty() || mention.contains(char::is_whitespace) {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    "Invalid comment-mention.",
                    "Choose one nonempty command prefix.",
                ));
            }
            config.comment_mention = mention;
        }
        if let Some(labels) = self.prerelease_labels {
            for channel in labels.keys() {
                channel
                    .parse::<bumpthis_core::CandidateChannel>()
                    .map_err(|why| {
                        Diagnostic::new(
                            "config.invalid_setting",
                            why,
                            "Choose a valid prerelease channel.",
                        )
                    })?;
            }
            config.prerelease_labels = labels;
        }
        if let Some(version) = &self.initial_version {
            config.initial_version =
                initial_version(version, "initial-version", config.version_scheme)?;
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
            crate::changelog::validate(&component.changelog)?;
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
            let scheme = component.version_scheme.unwrap_or(config.version_scheme);
            formats.push((
                TagFormat::for_component(Some(&name), Some(&tag_template))
                    .map_err(|e| invalid_template(&format!("components.{name}.tag-template"), e))?,
                scheme,
            ));
            let rules = match (
                component.breaking_as_minor_before_one,
                component.feature_as_patch_before_one,
            ) {
                (None, None) => None,
                (breaking, feature) => {
                    let mut rules = config.rules.clone();
                    if let Some(value) = breaking {
                        rules.breaking_as_minor_before_one = value;
                    }
                    if let Some(value) = feature {
                        rules.feature_as_patch_before_one = value;
                    }
                    Some(rules)
                }
            };
            let different_scheme = scheme != config.version_scheme;
            let mut initial_version = component
                .initial_version
                .as_deref()
                .or(different_scheme
                    .then_some(self.initial_version.as_deref())
                    .flatten())
                .map(|value| {
                    initial_version(value, &format!("components.{name}.initial-version"), scheme)
                })
                .transpose()?;
            let pattern = component
                .calver_pattern
                .as_deref()
                .map(|pattern| {
                    calver_pattern(
                        pattern,
                        &format!("components.{name}.calver-pattern"),
                        scheme == VersionScheme::CalVer,
                    )
                })
                .transpose()?
                .or(config
                    .calver_pattern
                    .filter(|_| scheme == VersionScheme::CalVer))
                .unwrap_or_default();
            if initial_version.is_none() && different_scheme {
                initial_version = Some(scheme.implementation().default_initial());
            }
            if different_scheme && component.release_as.is_none() {
                release_as(self.release_as.as_deref(), scheme)?;
            }
            let release_as = release_as(component.release_as.as_deref(), scheme)?;
            config.components.insert(
                name.clone(),
                Component {
                    draft: component.draft.unwrap_or(config.draft),
                    major_tag: component.major_tag.unwrap_or(config.major_tag),
                    initial_version,
                    name,
                    release_as,
                    changelog: component.changelog,
                    path,
                    tag_template,
                    api_minimum: component.api_minimum,
                    calver_pattern: pattern,
                    version_scheme: scheme,
                    rules,
                },
            );
        }
        crate::version_targets::validate(&config)?;
        if config.api_minimum
            && (!config.components.is_empty() || config.version_scheme != VersionScheme::SemVer)
            || config
                .components
                .values()
                .any(|c| c.api_minimum && c.version_scheme != VersionScheme::SemVer)
        {
            return Err(Diagnostic::new(
                "config.invalid_setting",
                "api-minimum requires a SemVer library.",
                "In a component repository, enable api-minimum on each selected SemVer library.",
            ));
        }
        let mut asset_names = BTreeMap::<_, BTreeSet<_>>::new();
        for (setting, entries, suffixes) in [
            (
                "verification.artifacts",
                &config.verification.artifacts,
                &["", ".spdx.json", ".intoto.json", ".sigstore.json"][..],
            ),
            ("attachments", &config.attachments, &[""][..]),
        ] {
            for (component, names) in entries {
                let assets = asset_names.entry(component).or_default();
                if !(config.components.contains_key(component)
                    || component == "." && config.components.is_empty())
                    || names.is_empty()
                    || names.iter().any(|name| {
                        !name.starts_with(|c: char| c.is_ascii_alphanumeric())
                            || name.ends_with('.')
                            || !name
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                            || suffixes
                                .iter()
                                .any(|suffix| !assets.insert(format!("{name}{suffix}")))
                    })
                {
                    return Err(Diagnostic::new(
                        "config.invalid_setting",
                        format!("Invalid {setting} entry for '{component}'."),
                        "Choose a release component and distinct artifact filenames without paths or overlapping evidence names.",
                    ));
                }
            }
        }
        for (name, registry) in &config.publish {
            if let Registry::Plugin(target) = registry
                && !target
                    .strip_prefix("plugin:")
                    .and_then(|id| config.plugins.get(id))
                    .is_some_and(|p| p.kind == crate::plugins::PluginKind::Registry)
            {
                return Err(Diagnostic::new(
                    "config.invalid_setting",
                    format!("Invalid registry target '{target}' for '{name}'."),
                    "Choose crates-io, npm or plugin:<name> for a declared registry plugin.",
                ));
            }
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
        TagFormat::validate_scheme_namespaces(&formats)?;
        config.validate_linked_groups()?;
        if let Some(name) = &config.latest_release
            && !config.components.contains_key(name)
        {
            return Err(Diagnostic::new(
                "config.invalid_latest_release",
                format!("latest-release: unknown component '{name}'"),
                "Name a component declared in this configuration.",
            ));
        }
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
    pub fn changelog_date_format(&self, name: &str) -> &str {
        self.components
            .get(name)
            .and_then(|component| component.changelog.changelog_date_format.as_deref())
            .or(self.changelog.changelog_date_format.as_deref())
            .unwrap_or("%Y-%m-%d")
    }

    fn validate_linked_groups(&self) -> Result<(), Diagnostic> {
        let mut assigned = BTreeSet::new();
        let groups = self.linked_groups.iter().map(|g| ("linked-groups", g));
        let families = self
            .version_families
            .iter()
            .map(|g| ("version-families", g));
        for (key, (group, members)) in groups.chain(families) {
            let invalid = |why: String| {
                Diagnostic::new(
                    "config.invalid_linked_group",
                    format!("{key}.{group}: {why}"),
                    "Give each group a name and list distinct configured components using the same version scheme. Each component may belong to one linked group or version family.",
                )
            };
            if group.trim().is_empty() || members.is_empty() {
                return Err(invalid(
                    "expected a group name and at least one member".into(),
                ));
            }
            if key == "version-families" && self.linked_groups.contains_key(group) {
                return Err(invalid("the name is already used in linked-groups".into()));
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
                if component.calver_pattern != self.components[&members[0]].calver_pattern {
                    return Err(invalid(format!(
                        "component '{name}' has a different effective calver-pattern"
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn initial_version_for<'a>(
        &'a self,
        component: Option<&'a Component>,
    ) -> &'a StableVersion {
        component
            .and_then(|c| c.initial_version.as_ref())
            .unwrap_or(&self.initial_version)
    }

    pub fn release_scheme<'a>(&'a self, component: Option<&'a Component>) -> &'a dyn ReleaseScheme {
        match component {
            Some(c) => c.version_scheme.with_pattern(&c.calver_pattern),
            None => self.calver_pattern.as_ref().map_or_else(
                || self.version_scheme.implementation(),
                |pattern| self.version_scheme.with_pattern(pattern),
            ),
        }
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

#[cfg(test)]
#[path = "schema.rs"]
mod schema;
