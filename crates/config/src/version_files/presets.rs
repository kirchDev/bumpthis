//! Conventional file names used by release-please strategies.
use crate::{Updater, VersionFile};
use Updater::*;

pub(crate) const MAVEN: &str = "/*[local-name()='project']/*[local-name()='version'] | /*[local-name()='project' and not(*[local-name()='version'])]/*[local-name()='parent']/*[local-name()='version']";

/// Each pattern is relative to the configured package directory.
pub(crate) fn patterns(kind: &str) -> &'static [(&'static str, Updater, Option<&'static str>)] {
    match kind {
        "php" => &[("composer.json", Json, Some("$.version"))],
        "maven" | "java" => &[("pom.xml", Xml, Some(MAVEN))],
        "helm" => &[("Chart.yaml", Yaml, Some("$.version"))],
        "dart" => &[("pubspec.yaml", Dart, None)],
        "elixir" => &[("mix.exs", Elixir, None)],
        "r" => &[("DESCRIPTION", R, None)],
        "bazel" => &[("MODULE.bazel", Bazel, None)],
        "sfdx" => &[("sfdx-project.json", Sfdx, None)],
        "expo" => &[("app.json", Expo, None)],
        "go" => &[("version.go", Go, Some("Version"))],
        "python" => &[
            ("setup.py", Python, None),
            ("setup.cfg", Python, None),
            ("**/__init__.py", Python, None),
            ("**/version.py", Python, None),
        ],
        "ruby" => &[
            ("lib/**/version.rb", Ruby, None),
            ("Gemfile.lock", GemfileLock, None),
        ],
        "ocaml" => &[
            ("dune-project", Ocaml, None),
            ("*.opam", Ocaml, None),
            ("*.opam.locked", Ocaml, None),
            ("esy.json", Json, Some("$.version")),
        ],
        "terraform-module" => &[
            ("**/versions.tf", TerraformModule, None),
            ("**/versions.tf.tmpl", TerraformModule, None),
            ("metadata.yaml", Yaml, Some("$.version")),
        ],
        "krm-blueprint" => &[
            ("**/*.yaml", KrmBlueprint, None),
            ("**/*.yml", KrmBlueprint, None),
        ],
        _ => &[],
    }
}

pub(crate) fn file(path: String, updater: Updater, key: Option<&str>) -> VersionFile {
    VersionFile {
        path,
        updater,
        component: None,
        key: key.map(str::to_owned),
    }
}

pub(crate) fn manifest(path: &str) -> Option<VersionFile> {
    let name = path.rsplit('/').next()?;
    if name == "pom.xml" {
        return Some(file(
            path.to_owned(),
            Xml,
            Some("/*[local-name()='project']/*[local-name()='version']"),
        ));
    }
    [
        "php", "helm", "dart", "r", "elixir", "bazel", "ocaml", "sfdx", "expo",
    ]
    .into_iter()
    .flat_map(patterns)
    .find(|(pattern, _, _)| *pattern == name)
    .map(|(_, u, k)| file(path.to_owned(), *u, *k))
}
