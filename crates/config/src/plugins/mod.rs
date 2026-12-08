//! Verified plugin inputs shared by CLI commands and read-only previews.
mod files;
mod install;
mod wasm;
pub use wasm::WasmPlugin;

use bumpthis_core::Diagnostic;
use bumpthis_git::{RootFile, read_root_files_bounded};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io, path::Path};

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginKind {
    Registry,
    VersionFile,
    CommitRules,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    pub url: String,
    #[cfg_attr(test, schemars(regex(pattern = "^[a-fA-F0-9]{64}$")))]
    pub sha256: String,
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Source {
    Local {
        path: String,
        #[cfg_attr(test, schemars(regex(pattern = "^[a-fA-F0-9]{64}$")))]
        sha256: String,
    },
    Remote(Download),
    Platforms {
        platforms: BTreeMap<String, Download>,
    },
}

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(test, schemars(transform = plugin_schema))]
pub struct Plugin {
    pub kind: PluginKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpreter: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<String>,
    #[serde(flatten)]
    pub source: Source,
}

fn error(name: &str, message: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::new(
        "plugin.invalid",
        format!("Plugin {name}: {message}"),
        "Check the plugin configuration, file and SHA-256.",
    )
}

fn check_pin(name: &str, pin: &str) -> Result<(), Diagnostic> {
    if pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(error(name, "expected a 64-digit hexadecimal SHA-256"))
    }
}

fn verify(name: &str, pin: &str, bytes: &[u8]) -> Result<(), Diagnostic> {
    if !hex::encode(Sha256::digest(bytes)).eq_ignore_ascii_case(pin) {
        return Err(Diagnostic::new(
            "plugin.pin_mismatch",
            format!("Plugin {name}: SHA-256 mismatch."),
            "Restore the pinned file or reinstall the configured download with `bumpthis plugin install`.",
        ));
    }
    Ok(())
}

pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

impl Plugin {
    pub(crate) fn validate(&self, name: &str) -> Result<(), Diagnostic> {
        if name.trim().is_empty() {
            return Err(error(name, "empty plugin name"));
        }
        if self.interpreter.as_ref().is_some_and(|s| {
            self.kind != PluginKind::Registry || s.trim().is_empty() || s.contains('\0')
        }) {
            return Err(error(
                name,
                "only registry programs may specify an interpreter name",
            ));
        }
        if !self.env.is_empty()
            && (self.kind != PluginKind::Registry
                || self
                    .env
                    .iter()
                    .any(|key| key.is_empty() || key.contains(['=', '\0'])))
        {
            return Err(error(
                name,
                "expected environment variable names for a registry program",
            ));
        }
        let downloads: Vec<_> = match &self.source {
            Source::Local { path, sha256 } => {
                if path.contains(['\\', ':', '\0'])
                    || path
                        .split('/')
                        .any(|p| matches!(p, "" | "." | "..") || p.eq_ignore_ascii_case(".git"))
                {
                    return Err(error(name, "expected a repository-relative file"));
                }
                return check_pin(name, sha256);
            }
            Source::Remote(d) => vec![d],
            Source::Platforms { platforms } => {
                if self.kind != PluginKind::Registry || platforms.is_empty() {
                    return Err(error(
                        name,
                        "platform downloads require a registry and at least one platform",
                    ));
                }
                platforms.values().collect()
            }
        };
        for d in downloads {
            if !url::Url::parse(&d.url).is_ok_and(|url| url.scheme() == "https" && url.has_host()) {
                return Err(error(name, "expected an HTTPS URL"));
            }
            check_pin(name, &d.sha256)?;
        }
        Ok(())
    }

    fn download(&self, name: &str) -> Result<Option<&Download>, Diagnostic> {
        match &self.source {
            Source::Local { .. } => Ok(None),
            Source::Remote(d) => Ok(Some(d)),
            Source::Platforms { platforms } => platforms
                .get(&platform())
                .map(Some)
                .ok_or_else(|| error(name, format!("no download for {}", platform()))),
        }
    }

    /// Return the exact bytes a registry caller may execute. Read local sources at
    /// the configuration revision (None selects the working copy). Never download.
    pub fn verified_bytes(
        &self,
        name: &str,
        root: &Path,
        revision: Option<&str>,
    ) -> Result<Vec<u8>, Diagnostic> {
        self.validate(name)?;
        let missing = || {
            Diagnostic::new(
                "plugin.missing",
                format!("Plugin {name} is missing."),
                "Restore the repository file or run `bumpthis plugin install` for downloads.",
            )
        };
        let read_error = |e: io::Error| {
            if e.kind() == io::ErrorKind::NotFound {
                missing()
            } else {
                error(name, e)
            }
        };
        let limit = self.kind.size_limit();
        let (pin, bytes) = if let Source::Local { path, sha256 } = &self.source {
            let bytes = if let Some(rev) = revision {
                match read_root_files_bounded(root, rev, &[path], limit)
                    .map_err(|e| {
                        if e.code == "git.file_too_large" {
                            error(name, e.message)
                        } else {
                            e
                        }
                    })?
                    .remove(path)
                {
                    Some(RootFile::Regular(bytes)) => bytes,
                    Some(RootFile::NonRegular) => {
                        return Err(error(name, "expected a regular file"));
                    }
                    None => return Err(missing()),
                }
            } else {
                files::read_repository(root, path, limit).map_err(read_error)?
            };
            (sha256, bytes)
        } else {
            let d = self.download(name)?.expect("remote source");
            let bytes = files::read_cached(&d.sha256, limit).map_err(read_error)?;
            (&d.sha256, bytes)
        };
        verify(name, pin, &bytes)?;
        Ok(bytes)
    }

    /// Verify and run a WebAssembly plugin, wrapping input and decoding its typed answer.
    pub fn run_wasm<T: DeserializeOwned>(
        &self,
        name: &str,
        root: &Path,
        revision: Option<&str>,
        input: &serde_json::Value,
    ) -> Result<T, Diagnostic> {
        self.load_wasm(name, root, revision)?.call(input)
    }

    /// Verify the pin and compile once before a series of independent calls.
    pub fn load_wasm(
        &self,
        name: &str,
        root: &Path,
        revision: Option<&str>,
    ) -> Result<WasmPlugin, Diagnostic> {
        if self.kind == PluginKind::Registry {
            return Err(error(name, "expected a WebAssembly plugin"));
        }
        let bytes = self.verified_bytes(name, root, revision)?;
        WasmPlugin::compile(name, &bytes)
    }
}

const MIB: u64 = 1024 * 1024;

impl PluginKind {
    fn size_limit(self) -> u64 {
        match self {
            Self::Registry => 64 * MIB,
            Self::VersionFile | Self::CommitRules => 8 * MIB,
        }
    }
}

#[cfg(test)]
// Draft 7 cannot combine a closed source object with the enclosing plugin fields.
// Lift the three flattened source alternatives into a single closed object.
pub(crate) fn plugin_schema(schema: &mut schemars::Schema) {
    use serde_json::json;
    let object = schema.as_object_mut().unwrap();
    object.remove("anyOf");
    let props = object["properties"].as_object_mut().unwrap();
    props.insert("path".into(), json!({"type":"string","minLength":1}));
    props.insert("url".into(), json!({"type":"string","pattern":"^https://"}));
    props.insert(
        "sha256".into(),
        json!({"type":"string","pattern":"^[a-fA-F0-9]{64}$"}),
    );
    props.insert("platforms".into(), json!({"type":"object","minProperties":1,"additionalProperties":{"$ref":"#/definitions/Download"}}));
    object.insert("additionalProperties".into(), json!(false));
    object.insert("oneOf".into(),json!([
        {"required":["path","sha256"],"not":{"anyOf":[{"required":["url"]},{"required":["platforms"]}]}},
        {"required":["url","sha256"],"not":{"anyOf":[{"required":["path"]},{"required":["platforms"]}]}},
        {"required":["platforms"],"properties":{"kind":{"const":"registry"}},"not":{"anyOf":[{"required":["path"]},{"required":["url"]},{"required":["sha256"]}]}}
    ]));
    object.insert("if".into(), json!({"required":["interpreter"]}));
    object.insert(
        "then".into(),
        json!({"properties":{"kind":{"const":"registry"}}}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    const EXAMPLE: &str = include_str!("../../tests/fixtures/plugins/answer.wat");

    #[test]
    fn config_and_verified_module() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("example.wasm");
        let bytes = wat::parse_str(EXAMPLE).unwrap();
        fs::write(&file, &bytes).unwrap();
        let config: crate::settings::Settings = toml::from_str(&format!(
            "[plugins.example]\nkind='version-file'\npath='example.wasm'\nsha256='{}'",
            hex::encode(Sha256::digest(&bytes))
        ))
        .unwrap();
        let plugin = &config.resolve().unwrap().plugins["example"];
        assert_eq!(
            plugin
                .run_wasm::<u32>("example", dir.path(), None, &json!({}))
                .unwrap(),
            42
        );
        let compiled = plugin.load_wasm("example", dir.path(), None).unwrap();
        fs::write(file, b"changed").unwrap();
        for _ in 0..2 {
            assert_eq!(compiled.call::<u32>(&json!({})).unwrap(), 42);
        }
        assert!(
            plugin
                .run_wasm::<u32>("example", dir.path(), None, &json!({}))
                .unwrap_err()
                .message
                .contains("SHA-256 mismatch")
        );
    }

    #[test]
    fn loading_names_the_plugin_and_the_compiler_limit() {
        let dir = tempfile::tempdir().unwrap();
        let module =
            wat::parse_str(format!("(module (func (param {})))", "i32 ".repeat(33))).unwrap();
        fs::write(dir.path().join("rules.wasm"), &module).unwrap();
        let plugin = Plugin {
            kind: PluginKind::CommitRules,
            interpreter: None,
            env: Vec::new(),
            source: Source::Local {
                path: "rules.wasm".into(),
                sha256: hex::encode(Sha256::digest(&module)),
            },
        };
        let err = plugin
            .load_wasm("rules", dir.path(), None)
            .err()
            .expect("compiler limit");
        assert!(
            err.message.contains("rules") && err.message.contains("32 parameters"),
            "{err}"
        );
    }

    #[test]
    fn host_rejects_bad_modules_and_answers() {
        for (src, reason) in [
            (
                EXAMPLE.replace("i64.const 4503599627370522", "(loop br 0) unreachable"),
                "fuel",
            ),
            (EXAMPLE.replace("17)", "257)"), "memory"),
            (EXAMPLE.replace("protocol", "corrupt!"), "protocol"),
            (
                EXAMPLE.replace("4503599627370522", "1048577"),
                "output exceeds",
            ),
            (
                EXAMPLE.replace("(module", "(module (import \"env\" \"clock\" (func))"),
                "imports",
            ),
        ] {
            let bytes = wat::parse_str(src).unwrap();
            let e = WasmPlugin::compile("example", &bytes)
                .and_then(|module| module.call::<Value>(&json!({})))
                .unwrap_err()
                .to_string();
            assert!(e.to_lowercase().contains(reason), "{reason}: {e}");
        }
    }

    use serde_json::Value;
}
