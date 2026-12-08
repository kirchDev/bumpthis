mod crates_io;
mod npm;
mod trusted;

use crate::release_pr::forge_error;
use bumpthis_config::{Config, Registry, dependencies_at_revision, version_files::package_name};
use bumpthis_core::Diagnostic;
use bumpthis_core::ReleaseVersion;
use bumpthis_forge::IntegratedRelease;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

enum Destination {
    CratesIo,
    Npm(Result<Vec<String>, &'static str>),
}

pub(super) struct Package {
    dir: PathBuf,
    registry: Destination,
    oidc: bool,
    name: String,
    version: ReleaseVersion,
}

fn invalid(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        "release.registry",
        message,
        "Check the registry record, package tooling and credentials, then rerun the same release.",
    )
}

pub(super) fn plan(
    repo: &IntegratedRelease,
    config: &Config,
    mut pending: BTreeMap<String, (String, ReleaseVersion, Registry)>,
    sources: &BTreeMap<String, String>,
) -> Result<Vec<Package>, Diagnostic> {
    if pending.is_empty() {
        return Ok(Vec::new());
    }
    let edges = dependencies_at_revision(repo.path(), repo.commit.as_str(), config)?;
    let mut ordered = Vec::new();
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
        let source = sources.get(&manifest).ok_or_else(|| {
            invalid(format!(
                "Missing {manifest} for published component '{next}'."
            ))
        })?;
        let name = package_name(&manifest, source)?;
        let registry = match registry {
            Registry::CratesIo => Destination::CratesIo,
            Registry::Npm => {
                Destination::Npm(npm::registry_args(&name, source, config.trusted_publishing))
            }
        };
        ordered.push(Package {
            dir: Path::new(&manifest).parent().unwrap().to_owned(),
            registry,
            name,
            oidc: config.trusted_publishing,
            version,
        });
    }
    Ok(ordered)
}

impl Package {
    pub(super) fn preview(&self, plan: &mut crate::dry_run::Plan) {
        use crate::dry_run::State;
        let name = format!("{}@{}", self.name, self.version.as_str());
        plan.add(State::Planned, format!("Package {name}"));
        let (state, detail) = match &self.registry {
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
            Destination::Npm(Ok(_)) => (
                State::NotVerifiable,
                "inspect the configured npm registry and compare package integrity at publication"
                    .into(),
            ),
        };
        plan.add(state, format!("{name}: {detail}"));
        plan.add(
            State::NotVerifiable,
            format!("Registry write permission for {name}"),
        );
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
        lookup: impl Fn() -> Result<Option<String>, Diagnostic>,
        upload: impl FnOnce() -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let mut stored = lookup()?;
        if stored.is_none() {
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

pub(super) fn publish(repo: &IntegratedRelease, packages: &[Package]) -> Result<(), Diagnostic> {
    if packages.is_empty() {
        return Ok(());
    }
    repo.checkout().map_err(forge_error)?;
    let artifacts = repo.path().join(".git/bumpthis-packages");
    fs::create_dir(&artifacts).map_err(|e| invalid(e.to_string()))?;
    for pkg in packages {
        let dir = repo.path().join(&pkg.dir);
        match &pkg.registry {
            Destination::CratesIo => crates_io::publish(pkg, &dir, &artifacts)?,
            Destination::Npm(args) => npm::publish(
                pkg,
                &dir,
                &artifacts,
                args.as_ref().map_err(|why| pkg.error(why))?,
            )?,
        }
    }
    Ok(())
}
