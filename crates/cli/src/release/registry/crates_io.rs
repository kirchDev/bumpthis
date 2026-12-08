use super::{Diagnostic, Package, Path};
use std::process::Command;

fn validate(pkg: &Package) -> Result<(), Diagnostic> {
    let name = &pkg.name;
    if name.is_empty()
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(pkg.error("Invalid crates.io package name."));
    }
    Ok(())
}

pub(super) fn lookup(pkg: &Package) -> Result<Option<String>, Diagnostic> {
    let name = &pkg.name;
    let version = pkg.version.as_str();
    validate(pkg)?;
    let url = format!("https://crates.io/api/v1/crates/{name}/{version}");

    let out = pkg.checked(Command::new("curl").args([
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
        &url,
    ]))?;
    let (body, status) = std::str::from_utf8(&out)
        .ok()
        .and_then(|s| s.rsplit_once('\n'))
        .ok_or_else(|| pkg.error("Invalid crates.io response."))?;
    match status {
        "404" => Ok(None),
        "200" => {
            let record: serde_json::Value =
                serde_json::from_str(body).map_err(|_| pkg.error("Invalid crates.io metadata."))?;
            let record = &record["version"];
            if record["crate"] != *name || record["num"] != version {
                return Err(pkg.error("Unexpected crates.io package identity."));
            }
            record["checksum"]
                .as_str()
                .map(|s| Some(s.to_owned()))
                .ok_or_else(|| pkg.error("Missing crates.io checksum."))
        }
        _ => Err(pkg.error("crates.io version lookup failed.")),
    }
}

pub(super) fn publish(pkg: &Package, dir: &Path, artifacts: &Path) -> Result<(), Diagnostic> {
    let name = &pkg.name;
    let version = pkg.version.as_str();
    validate(pkg)?;
    let cargo = |action: &str| {
        let mut cmd = Command::new("cargo");
        cmd.current_dir(dir)
            .args([
                action,
                "--registry",
                "crates-io",
                "--package",
                name,
                "--manifest-path",
                "Cargo.toml",
                "--target-dir",
            ])
            .arg(artifacts);
        cmd
    };
    pkg.checked(cargo("package").arg("--no-verify"))?;
    let archive = artifacts
        .join("package")
        .join(format!("{name}-{version}.crate"));
    let digest = pkg.checked(Command::new("sha256sum").arg(&archive))?;
    let checksum = std::str::from_utf8(&digest)
        .ok()
        .and_then(|line| line.split_whitespace().next())
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| pkg.error("Cannot checksum the packaged crate."))?;
    pkg.reconcile(
        checksum,
        || lookup(pkg),
        || {
            pkg.checked(&mut cargo("publish"))?;
            Ok(())
        },
    )
}
