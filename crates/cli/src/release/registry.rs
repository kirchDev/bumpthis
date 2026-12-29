mod crates_io;
pub(crate) mod npm;
mod plugin;
mod preview;
mod trusted;

use crate::release_commands::{self, Versions};
use bumpthis_config::{
    Config, Registry, ReleaseCommand, dependencies_at_revision, version_files::package_name,
};
use bumpthis_core::{Diagnostic, ReleaseVersion};
use bumpthis_forge::IntegratedRelease;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

#[derive(Clone, Copy, clap::ValueEnum, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Target {
    CratesIo,
    Npm,
}

enum Destination {
    Plugin(plugin::Program),
    CratesIo,
    Npm(Result<npm::Registry, &'static str>),
}

pub(super) struct Package {
    dir: PathBuf,
    registry: Destination,
    oidc: bool,
    preview_tags: Option<bumpthis_git::TagFormat>,
    name: String,
    version: ReleaseVersion,
    main_version: ReleaseVersion,
    target_version: Option<String>,
}

/// Packages in dependency order and the command that prepares their checkout.
pub(super) struct Packages {
    before_publication: Option<ReleaseCommand>,
    versions: Versions,
    ordered: Vec<Package>,
}

fn invalid(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        "release.registry",
        message,
        "Check the registry record, package tooling and credentials, then rerun the same release.",
    )
}

pub(super) fn manifest(
    component: &str,
    registry: &Registry,
    files: &[String],
) -> Result<Option<String>, Diagnostic> {
    let filename = match registry {
        Registry::CratesIo => "Cargo.toml",
        Registry::Npm => "package.json",
        Registry::Plugin(_) => {
            return Ok(files
                .iter()
                .find(|f| Path::new(f).ends_with("pyproject.toml"))
                .or(files.first())
                .cloned());
        }
    };
    files
        .iter()
        .find(|f| Path::new(f).ends_with(filename))
        .cloned()
        .map(Some)
        .ok_or_else(|| {
            invalid(format!(
                "Published component '{component}' requires a {filename} package."
            ))
        })
}

pub(super) fn plan(
    root: &Path,
    commit: &str,
    config_revision: &str,
    config: &Config,
    mut pending: BTreeMap<String, (Option<String>, ReleaseVersion, Registry)>,
    sources: &BTreeMap<String, String>,
    versions: Versions,
) -> Result<Packages, Diagnostic> {
    let mut ordered = Vec::new();
    let edges = if pending.is_empty() {
        BTreeMap::new()
    } else {
        dependencies_at_revision(root, commit, config)?
    };
    while !pending.is_empty() {
        let next = pending
            .keys()
            .find(|key| {
                edges
                    .get(*key)
                    .into_iter()
                    .flatten()
                    .all(|dep| !pending.contains_key(dep))
            })
            .cloned()
            .ok_or_else(|| invalid("Registry publication has a cycle among released packages."))?;
        let (manifest, version, registry) = pending.remove(&next).unwrap();
        use bumpthis_core::VersionTarget;
        let target = match &registry {
            Registry::CratesIo => Some(VersionTarget::CratesIo),
            Registry::Npm => Some(VersionTarget::Npm),
            Registry::Plugin(_) => manifest
                .as_deref()
                .and_then(bumpthis_config::version_targets::manifest_target)
                .filter(|t| *t == VersionTarget::Pypi)
                .or_else(|| {
                    config
                        .version_targets
                        .get(&next)
                        .and_then(|settings| settings.get(&VersionTarget::Pypi))
                        .map(|_| VersionTarget::Pypi)
                }),
        };
        let details = target.and_then(|target| {
            bumpthis_config::version_targets::render_one(config, &next, target, &version)
        });
        if let Some(blocker) = details.as_ref().and_then(|t| t.blocker.clone()) {
            return Err(blocker);
        }
        let target_version = details.and_then(|t| t.version);
        let (name, source, dir) = if let Some(manifest) = manifest {
            let source = sources.get(&manifest).ok_or_else(|| {
                invalid(format!(
                    "Missing {manifest} for published component '{next}'."
                ))
            })?;
            (
                package_name(&manifest, source)?,
                source.as_str(),
                Path::new(&manifest).parent().unwrap().to_owned(),
            )
        } else {
            (
                next.clone(),
                "",
                config
                    .components
                    .get(&next)
                    .map(|c| c.path.clone())
                    .unwrap_or_default(),
            )
        };
        let registry = match registry {
            Registry::Plugin(target) => {
                let id = target.strip_prefix("plugin:").expect("validated registry");
                Destination::Plugin(plugin::Program::new(
                    id,
                    &config.plugins[id],
                    root,
                    config_revision,
                ))
            }
            Registry::CratesIo => Destination::CratesIo,
            Registry::Npm => Destination::Npm(npm::registry(
                &name,
                source,
                config.trusted_publishing,
                bumpthis_config::npm_project(root, commit, &dir)?,
                config.npm_pack,
            )),
        };
        let preview_tags = if version.preview_channel() == Some("nightly") {
            let component = config.components.get(&next);
            let template = component.map_or(&config.tag_template, |c| &c.tag_template);
            Some(bumpthis_git::TagFormat::for_component(
                component.map(|_| next.as_str()),
                Some(template),
            )?)
        } else {
            None
        };
        ordered.push(Package {
            preview_tags,
            dir,
            registry,
            name,
            oidc: config.trusted_publishing,
            version: target
                .filter(|t| *t != VersionTarget::Pypi)
                .and(target_version.as_deref())
                .and_then(|text| {
                    ReleaseVersion::parse(text).or_else(|| ReleaseVersion::parse_preview(text))
                })
                .unwrap_or_else(|| version.clone()),
            main_version: version,
            target_version: target
                .filter(|t| *t == VersionTarget::Pypi)
                .and(target_version),
        });
    }
    Ok(Packages {
        before_publication: config.release_commands.before_publication.clone(),
        versions,
        ordered,
    })
}

impl Package {
    pub(super) fn is_published(&self, repo: &IntegratedRelease) -> Result<bool, Diagnostic> {
        match &self.registry {
            // One uploaded file is enough: the version is already visible.
            Destination::Plugin(program) => Ok(!program.lookup(self)?.is_empty()),
            Destination::CratesIo => Ok(crates_io::lookup(self)?.is_some()),
            Destination::Npm(_) if self.oidc => npm::published_version(self),
            Destination::Npm(registry) => registry
                .as_ref()
                .map_err(|why| self.error(why))?
                .contains_version(self, repo),
        }
    }

    fn registry_get(&self, url: &str) -> Result<(String, String), Diagnostic> {
        let out = self.checked(Command::new("curl").args([
            "-q",
            "--silent",
            "--max-time",
            "30",
            "--user-agent",
            concat!(
                "bumpthis/",
                env!("CARGO_PKG_VERSION"),
                " (https://github.com/kirchDev/bumpthis)"
            ),
            "--write-out",
            "\n%{http_code}",
            "--url",
            url,
        ]))?;
        let (body, status) = std::str::from_utf8(&out)
            .ok()
            .and_then(|s| s.rsplit_once('\n'))
            .ok_or_else(|| self.error("Invalid package registry response."))?;
        Ok((body.to_owned(), status.to_owned()))
    }

    /// Names the npm packing tool for a dry run. Other registries have only one.
    fn tool(&self) -> String {
        match &self.registry {
            Destination::Npm(Ok(registry)) => format!(" with {}", registry.packing),
            _ => String::new(),
        }
    }

    fn preview(&self, repo: &IntegratedRelease, plan: &mut crate::dry_run::Plan) {
        use crate::dry_run::State;
        let name = format!("{}@{}", self.name, self.version.as_str());
        plan.add(State::Planned, format!("Package {name}{}", self.tool()));
        if self.oidc && !matches!(self.registry, Destination::Plugin(_)) {
            if let Err(err) = self.preview_trusted(repo, plan, &name) {
                plan.add(State::Blocked, err.message);
            }
            return;
        }
        let (state, detail) = match &self.registry {
            Destination::Plugin(program) => match program.lookup(self) {
                Ok(files) if files.is_empty() => (State::Planned, format!("publish with plugin {}", program.name)),
                Ok(_) => (State::NotVerifiable, "compare published files after packaging".into()),
                Err(err) => (State::Blocked, err.message),
            },
            Destination::CratesIo => match crates_io::lookup(self) {
                Ok(None) => (State::Planned, "publish to crates.io".into()),
                Ok(Some(_)) => (
                    State::NotVerifiable,
                    "compare existing crates.io checksum after packaging".into(),
                ),
                Err(err) => (State::Blocked, err.message),
            },
            Destination::Npm(_) if let Err(err) = npm::validate(self) => {
                (State::Blocked, err.message)
            }
            Destination::Npm(Err(why)) => (State::Blocked, self.error(why).message),
            Destination::Npm(Ok(registry)) => match registry.inspect(self, repo) {
                Ok(_) => (State::NotVerifiable, "inspect the configured npm registry and compare package integrity at publication".into()),
                Err(err) => (State::Blocked, err.message),
            },
        };
        plan.add(state, format!("{name}: {detail}"));
        plan.add(
            State::NotVerifiable,
            format!("Registry write permission for {name}"),
        );
    }

    fn preview_verification(&self, repo: &IntegratedRelease, plan: &mut crate::dry_run::Plan) {
        use crate::dry_run::State;
        let action = format!(
            "Verify published package {}@{}",
            self.name,
            self.version.as_str()
        );
        let present = match &self.registry {
            Destination::Plugin(program) => program.lookup(self).map(|f| Some(!f.is_empty())),
            Destination::CratesIo => crates_io::lookup(self).map(|record| Some(record.is_some())),
            Destination::Npm(registry) => (|| {
                npm::validate(self)?;
                let registry = registry.as_ref().map_err(|why| self.error(why))?;
                registry.inspect(self, repo)?;
                if self.oidc {
                    return npm::published_version(self).map(Some);
                }
                Ok(None)
            })(),
        };
        match present {
            Ok(Some(false)) => plan.add(State::Blocked, format!("{action}: version is missing")),
            Err(err) => plan.add(State::Blocked, format!("{action}: {}", err.message)),
            _ => plan.add(
                State::NotVerifiable,
                format!("{action}: compare integrity after packaging{}", self.tool()),
            ),
        }
    }

    fn preview_trusted(
        &self,
        repo: &IntegratedRelease,
        plan: &mut crate::dry_run::Plan,
        name: &str,
    ) -> Result<(), Diagnostic> {
        use crate::dry_run::State;
        let existing = match &self.registry {
            Destination::Plugin(_) => unreachable!("built-in registry preflight"),
            Destination::CratesIo => crates_io::lookup(self)?.is_some(),
            Destination::Npm(registry) => {
                npm::validate(self)?;
                registry
                    .as_ref()
                    .map_err(|why| self.error(why))?
                    .inspect(self, repo)?;
                npm::published_version(self)?
            }
        };
        if existing {
            plan.add(
                State::NotVerifiable,
                format!("Compare the published checksum for {name} after packaging"),
            );
            return Ok(());
        }
        let is_crate = matches!(self.registry, Destination::CratesIo);
        if is_crate {
            crates_io::check_existing_package(self)?;
            plan.add(
                State::Planned,
                format!("Verify the Cargo package for {name}"),
            );
        } else {
            npm::check_version(self, &repo.path().join(".git"))?;
            plan.add(State::Done, format!("Check npm 11.5.1 or later for {name}"));
        }
        match trusted::identity(self) {
            Ok(_) => plan.add(
                State::Planned,
                format!(
                    "Request trusted publishing credentials for {name} using GitHub Actions OIDC"
                ),
            ),
            Err(err) => plan.add(State::Blocked, err.message),
        }
        plan.add(
            State::NotVerifiable,
            format!("Registry trusts the workflow identity for {name}"),
        );
        plan.add(
            State::Planned,
            format!("Publish {name} with trusted publishing"),
        );
        if is_crate {
            plan.add(
                State::Planned,
                format!("Revoke the temporary crates.io token for {name}"),
            );
        }
        Ok(())
    }

    fn error(&self, detail: &str) -> Diagnostic {
        invalid(format!("{}@{}: {detail}", self.name, self.version.as_str()))
    }

    fn output(&self, cmd: &mut Command) -> Result<Output, Diagnostic> {
        cmd.stdin(Stdio::null()).output().map_err(|e| {
            self.error(&format!(
                "Cannot run {}: {e}",
                cmd.get_program().to_string_lossy()
            ))
        })
    }

    fn checked(&self, cmd: &mut Command) -> Result<Vec<u8>, Diagnostic> {
        let output = self.output(cmd)?;
        if !output.status.success() {
            return Err(self.error(&format!(
                "{} failed ({}).",
                cmd.get_program().to_string_lossy(),
                output.status
            )));
        }
        Ok(output.stdout)
    }

    fn reconcile(
        &self,
        expected: &str,
        create: bool,
        lookup: impl Fn() -> Result<Option<String>, Diagnostic>,
        upload: impl FnOnce() -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let mut stored = lookup()?;
        if create && stored.is_none() {
            // A failed response may still have committed the upload. The registry decides.
            let result = upload();
            stored = lookup()?;
            if stored.is_none() {
                result?;
            }
        }
        match stored {
            Some(value) if value == expected => Ok(()),
            Some(_) => {
                Err(self.error("Registry artifact checksum conflicts with the release package."))
            }
            None => Err(self.error("Registry artifact is missing after publication.")),
        }
    }
}

impl Packages {
    fn require_builtin_registries(&self) -> Result<(), Diagnostic> {
        if self
            .ordered
            .iter()
            .any(|pkg| matches!(pkg.registry, Destination::Plugin(_)))
        {
            return Err(invalid(
                "Separate package jobs require built-in registries.",
            ));
        }
        Ok(())
    }

    pub(super) fn select(&mut self, target: Option<Target>) -> Result<(), Diagnostic> {
        self.require_builtin_registries()?;
        self.ordered.retain(|pkg| {
            matches!(
                (target, &pkg.registry),
                (Some(Target::CratesIo), Destination::CratesIo)
                    | (Some(Target::Npm), Destination::Npm(_))
            )
        });
        Ok(())
    }

    /// The registry jobs already checked the bytes. The final job only reads
    /// the published versions and never packs or uploads with the forge token.
    pub(super) fn verify_published(&self, repo: &IntegratedRelease) -> Result<(), Diagnostic> {
        self.require_builtin_registries()?;
        for package in &self.ordered {
            if !package.is_published(repo)? {
                return Err(package.error("Package version is not published."));
            }
        }
        Ok(())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.ordered.is_empty()
    }

    pub(super) fn iter(&self) -> std::slice::Iter<'_, Package> {
        self.ordered.iter()
    }

    fn command(&self) -> Option<&ReleaseCommand> {
        self.before_publication
            .as_ref()
            .filter(|_| !self.is_empty())
    }

    pub(super) fn preview(
        &self,
        repo: &IntegratedRelease,
        plan: &mut crate::dry_run::Plan,
        create: bool,
    ) {
        if let Some(command) = self.command() {
            release_commands::preview(
                plan,
                crate::dry_run::State::Planned,
                "Before package publication",
                command,
            );
        }
        for package in &self.ordered {
            if create {
                package.preview(repo, plan);
            } else {
                package.preview_verification(repo, plan);
            }
        }
    }

    /// Packing can run repository code. It gets its own clone, because later steps
    /// push with credentials from the integrated repository.
    pub(super) fn publish(&self, repo: &IntegratedRelease, create: bool) -> Result<(), Diagnostic> {
        if self.is_empty() {
            return Ok(());
        }
        let checkout = bumpthis_git::ReleaseCheckout::new(repo.path(), repo.commit.as_str(), None)?;
        self.publish_checkout(checkout.path(), create)
    }

    pub(super) fn publish_checkout(&self, root: &Path, create: bool) -> Result<(), Diagnostic> {
        if self.is_empty() {
            return Ok(());
        }
        // The command often starts the same tool. Its own failure would hide this error.
        for pkg in &self.ordered {
            if let Destination::Npm(Ok(registry)) = &pkg.registry {
                registry.packing.check_tool(pkg, root)?;
            }
        }
        if let Some(command) = self.command() {
            release_commands::before_publication(root, command, &self.versions)?;
        }
        let artifacts = root.join(".git/bumpthis-packages");
        fs::create_dir(&artifacts).map_err(|e| invalid(e.to_string()))?;
        for pkg in &self.ordered {
            let dir = root.join(&pkg.dir);
            match &pkg.registry {
                Destination::Plugin(program) => program.publish(pkg, &dir, create)?,
                Destination::CratesIo => crates_io::publish(pkg, &dir, &artifacts, create)?,
                Destination::Npm(registry) => npm::publish(
                    pkg,
                    root,
                    &artifacts,
                    registry.as_ref().map_err(|why| pkg.error(why))?,
                    create,
                )?,
            }
        }
        Ok(())
    }
}
