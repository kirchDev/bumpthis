use super::{
    Diagnostic, Effect, Path, RP_CONFIG, Unmapped, Updater, Value, VersionFile, file_text, invalid,
    presets,
};
use std::collections::BTreeSet;

pub(super) struct Project<'a> {
    root: &'a Path,
    revision: Option<&'a str>,
    prefix: String,
}

impl<'a> Project<'a> {
    pub(super) fn new(
        root: &'a Path,
        revision: Option<&'a str>,
        directory: &str,
    ) -> Result<Self, Diagnostic> {
        if directory.is_empty()
            || Path::new(directory).components().any(|part| {
                !matches!(
                    part,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            })
        {
            return Err(invalid(
                RP_CONFIG,
                format!("Invalid package path '{directory}'."),
            ));
        }
        Ok(Self {
            root,
            revision,
            prefix: if directory == "." {
                String::new()
            } else {
                format!("{directory}/")
            },
        })
    }

    fn source(&self, path: &str) -> Result<Option<String>, Diagnostic> {
        let files = crate::manifest_files(self.root, self.revision, &[path.to_owned()].into())?;
        files
            .get(path)
            .map(|file| file_text(path, file).map(str::to_owned))
            .transpose()
    }

    pub(super) fn chart_name(&self) -> Result<String, Diagnostic> {
        let path = format!("{}Chart.yaml", self.prefix);
        let source = self
            .source(&path)?
            .ok_or_else(|| invalid(&path, "Cannot determine Helm component without Chart.yaml."))?;
        let chart: Value = serde_yaml_ng::from_str(&source).map_err(|e| invalid(&path, e))?;
        chart["name"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| invalid(&path, "Expected a Helm chart name."))
    }

    fn paths(&self, pattern: &str, literal: bool) -> Result<Vec<String>, Diagnostic> {
        let spec = if literal {
            format!(":(top,literal){}{pattern}", self.prefix)
        } else {
            format!(
                ":(top,glob){}{pattern}",
                self.prefix
                    .replace('\\', "\\\\")
                    .replace('*', "\\*")
                    .replace('?', "\\?")
                    .replace('[', "\\[")
            )
        };
        bumpthis_git::workspace_paths(self.root, self.revision, &[spec])
    }

    pub(super) fn strategy_files(
        &self,
        kind: &str,
        name: &str,
        version_file: Option<&str>,
        findings: &mut Vec<Unmapped>,
    ) -> Result<Vec<VersionFile>, Diagnostic> {
        use Updater::*;
        let mut files = Vec::new();
        let mut notice = |path: &str, what: &str| {
            findings.push(Unmapped::new(
                RP_CONFIG,
                path,
                &Value::Null,
                Some(name),
                Effect::Presentation(format!("not migrated: {what}")),
            ))
        };
        let mut candidates = Vec::new();
        let mut add = |pattern: &str, literal: bool, updater, key| -> Result<(), Diagnostic> {
            for path in self.paths(pattern, literal)? {
                candidates.push((path, updater, key));
            }
            Ok(())
        };
        match kind {
            "java" | "maven" => {
                notice(
                    kind,
                    "Java snapshot releases and Java-specific released-version annotations",
                );
                if kind == "maven" {
                    add("**/pom.xml", false, Xml, None)?;
                }
            }
            "go" => {
                if let Some(file) = version_file {
                    add(file, true, Go, Some("Version"))?;
                }
            }
            "bazel" => add(version_file.unwrap_or("MODULE.bazel"), true, Bazel, None)?,
            "ruby" => {
                let conventional = format!("lib/{}/version.rb", name.replace('-', "/"));
                add(version_file.unwrap_or(&conventional), true, Ruby, None)?;
                add("Gemfile.lock", true, GemfileLock, Some(name))?;
            }
            "php" => {
                add("composer.json", true, Json, Some("$.version"))?;
                add("VERSION", true, Plain, None)?;
            }
            "python" => {
                let path = format!("{}pyproject.toml", self.prefix);
                let project: Option<toml::Value> = self
                    .source(&path)?
                    .map(|s| toml::from_str(&s).map_err(|e| invalid(&path, e)))
                    .transpose()?;
                let project_name = project
                    .as_ref()
                    .and_then(|v| {
                        v.get("project")
                            .and_then(|p| p.get("name"))
                            .or_else(|| v.get("tool")?.get("poetry")?.get("name"))
                    })
                    .and_then(toml::Value::as_str)
                    .unwrap_or(name);
                for module in
                    BTreeSet::from([project_name.to_owned(), project_name.replace('-', "_")])
                {
                    for base in ["", "src/"] {
                        add(&format!("{base}{module}/__init__.py"), true, Python, None)?;
                    }
                }
                for file in ["setup.cfg", "setup.py"] {
                    add(file, true, Python, None)?;
                }
                add("**/version.py", false, Python, None)?;
                if project
                    .as_ref()
                    .is_some_and(|p| p.get("tool").and_then(|v| v.get("poetry")).is_some())
                {
                    notice(&path, "Poetry-specific project version updates");
                }
                if self.source("changelog.json")?.is_some() {
                    notice("changelog.json", "Python machine-readable changelog");
                }
            }
            "ocaml" => {
                add("dune-project", true, Ocaml, None)?;
                for pattern in ["**/*.opam", "**/*.opam.locked"] {
                    add(pattern, false, Ocaml, None)?;
                }
                add("**/*.json", false, Json, Some("$.version"))?;
            }
            "terraform-module" => {
                for pattern in ["**/versions.tf", "**/versions.tf.tmpl"] {
                    add(pattern, false, TerraformModule, None)?;
                }
                add("**/metadata.yaml", false, Yaml, Some("$.spec.info.version"))?;
                for pattern in ["**/README.md", "**/readme.md"] {
                    for path in self.paths(pattern, false)? {
                        notice(
                            &path,
                            "Terraform module version constraints in README examples",
                        );
                    }
                }
            }
            _ => {
                for &(pattern, updater, key) in presets::patterns(kind) {
                    add(pattern, false, updater, key)?;
                }
            }
        }
        if let Some(custom) = version_file
            && matches!(kind, "go" | "ruby" | "bazel")
            && !candidates
                .iter()
                .any(|(path, _, _)| path == &format!("{}{custom}", self.prefix))
        {
            notice(custom, "configured version-file is absent");
        }
        for (path, updater, key) in candidates {
            if kind == "ocaml"
                && path
                    .strip_prefix(&self.prefix)
                    .is_some_and(|p| p.starts_with("esy.lock"))
            {
                continue;
            }
            let mut file = presets::file(path.clone(), updater, key);
            match updater {
                Json if matches!(kind, "php" | "ocaml") => {
                    let source = self
                        .source(&path)?
                        .ok_or_else(|| invalid(&path, "Missing package file."))?;
                    let package: Value =
                        serde_json::from_str(&source).map_err(|e| invalid(&path, e))?;
                    if kind == "php" && package.get("replace").is_some() {
                        notice(&path, "Composer package replacement versions");
                    }
                    if package.get("version").is_none() {
                        continue;
                    }
                }
                Xml if kind == "maven" => {
                    let source = self
                        .source(&path)?
                        .ok_or_else(|| invalid(&path, "Missing POM."))?;
                    let doc = roxmltree::Document::parse(&source).map_err(|e| invalid(&path, e))?;
                    let root = doc.root_element();
                    let direct = root.children().any(|n| n.has_tag_name("version"));
                    let suffix = if direct {
                        ""
                    } else {
                        "/*[local-name()='parent']"
                    };
                    file.key = Some(format!(
                        "/*[local-name()='project']{suffix}/*[local-name()='version']"
                    ));
                    if source.contains("x-release-please-") {
                        files.push(presets::file(path.clone(), Generic, None));
                    }
                }
                Expo => {
                    let package = format!("{}package.json", self.prefix);
                    if let Some(text) = self.source(&package)? {
                        let doc: Value =
                            serde_json::from_str(&text).map_err(|e| invalid(&package, e))?;
                        file.key = [
                            "dependencies",
                            "devDependencies",
                            "peerDependencies",
                            "optionalDependencies",
                        ]
                        .iter()
                        .find_map(|section| doc[*section]["expo"].as_str())
                        .map(str::to_owned);
                    }
                }
                Python | KrmBlueprint => {
                    let text = self
                        .source(&path)?
                        .ok_or_else(|| invalid(&path, "Missing strategy file."))?;
                    if updater == KrmBlueprint && !text.contains("cnrm.cloud.google.com/blueprint")
                    {
                        continue;
                    }
                    if !file.has_literal(&text) {
                        if updater == Python && text.contains("__version__") {
                            // Source versions may use PEP 440 rather than SemVer.
                            files.push(file);
                        } else {
                            notice(&path, "no supported version target found");
                        }
                        continue;
                    }
                }
                _ => {}
            }
            files.push(file);
        }
        Ok(files)
    }
}
