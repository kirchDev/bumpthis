use std::{
    error::Error,
    fs,
    path::Path,
    process::{Command, Output},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use bumpthis_core::StableVersion;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const REPO: &str = "kirchDev/bumpthis";
const FORMULA: &str = "repos/kirchDev/homebrew-tap/contents/Formula/bumpthis.rb?ref=main";
const TAG_PREFIX: &str = "bumpthis-v";
const DOWNLOAD: &str = "https://github.com/kirchDev/bumpthis/releases/download/";
const WORKFLOW: &str =
    "https://github.com/kirchDev/bumpthis/.github/workflows/release.yml@refs/heads/main";
const ARCHIVES: [&str; 4] = [
    "bumpthis-aarch64-apple-darwin.tar.gz",
    "bumpthis-x86_64-apple-darwin.tar.gz",
    "bumpthis-aarch64-unknown-linux-musl.tar.gz",
    "bumpthis-x86_64-unknown-linux-musl.tar.gz",
];

fn main() -> Result<(), Box<dyn Error>> {
    let tag = std::env::var("CLI_TAG")?;
    let source = std::env::var("GITHUB_SHA")?;
    if let Some(update) = prepare(Path::new("gh"), &tag, &source)? {
        println!("{update}");
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    is_draft: bool,
    is_prerelease: bool,
}

#[derive(Deserialize)]
struct TapFile {
    sha: String,
    content: String,
}

fn prepare(gh: &Path, tag: &str, source: &str) -> Result<Option<Value>, Box<dyn Error>> {
    let Some(version) = tag.strip_prefix(TAG_PREFIX).and_then(StableVersion::parse) else {
        eprintln!("The tap carries only stable CLI releases.");
        return Ok(None);
    };
    let output = Command::new(gh)
        .args([
            "release",
            "view",
            tag,
            "--repo",
            REPO,
            "--json",
            "isDraft,isPrerelease",
        ])
        .output()?;
    let release: Release = serde_json::from_slice(&checked(output, "Read the CLI release")?)?;
    if release.is_draft || release.is_prerelease {
        eprintln!("{tag} is not a public stable release.");
        return Ok(None);
    }

    let output = Command::new(gh)
        .args([
            "api",
            FORMULA,
            "--hostname",
            "github.com",
            "-H",
            "X-GitHub-Api-Version: 2026-03-10",
        ])
        .output()?;
    if !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("(HTTP 404)") {
        eprintln!("Add Formula/bumpthis.rb to kirchDev/homebrew-tap before updating it.");
        return Ok(None);
    }
    let file: TapFile = serde_json::from_slice(&checked(output, "Read the tap formula")?)?;
    let content = String::from_utf8(STANDARD.decode(file.content.replace('\n', ""))?)?;
    let mut lines: Vec<String> = content.lines().map(str::to_owned).collect();
    let mut pairs = Vec::new();
    for archive in ARCHIVES {
        let suffix = format!("/{archive}");
        let mut urls = lines.iter().enumerate().filter_map(|(index, line)| {
            let (url, options) = line.trim().strip_prefix("url \"")?.split_once('"')?;
            let current = url
                .strip_prefix(DOWNLOAD)?
                .strip_suffix(&suffix)?
                .strip_prefix(TAG_PREFIX)?;
            Some((index, current, options))
        });
        let (index, current, options) = urls
            .next()
            .ok_or_else(|| format!("No formula URL for {archive}"))?;
        let sum = lines
            .get(index + 1)
            .and_then(|line| line.trim().strip_prefix("sha256 \"")?.strip_suffix('"'));
        if urls.next().is_some()
            || !sum.is_some_and(|sum| sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(format!("Expected one URL followed by a SHA-256 for {archive}").into());
        }
        if options != format!(", tag: \"v{current}\"") {
            return Err(format!("The URL and Homebrew tag for {archive} disagree").into());
        }
        let current = StableVersion::parse(current)
            .ok_or_else(|| format!("Invalid stable tag for {archive}"))?;
        if !version.precedence(&current).is_gt() {
            eprintln!("The tap already carries {current} or newer than {tag}.");
            return Ok(None);
        }
        pairs.push((archive, index));
    }

    let archives = tempfile::tempdir()?;
    let output = Command::new(gh)
        .args(["release", "download", tag, "--repo", REPO, "--dir"])
        .arg(archives.path())
        .args(
            ARCHIVES
                .into_iter()
                .flat_map(|archive| ["--pattern", archive]),
        )
        .output()?;
    checked(output, "Download the public CLI archives")?;

    for (archive, index) in pairs {
        let path = archives.path().join(archive);
        let output = Command::new(gh)
            .args(["attestation", "verify"])
            .arg(&path)
            .args([
                "--repo",
                REPO,
                "--cert-identity",
                WORKFLOW,
                "--source-digest",
                source,
            ])
            .output()?;
        checked(output, &format!("Verify provenance for {archive}"))?;
        let digest = hex::encode(Sha256::digest(fs::read(path)?));
        let url_indent = lines[index].len() - lines[index].trim_start().len();
        let sha_indent = lines[index + 1].len() - lines[index + 1].trim_start().len();
        lines[index] = format!(
            "{:url_indent$}url \"{DOWNLOAD}{tag}/{archive}\", tag: \"v{version}\"",
            ""
        );
        lines[index + 1] = format!("{:sha_indent$}sha256 \"{digest}\"", "");
    }

    Ok(Some(json!({
        "branch": "main",
        "message": format!("feat(bumpthis): update to {version}"),
        "content": STANDARD.encode(lines.join("\n") + "\n"),
        "sha": file.sha,
    })))
}

fn checked(output: Output, action: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!(
            "{action}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{fs, os::unix::fs::symlink};

    use super::*;

    fn tap_fixture() -> tempfile::TempDir {
        let fixture = tempfile::tempdir().unwrap();
        let formula: String = ARCHIVES
            .iter()
            .map(|archive| {
                format!(
                    "    url \"https://github.com/kirchDev/bumpthis/releases/download/bumpthis-v0.5.0/{archive}\", tag: \"v0.5.0\"\n    sha256 \"{}\"\n",
                    "0".repeat(64)
                )
            })
            .collect();
        fs::write(
            fixture.path().join("tap.json"),
            json!({"sha": "old-blob", "content": STANDARD.encode(formula)}).to_string(),
        )
        .unwrap();
        // Keep the script read-only during setup and let it find data next to the symlink.
        symlink(
            concat!(env!("CARGO_MANIFEST_DIR"), "/examples/homebrew/gh.sh"),
            fixture.path().join("gh"),
        )
        .unwrap();
        fixture
    }

    #[test]
    fn public_stable_release_updates_all_four_verified_archives() {
        let fixture = tap_fixture();
        let update = prepare(
            &fixture.path().join("gh"),
            "bumpthis-v0.10.0",
            "trusted-commit",
        )
        .unwrap()
        .unwrap();
        assert_eq!(update["sha"], "old-blob");
        assert_eq!(update["branch"], "main");
        let content = STANDARD
            .decode(update["content"].as_str().unwrap())
            .unwrap();
        let content = String::from_utf8(content).unwrap();
        for archive in ARCHIVES {
            assert!(content.contains(&format!(
                "/bumpthis-v0.10.0/{archive}\", tag: \"v0.10.0\"\n    sha256 \"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\""
            )));
        }
    }

    #[test]
    fn prerelease_tag_skips_github_and_prerelease_metadata_skips_the_tap() {
        assert!(
            prepare(Path::new("no-gh"), "bumpthis-v0.6.0-rc.1", "trusted-commit")
                .unwrap()
                .is_none()
        );

        let fixture = tap_fixture();
        fs::remove_file(fixture.path().join("tap.json")).unwrap();
        fs::write(
            fixture.path().join("release.json"),
            r#"{"isDraft":false,"isPrerelease":true}"#,
        )
        .unwrap();
        assert!(
            prepare(
                &fixture.path().join("gh"),
                "bumpthis-v0.6.0",
                "trusted-commit"
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn older_and_existing_versions_skip_archive_downloads() {
        let fixture = tap_fixture();
        fs::write(fixture.path().join("invalid-archive"), ARCHIVES[0]).unwrap();
        let gh = fixture.path().join("gh");
        for tag in ["bumpthis-v0.4.0", "bumpthis-v0.5.0"] {
            assert!(prepare(&gh, tag, "trusted-commit").unwrap().is_none());
        }
    }

    #[test]
    fn failed_attestation_for_one_archive_prevents_any_formula_update() {
        let fixture = tap_fixture();
        let archive = ARCHIVES[3];
        fs::write(fixture.path().join("invalid-archive"), archive).unwrap();
        let result = prepare(
            &fixture.path().join("gh"),
            "bumpthis-v0.6.0",
            "trusted-commit",
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains(&format!("Verify provenance for {archive}"))
        );
    }
}
