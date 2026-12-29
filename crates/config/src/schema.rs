use super::*;
use serde_json::{Value, json};

pub(super) const STABLE_VERSION: &str =
    r"^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$";
pub(super) const CALVER_PATTERN: &str =
    r"^(YYYY|YY)(\.(0?M(\.0?D)?|0?W))?(\.(MINOR(\.MICRO)?|MICRO))?$";
pub(super) const INITIAL_VERSION: &str = r"^(?:(?:0|[1-9][0-9]*)(?:(?:\.(?:0|[1-9][0-9]*)){2}(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?)?|\s*[vV]?[0-9]+(?:\.[0-9]+){2}\s*)$";
pub(super) const RELEASE_AS: &str = r"^(?:(?:0|[1-9][0-9]*)(?:(?:\.(?:0|[1-9][0-9]*)){2}(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?)?|\s*[vV]?[0-9]+(?:\.[0-9]+){2}(?:-[0-9]+|[-_.]?(?:[pP][oO][sS][tT]|[rR][eE][vV]|[rR])[-_.]?[0-9]*)?\s*)$";

const FOUR_PART_VERSION: &str = r"^(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){3}$";

pub(super) fn configured_version_pattern(pattern: &str) -> String {
    let existing = pattern.trim_matches(['^', '$']);
    let four_part = FOUR_PART_VERSION.trim_matches(['^', '$']);
    format!(r"^(?:{existing}|{four_part})$")
}

pub(super) fn maintenance_range_pattern() -> String {
    let version = STABLE_VERSION.trim_matches(['^', '$']);
    format!(r"^\s*\[\s*{version}\s*,\s*{version}\s*\)\s*$")
}

pub(super) fn artifact_names(schema: &mut schemars::Schema) {
    let names = &mut schema.as_object_mut().unwrap()["additionalProperties"];
    names["minItems"] = json!(1);
    names["uniqueItems"] = json!(true);
    names["items"]["pattern"] = json!("^[A-Za-z0-9]([A-Za-z0-9._-]*[A-Za-z0-9_-])?$");
}

fn document() -> Value {
    let generator = schemars::generate::SchemaSettings::draft07().into_generator();
    let mut schema = serde_json::to_value(generator.into_root_schema_for::<Settings>()).unwrap();
    let pep440 = json!({
        "required": ["version-scheme"],
        "properties": {"version-scheme": {"const": "pep440"}}
    });
    let without_build = json!({"properties": {"initial-version": {"pattern": "^[^+]*$"}}});
    let sequential = json!({
        "required": ["version-scheme"],
        "properties": {"version-scheme": {"const": "sequential"}}
    });
    let version_fields = |constraint: Value| {
        json!({"properties": {
            "initial-version": constraint,
            "release-as": constraint
        }})
    };
    let integer_pattern = "^(0|[1-9][0-9]*)$";
    let integer_versions = version_fields(json!({"pattern": integer_pattern}));
    let four_part = json!({
        "required": ["version-scheme"],
        "properties": {"version-scheme": {"const": "four-part"}}
    });
    let four_part_fields = version_fields(json!({"pattern": FOUR_PART_VERSION}));
    let dotted_versions =
        version_fields(json!({"not": {"type": "string", "pattern": integer_pattern}}));
    let with_inherited = |mut fields: Value| {
        fields["properties"]["components"] = json!({"additionalProperties": {
            "if": {"properties": {"version-scheme": {"type": "null"}}},
            "then": {"properties": fields["properties"]}
        }});
        fields
    };
    let component = &mut schema["definitions"]["ComponentSettings"];
    component["if"] = pep440.clone();
    component["then"] = without_build.clone();
    component["allOf"] = json!([
        {
            "if": {
                "required": ["version-scheme"],
                "properties": {"version-scheme": {"type": "string"}}
            },
            "then": {"if": sequential, "then": integer_versions, "else": dotted_versions}
        },
        {"if": four_part, "then": four_part_fields}
    ]);
    schema["allOf"] = json!([
        {
            "if": pep440,
            "then": {"properties": {
                "initial-version": without_build["properties"]["initial-version"],
                "components": {"additionalProperties": {
                    "if": {"properties": {"version-scheme": {"type": "null"}}},
                    "then": without_build
                }}
            }}
        },
        {
            "if": {"required": ["initial-version"], "properties": {
                "initial-version": {"type": "string", "pattern": "\\+"}
            }},
            "then": {"properties": {"components": {"additionalProperties": {
                "if": pep440,
                "then": {"required": ["initial-version"], "properties": {
                    "initial-version": {"type": "string"}
                }}
            }}}}
        },
        {
            "if": sequential,
            "then": with_inherited(integer_versions),
            "else": with_inherited(dotted_versions)
        },
        {
            "if": four_part,
            "then": with_inherited(four_part_fields)
        }
    ]);
    schema
}

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/schema/bumpthis.schema.json");

#[test]
fn published_schema_matches_the_configuration_types() {
    let published: Value = serde_json::from_slice(&std::fs::read(FILE).unwrap()).unwrap();
    assert_eq!(
        published,
        document(),
        "regenerate with cargo test -p bumpthis-config write_config_schema -- --ignored"
    );
}

#[test]
#[ignore = "regenerates the release asset"]
fn write_config_schema() {
    std::fs::write(
        FILE,
        serde_json::to_string_pretty(&document()).unwrap() + "\n",
    )
    .unwrap();
}

#[test]
fn schema_and_loader_agree_on_configuration_structure() {
    let validator = jsonschema::validator_for(&document()).unwrap();
    for (valid, config) in [
        (true, json!({"fast-forward-integration-branches": true})),
        (false, json!({"fast-forward-integration-branches": "yes"})),
        (
            true,
            json!({"dependency-updates": {"exclude": ["templates/**/package.json"]}}),
        ),
        (
            false,
            json!({"dependency-updates": {"exclude": "templates/**/package.json"}}),
        ),
        (false, json!({"dependency-updates": {"exclude": [""]}})),
        (
            false,
            json!({"dependency-updates": {"excludes": ["Cargo.toml"]}}),
        ),
        (
            true,
            json!({"$schema": "offline", "type-bumps": {"docs": "minor"}, "components": {"api": {"changelog-authors": true}}}),
        ),
        (
            true,
            json!({"signoff": "", "tag-template": "v{version}", "maintenance-branches": {"1.x": "[1.0.0, 2.0.0)"}, "changelog-date-format": "%F"}),
        ),
        (
            true,
            json!({"signoff": "Release Bot <bot@example.com>", "components": {"api": {"tag-template": "{version}-{component}", "path": "./lib/api"}}}),
        ),
        (
            true,
            json!({"components":{"api":{"tag-template":"v{version}-api"}}}),
        ),
        (
            true,
            json!({"version-scheme":"calver","calver-pattern":"YY.0W","components":{"api":{"calver-pattern":"YYYY.0M.0D.MINOR.MICRO"}}}),
        ),
        (
            false,
            json!({"version-scheme":"calver","calver-pattern":"YY.M.W"}),
        ),
        (
            true,
            json!({"release-commands":{"before-commit":{"argv":["generate"],"paths":["release/versions"]}}}),
        ),
        (
            false,
            json!({"release-commands":{"before-commit":{"argv":[]}}}),
        ),
        (
            false,
            json!({"release-commands":{"after-publication":{"argv":["notify"],"paths":["versions"]}}}),
        ),
        (
            true,
            json!({"release-commands":{"before-publication":{"argv":["pnpm","install"],"env":["HOME"]}}}),
        ),
        (
            false,
            json!({"release-commands":{"before-publication":{"argv":["build"],"paths":["dist"]}}}),
        ),
        (
            false,
            json!({"release-commands":{"before-publication":{"argv":[""]}}}),
        ),
        (true, json!({"npm-pack":"auto"})),
        (true, json!({"npm-pack":"npm"})),
        (true, json!({"npm-pack":"pnpm"})),
        (false, json!({"npm-pack":"yarn"})),
        (false, json!({"components":{"api":{"npm-pack":"npm"}}})),
        (
            true,
            json!({"plugins":{"index":{"kind":"registry","path":"index.py","sha256":"0".repeat(64),"env":["TWINE_PASSWORD"]}},"publish":{".":"plugin:index"}}),
        ),
        (
            true,
            json!({"plugins":{"rules":{"kind":"commit-rules","url":"https://example.org/rules","sha256":"a".repeat(64)}}}),
        ),
        (
            false,
            json!({"plugins":{"rules":{"kind":"commit-rules","path":"tools/rules","url":"https://example.org/rules","sha256":"a".repeat(64)}}}),
        ),
        (
            false,
            json!({"plugins":{"rules":{"kind":"commit-rules","path":"tools/rules"}}}),
        ),
        (
            true,
            json!({"plugins":{"packages":{"kind":"registry","platforms":{"linux-x86_64":{"url":"https://example.org/program","sha256":"a".repeat(64)}}}}}),
        ),
        (
            false,
            json!({"plugins":{"rules":{"kind":"commit-rules","url":"http://example.org/rules","sha256":"a".repeat(64)}}}),
        ),
        (false, json!({"tag-template":"v{ver}"})),
        (
            false,
            json!({"components":{"api":{"tag-template":"{version}-{version}"}}}),
        ),
        (false, json!({"changeset-dir":"notes/../files"})),
        (false, json!({"comment-mention":"/bump this"})),
        (false, json!({"signoff":"Release Bot"})),
        (false, json!({"maintenance-branches":{"1.x":"1.x"}})),
        (false, json!({"components":{"api":{"path":"../api"}}})),
        (
            false,
            json!({"version-files":[{"path":"","updater":"plain"}]}),
        ),
        (false, json!({"version-markers":{"":["VERSION"]}})),
        (
            false,
            json!({"verification":{"artifacts":{".":["dist/cli.tgz"]}}}),
        ),
        (false, json!({"linked-groups":{"app":[]}})),
        (false, json!({"version-families":{"app":[]}})),
        (false, json!({"changelog-date-format":"%Y"})),
        (
            false,
            json!({"changelog-sections":[{"type":" fix","section":"Fixes"}]}),
        ),
        (false, json!({"$schema": null})),
        (false, json!({"release-as": "1.0.0-rc.1"})),
        (
            false,
            json!({"version-scheme": "pep440", "components": {"app": {"initial-version": "118"}}}),
        ),
        (
            true,
            json!({"version-scheme": "sequential", "initial-version": "118", "release-as": "119"}),
        ),
        (
            false,
            json!({"version-scheme": "sequential", "components": {"app": {"initial-version": "1.0.0"}}}),
        ),
        (
            true,
            json!({"version-scheme": "pep440", "release-as": "1.0.0.post1"}),
        ),
        (
            true,
            json!({"version-scheme": "four-part", "initial-version": "1.0.0.1", "components": {"api": {"release-as": "1.0.1.2"}}}),
        ),
        (
            false,
            json!({"version-scheme": "four-part", "components": {"api": {"initial-version": "1.0.0"}}}),
        ),
        (
            true,
            json!({"initial-version": "1.0.0+build", "components": {"api": {"version-scheme": "pep440", "initial-version": "1.0.0"}}}),
        ),
        (
            false,
            json!({"version-scheme": "pep440", "initial-version": "1.0.0+build"}),
        ),
        (
            false,
            json!({"components": {"api": {"version-scheme": "pep440", "initial-version": "1.0.0+build"}}}),
        ),
        (
            false,
            json!({"version-scheme": "pep440", "components": {"api": {"initial-version": "1.0.0+build"}}}),
        ),
        (
            false,
            json!({"initial-version": "1.0.0+build", "components": {"api": {"version-scheme": "pep440"}}}),
        ),
        (
            true,
            json!({"version-scheme": "pep440", "components": {"api": {"version-scheme": "semver", "initial-version": "1.0.0+build"}}}),
        ),
        (false, json!({"components": {"api": {"typo": false}}})),
        (false, json!({"type-bumps": {"docs": "small"}})),
        (false, json!({"version-files": [{"path": "VERSION"}]})),
        (
            false,
            json!({"changelog-sections": [{"type": "fix", "typo": true}]}),
        ),
    ] {
        assert_eq!(validator.is_valid(&config), valid, "{config}");
        let loaded = serde_json::from_value::<Settings>(config.clone())
            .ok()
            .and_then(|s| s.resolve().ok());
        assert_eq!(loaded.is_some(), valid, "{config}");
    }
}
