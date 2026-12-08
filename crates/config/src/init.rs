//! Prepare a native configuration from working-copy release settings.
use crate::{Files, NAMES, Settings, discovery, foreign, working_files, working_foreign};
use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{RootFile, head_commit, worktree_root};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

const SCHEMA_URL: &str =
    "https://github.com/kirchDev/bumpthis/releases/latest/download/bumpthis.schema.json";

pub struct InitPlan {
    root: PathBuf,
    destination: PathBuf,
    original: Files,
    pub contents: String,
    pub omissions: Option<String>,
}

impl InitPlan {
    pub fn prepare(directory: &Path, source: Option<&str>) -> Result<Self, Diagnostic> {
        let root = worktree_root(directory)?;
        // On Windows, `canonicalize` returns a verbatim path that many programs cannot open.
        let root = if cfg!(windows) {
            std::path::absolute(root)
        } else {
            root.canonicalize()
        }
        .map_err(|e| write_error(directory, e))?;
        let original = working_files(&root, &NAMES)?;
        let name = match original.first_key_value() {
            None => NAMES[0],
            Some(_) if original.len() > 1 => return Err(crate::multiple_native_files(&original)),
            Some((name, RootFile::NonRegular)) => {
                return Err(Diagnostic::new(
                    "config.non_regular_file",
                    "Expected a regular destination file.",
                    "Move the non-regular entry before running init.",
                )
                .at(Location::File(name.clone())));
            }
            Some((name, _)) => name,
        };
        let destination = root.join(name);
        let files = working_foreign(&root, &foreign::names(source)?, source)?;
        let config = if files.is_empty() {
            discovery::preview(&root, head_commit(&root)?.as_deref(), false)?.config
        } else {
            foreign::parse(&root, None, &files)?
        };
        let omissions = config.import_notice(None)?;
        let mut settings = Settings::from_import(&config);
        let contents = match name {
            "bumpthis.toml" => {
                let body =
                    toml::to_string_pretty(&settings).map_err(|e| write_error(&destination, e))?;
                format!("#:schema {SCHEMA_URL}\n{body}")
            }
            "bumpthis.yaml" => {
                let body =
                    yaml_serde::to_string(&settings).map_err(|e| write_error(&destination, e))?;
                format!("# yaml-language-server: $schema={SCHEMA_URL}\n{body}")
            }
            "bumpthis.json" => {
                settings.schema = SCHEMA_URL.into();
                serde_json::to_string_pretty(&settings).map_err(|e| write_error(&destination, e))?
                    + "\n"
            }
            _ => unreachable!("only native config names are requested"),
        };
        settings.resolve()?;
        Ok(Self {
            root,
            destination,
            original,
            contents,
            omissions,
        })
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    pub fn replaces_existing(&self) -> bool {
        !self.original.is_empty()
    }

    /// Publish the preview after the caller has collected the required confirmations.
    pub fn write(&self) -> Result<(), Diagnostic> {
        let temp = self.root.join(".bumpthis-init.lock");
        let file = File::create_new(&temp).map_err(|e| write_error(&temp, e))?;
        let result = self.publish(&temp, file);
        if result.is_err() || !self.replaces_existing() {
            fs::remove_file(&temp).map_err(|e| write_error(&temp, e))?;
        }
        result
    }

    fn publish(&self, temp: &Path, mut file: File) -> Result<(), Diagnostic> {
        let io_error = |e| write_error(&self.destination, e);
        if self.replaces_existing() {
            let mode = fs::symlink_metadata(&self.destination)
                .map_err(io_error)?
                .permissions();
            file.set_permissions(mode).map_err(io_error)?;
        }
        file.write_all(self.contents.as_bytes()).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        drop(file);
        if working_files(&self.root, &NAMES)? != self.original {
            return Err(Diagnostic::new(
                "config.destination_changed",
                "The configuration files changed after the preview.",
                "Run init again to preview the current destination.",
            )
            .at(Location::File(self.destination.display().to_string())));
        }
        if self.replaces_existing() {
            fs::rename(temp, &self.destination).map_err(io_error)
        } else {
            // Linking the complete file fails if the destination now exists.
            fs::hard_link(temp, &self.destination).map_err(io_error)
        }
    }
}

fn write_error(path: &Path, error: impl ToString) -> Diagnostic {
    Diagnostic::new(
        "config.write_failed",
        error.to_string(),
        "Check the destination and retry init.",
    )
    .at(Location::File(path.display().to_string()))
}
