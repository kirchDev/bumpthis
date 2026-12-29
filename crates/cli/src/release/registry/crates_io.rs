use super::{Diagnostic, Package, Path};
use crate::publish::cargo_command;

fn validate(pkg: &Package) -> Result<(), Diagnostic> {
    if !crate::publish::valid_crate_name(&pkg.name) {
        return Err(pkg.error("Invalid crates.io package name."));
    }
    Ok(())
}

pub(super) fn lookup(pkg: &Package) -> Result<Option<String>, Diagnostic> {
    let name = &pkg.name;
    let version = pkg.version.as_str();
    validate(pkg)?;
    let url = format!("https://crates.io/api/v1/crates/{name}/{version}");

    let (body, status) = pkg.registry_get(&url)?;
    match status.as_str() {
        "404" => Ok(None),
        "200" => {
            let record: serde_json::Value = serde_json::from_str(&body)
                .map_err(|_| pkg.error("Invalid crates.io metadata."))?;
            let record = &record["version"];
            if record["crate"] != *name || record["num"] != version {
                return Err(pkg.error("Unexpected crates.io package identity."));
            }
            if record["yanked"] == true {
                eprintln!("warning: {name}@{version} is yanked on crates.io.");
            }
            record["checksum"]
                .as_str()
                .map(|s| Some(s.to_owned()))
                .ok_or_else(|| pkg.error("Missing crates.io checksum."))
        }
        _ => Err(pkg.error("crates.io version lookup failed.")),
    }
}

pub(super) fn check_existing_package(pkg: &Package) -> Result<(), Diagnostic> {
    if matches!(
        std::env::var("GITHUB_EVENT_NAME").as_deref(),
        Ok("pull_request_target" | "workflow_run")
    ) {
        return Err(pkg.error(
            "crates.io blocks trusted publishing from pull_request_target and workflow_run.",
        ));
    }
    let (_, status) = pkg.registry_get(&format!("https://crates.io/api/v1/crates/{}", pkg.name))?;
    match status.as_str() {
        "200" => (),
        "404" => return Err(pkg.error(super::trusted::FIRST_PUBLICATION)),
        _ => return Err(pkg.error("crates.io package lookup failed.")),
    }
    Ok(())
}

pub(super) fn publish(
    pkg: &Package,
    dir: &Path,
    artifacts: &Path,
    create: bool,
) -> Result<(), Diagnostic> {
    let name = &pkg.name;
    let version = pkg.version.as_str();
    validate(pkg)?;
    let cargo = |action: &str| {
        let mut cmd = cargo_command(action, name, Path::new("Cargo.toml"));
        cmd.current_dir(dir).arg("--target-dir").arg(artifacts);
        cmd
    };
    pkg.checked(cargo("package").arg("--no-verify"))?;
    let archive = artifacts
        .join("package")
        .join(format!("{name}-{version}.crate"));
    let checksum = bumpthis_forge::artifact_sha256(&archive)
        .map_err(|_| pkg.error("Cannot checksum the packaged crate."))?;
    pkg.reconcile(
        &checksum,
        create,
        || lookup(pkg),
        || {
            let mut upload = cargo("publish");
            if pkg.oidc {
                check_existing_package(pkg)?;
                // Cargo verifies the archive by running package and dependency build scripts.
                pkg.checked(
                    cargo("package")
                        .env_remove("ACTIONS_ID_TOKEN_REQUEST_TOKEN")
                        .env_remove("ACTIONS_ID_TOKEN_REQUEST_URL")
                        .env_remove("BUMPTHIS_CRATES_IO_TOKEN")
                        .env_remove("CARGO_REGISTRY_TOKEN"),
                )?;
                return super::trusted::publish_crate(pkg, upload.arg("--no-verify"));
            }
            pkg.checked(&mut upload)?;
            Ok(())
        },
    )
}
