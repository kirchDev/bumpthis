use super::{Diagnostic, Package, Path};
use serde::Deserialize;
use std::fs;
use std::process::Command;

#[derive(Deserialize)]
struct Pack {
    name: String,
    version: String,
    filename: String,
    integrity: String,
}

pub(super) fn validate(pkg: &Package) -> Result<(), Diagnostic> {
    let mut parts = pkg.name.split('/');
    let valid = |s: &str| {
        !s.is_empty()
            && !s.starts_with(['.', '-'])
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    };
    let name = parts.next().unwrap();
    let valid_name = match parts.next() {
        None => valid(name),
        Some(sub) => {
            name.strip_prefix('@').is_some_and(valid) && valid(sub) && parts.next().is_none()
        }
    };
    if !valid_name {
        return Err(pkg.error("Invalid npm registry package name."));
    }
    Ok(())
}

pub(super) fn publish(pkg: &Package, dir: &Path, artifacts: &Path) -> Result<(), Diagnostic> {
    validate(pkg)?;
    let npm = |action: &str| {
        let mut cmd = Command::new("npm");
        cmd.current_dir(dir).arg(action);
        cmd
    };
    let packed = pkg.checked(
        npm("pack")
            .args([
                ".",
                "--ignore-scripts",
                "--workspaces=false",
                "--json",
                "--pack-destination",
            ])
            .arg(artifacts),
    )?;
    let [pack]: [Pack; 1] =
        serde_json::from_slice(&packed).map_err(|_| pkg.error("Invalid npm pack metadata."))?;
    let filename = format!(
        "{}-{}.tgz",
        pkg.name.trim_start_matches('@').replace('/', "-"),
        pkg.version.as_str()
    );
    if pack.name != pkg.name
        || pack.version != pkg.version.as_str()
        || pack.filename != filename
        || !pack.integrity.strip_prefix("sha512-").is_some_and(|s| {
            s.len() == 88
                && s.ends_with("==")
                && s.bytes()
                    .take(86)
                    .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
        })
    {
        return Err(pkg.error("Cannot verify npm pack identity or SHA-512 integrity."));
    }
    let spec = format!("{}@{}", pkg.name, pkg.version.as_str());
    // npm applies publishConfig only to publication. Give the metadata read the
    // same registry override, including a scoped package's registry selection.
    let manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(dir.join("package.json")).map_err(|e| pkg.error(&e.to_string()))?,
    )
    .map_err(|_| pkg.error("Invalid npm manifest."))?;
    let config = &manifest["publishConfig"];
    let mut registry_args = Vec::new();
    let mut keys = vec!["registry".to_owned()];
    if let Some((scope, _)) = pkg.name.split_once('/') {
        keys.push(format!("{scope}:registry"));
    }
    for key in keys {
        if let Some(value) = config.get(&key) {
            let registry = value
                .as_str()
                .ok_or_else(|| pkg.error("Invalid npm publish registry."))?;
            registry_args.push(format!("--{key}={registry}"));
        }
    }
    let lookup = || {
        let response = pkg.output(
            npm("view")
                .arg(&spec)
                .args(&registry_args)
                .args([
                    "--json",
                    "--prefer-online",
                    "--offline=false",
                    "--workspaces=false",
                    "--cache",
                ])
                .arg(artifacts.join("npm-cache")),
        )?;
        let record: serde_json::Value = serde_json::from_slice(&response.stdout)
            .map_err(|_| pkg.error("Cannot read npm registry metadata."))?;
        if !response.status.success() {
            return if record.pointer("/error/code").and_then(|v| v.as_str()) == Some("E404") {
                Ok(None)
            } else {
                Err(pkg.error("npm registry lookup failed."))
            };
        }
        if record["name"] != pkg.name || record["version"] != pkg.version.as_str() {
            return Err(pkg.error("Unexpected npm registry package identity."));
        }
        record
            .pointer("/dist/integrity")
            .and_then(|v| v.as_str())
            .map(|v| Some(v.to_owned()))
            .ok_or_else(|| pkg.error("Missing npm registry integrity."))
    };
    pkg.reconcile(&pack.integrity, lookup, || {
        let mut upload = npm("publish");
        upload
            .arg(artifacts.join(filename))
            .args(&registry_args)
            .args(["--ignore-scripts", "--workspaces=false"]);
        if let Some(channel) = pkg.version.candidate_channel() {
            upload.arg(format!("--tag={}", channel.as_str()));
        }
        pkg.checked(&mut upload)?;
        Ok(())
    })
}
