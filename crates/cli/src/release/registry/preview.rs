use super::{Diagnostic, Package, Path, npm};
use std::process::Command;

pub(super) fn check_dist_tag(
    pkg: &Package,
    dir: &Path,
    channel: &str,
    response: std::process::Output,
) -> Result<(), Diagnostic> {
    let record: serde_json::Value = serde_json::from_slice(&response.stdout)
        .map_err(|_| pkg.error("Cannot read the npm preview dist-tag."))?;
    if !response.status.success() {
        return if npm::view_error(&record) == Some("E404") {
            Ok(())
        } else {
            Err(pkg.error("Cannot verify the npm preview dist-tag."))
        };
    }
    let previous = npm::view_record(record)
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .and_then(bumpthis_core::ReleaseVersion::parse_preview)
        .filter(|v| v.preview_channel() == Some(channel))
        .ok_or_else(|| pkg.error("Unexpected version on the npm preview dist-tag."))?;
    let previous_ref = match &pkg.preview_tags {
        Some(format) => format!("refs/tags/{}", format.tag(previous.as_str())),
        None => previous
            .as_str()
            .split_once("-snapshot.g")
            .unwrap()
            .1
            .split('+')
            .next()
            .unwrap()
            .to_owned(),
    };
    let ancestor = pkg.output(Command::new("git").current_dir(dir).args([
        "merge-base",
        "--is-ancestor",
        &previous_ref,
        "HEAD^",
    ]))?;
    if !ancestor.status.success() {
        return Err(pkg.error("The npm dist-tag has a newer or unrelated source commit."));
    }
    if channel == "nightly" {
        let series = |v: &bumpthis_core::ReleaseVersion| {
            v.as_str().split_once("-nightly.").unwrap().1[..8].to_owned()
        };
        if series(&previous) > series(&pkg.main_version) {
            return Err(pkg.error("The npm dist-tag has a later nightly date."));
        }
    }
    Ok(())
}
