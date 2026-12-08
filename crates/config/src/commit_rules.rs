//! Translate individual messages using the module pinned by the selected configuration.
use crate::{
    Config,
    plugins::{Plugin, PluginKind, WasmPlugin},
};
use bumpthis_core::{Commit, Diagnostic};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

#[derive(Debug, Clone)]
pub struct CommitRules {
    name: String,
    plugin: Plugin,
    root: PathBuf,
    revision: Option<String>,
    module: Arc<OnceLock<Result<WasmPlugin, Diagnostic>>>,
}

pub enum Classification {
    Pass,
    Ignore,
    Classified(Commit),
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Reply {
    Pass {},
    Ignore {},
    Classify {
        #[serde(rename = "type")]
        kind: String,
        scope: Option<String>,
        breaking: bool,
        text: String,
    },
}

impl Config {
    pub fn commit_rules(&self) -> Result<Option<&CommitRules>, Diagnostic> {
        if let Some(rules) = &self.commit_rules {
            rules.module()?;
        }
        Ok(self.commit_rules.as_ref())
    }
}

impl CommitRules {
    pub(crate) fn select(
        plugins: &BTreeMap<String, Plugin>,
        root: &Path,
        revision: Option<&str>,
    ) -> Result<Option<Self>, Diagnostic> {
        let mut rules = plugins
            .iter()
            .filter(|(_, p)| p.kind == PluginKind::CommitRules);
        let Some((name, plugin)) = rules.next() else {
            return Ok(None);
        };
        if let Some((other, _)) = rules.next() {
            return Err(Diagnostic::new(
                "config.invalid_setting",
                format!("Conflicting commit rule plugins {name} and {other}."),
                "Declare one commit-rules plugin for the repository.",
            ));
        }
        Ok(Some(Self {
            name: name.clone(),
            plugin: plugin.clone(),
            root: root.into(),
            revision: revision.map(str::to_owned),
            module: Default::default(),
        }))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn module(&self) -> Result<&WasmPlugin, Diagnostic> {
        self.module
            .get_or_init(|| {
                self.plugin
                    .load_wasm(&self.name, &self.root, self.revision.as_deref())
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn classify(&self, message: &str) -> Result<Classification, Diagnostic> {
        let message = message.trim_end_matches(['\r', '\n']);
        let result = self
            .module()?
            .call(&serde_json::json!({"message":message}))?;
        Ok(match result {
            Reply::Pass {} => Classification::Pass,
            Reply::Ignore {} => Classification::Ignore,
            Reply::Classify {
                kind,
                scope,
                breaking,
                text,
            } => {
                if !bumpthis_core::valid_type(&kind)
                    || text.trim().is_empty()
                    || text.contains(['\n', '\r'])
                    || scope
                        .as_ref()
                        .is_some_and(|s| s.trim().is_empty() || s.contains(['(', ')', '\n', '\r']))
                {
                    return Err(Diagnostic::new(
                        "plugin.invalid",
                        format!(
                            "Plugin {} returned an invalid type, scope or text.",
                            self.name
                        ),
                        "Return a commit type, optional scope and a single nonempty line of text.",
                    ));
                }
                Classification::Classified(Commit {
                    kind,
                    scope,
                    breaking,
                    description: text,
                    body: None,
                    footers: Vec::new(),
                })
            }
        })
    }
}
