use super::{VersionTarget, digits};
use crate::ReleaseVersion;

pub(super) fn qualifier_version(
    target: VersionTarget,
    version: &str,
    preview: Option<&str>,
) -> Result<String, &'static str> {
    if version.contains('+') {
        return Err("This target cannot preserve SemVer build metadata in version order.");
    }
    let (base, suffix) = version
        .split_once('-')
        .map_or((version, None), |(base, suffix)| (base, Some(suffix)));
    if !base.split('.').all(digits) {
        return Err("This target requires a dot-separated numeric release base.");
    }
    let Some(suffix) = suffix else {
        return Ok(base.to_owned());
    };
    if target == VersionTarget::Maven && preview.is_some() {
        return Ok(format!("{base}-SNAPSHOT"));
    }
    let separator = if target == VersionTarget::Debian {
        '~'
    } else {
        '.'
    };
    if preview == Some("nightly") {
        return Ok(format!("{base}{separator}{suffix}"));
    }
    if preview == Some("snapshot")
        && let Some(sha) = suffix.strip_prefix("snapshot.g")
    {
        return Ok(format!(
            "{base}{separator}snapshot.{}",
            super::snapshot_decimal(sha)
        ));
    }
    let (channel, count) = suffix
        .rsplit_once('.')
        .filter(|(channel, count)| channel.bytes().all(|b| b.is_ascii_lowercase()) && digits(count))
        .ok_or("This prerelease cannot be represented without losing its channel or counter.")?;
    if target == VersionTarget::Maven {
        let qualifier = match channel {
            "alpha" => "ALPHA",
            "beta" => "BETA",
            "milestone" => "M",
            "rc" => "RC",
            _ => return Err("Maven does not sort this qualifier before its stable release."),
        };
        Ok(format!("{base}-{qualifier}{count}"))
    } else {
        Ok(format!("{base}{separator}{channel}{count}"))
    }
}

pub(super) fn package_version(
    target: VersionTarget,
    version: String,
) -> Result<String, &'static str> {
    if ReleaseVersion::parse_semver(&version).is_none()
        && ReleaseVersion::parse_preview(&version).is_none()
    {
        return Err("Package versions require SemVer.");
    }
    let fields = version.split(['+', '-']).next().unwrap().split('.');
    if target == VersionTarget::Nuget && !fields.clone().all(|field| field.parse::<i32>().is_ok()) {
        return Err("NuGet requires numeric version fields that fit in a signed 32-bit integer.");
    }
    if target == VersionTarget::Helm && !fields.clone().all(|field| field.parse::<u64>().is_ok()) {
        return Err("Helm requires numeric SemVer fields that fit in a u64.");
    }
    if target == VersionTarget::Go {
        if version.contains('+') {
            return Err("Go module tags cannot preserve build metadata in canonical versions.");
        }
        return Ok(format!("v{version}"));
    }
    Ok(version)
}

pub(super) fn chrome_version(version: &str) -> bool {
    let fields = version.split('.');
    fields.clone().count() <= 4
        && fields.clone().all(|field| {
            digits(field)
                && (field == "0" || !field.starts_with('0'))
                && field.parse::<u16>().is_ok()
        })
        && fields.into_iter().any(|field| field != "0")
}

pub(super) fn vscode_suggestion(base: &str) -> String {
    if let Some((major, rest)) = base.split_once('.')
        && let Some((minor, patch)) = rest.split_once('.')
        && let Ok(minor) = minor.parse::<u64>()
        && digits(major)
        && digits(patch)
    {
        let minor = minor | 1;
        return format!(
            "Consider version {major}.{minor}.{patch} with `vsce publish --pre-release`."
        );
    }
    "Use an odd-minor version with `vsce publish --pre-release`.".into()
}
