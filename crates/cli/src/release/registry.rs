mod crates_io;
mod npm;
mod preview;
mod trusted;

use bumpthis_config::{Config, Registry, dependencies_at_revision, version_files::package_name};
use bumpthis_core::{Diagnostic, ReleaseVersion};
use bumpthis_forge::IntegratedRelease;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

pub(super) struct Package {
    dir: PathBuf,
    registry: Registry,
    oidc: bool,
    preview_tags: Option<bumpthis_git::TagFormat>,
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
    root: &Path,
    commit: &str,
    config: &Config,
    mut pending: BTreeMap<String, (String, ReleaseVersion, Registry)>,
    sources: &BTreeMap<String, String>,
) -> Result<Vec<Package>, Diagnostic> {
    if pending.is_empty() {
        return Ok(Vec::new());
    }
    let edges = dependencies_at_revision(root, commit, config)?;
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
            dir: Path::new(&manifest).parent().unwrap().to_owned(),
            registry,
            oidc: config.trusted_publishing,
            name: package_name(&manifest, source)?,
            version,
        });
    }
    Ok(ordered)
}

impl Package {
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

pub(super) fn publish(
    repo: &IntegratedRelease,
    packages: &[Package],
    create: bool,
) -> Result<(), Diagnostic> {
    if packages.is_empty() {
        return Ok(());
    }
    repo.checkout().map_err(crate::release_pr::forge_error)?;
    publish_checkout(repo.path(), packages, create)
}

pub(super) fn publish_checkout(
    root: &Path,
    packages: &[Package],
    create: bool,
) -> Result<(), Diagnostic> {
    if packages.is_empty() {
        return Ok(());
    }
    let artifacts = root.join(".git/bumpthis-packages");
    fs::create_dir(&artifacts).map_err(|e| invalid(e.to_string()))?;
    for pkg in packages {
        let dir = root.join(&pkg.dir);
        match pkg.registry {
            Registry::CratesIo => crates_io::publish(pkg, &dir, &artifacts, create)?,
            Registry::Npm => npm::publish(pkg, root, &artifacts, create)?,
        }
    }
    Ok(())
}
