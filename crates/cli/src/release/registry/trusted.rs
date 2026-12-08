use super::{Diagnostic, Package};
use serde_json::{Value, json};
use std::{
    env,
    io::Write,
    process::{Command, Stdio},
};

pub(super) const FIRST_PUBLICATION: &str = "Publish the first version once with a registry credential, then register the GitHub Actions workflow as a trusted publisher in the package settings.";
pub(super) const SETUP: &str = "Check the GitHub Actions job has id-token: write and that the package trusts the repository, workflow filename and environment.";
const TOKENS: &str = "https://crates.io/api/v1/trusted_publishing/tokens";

pub(super) fn identity(pkg: &Package) -> Result<(String, String), Diagnostic> {
    let url = env::var("ACTIONS_ID_TOKEN_REQUEST_URL").unwrap_or_default();
    let token = env::var("ACTIONS_ID_TOKEN_REQUEST_TOKEN").unwrap_or_default();
    if env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || !url.starts_with("https://")
        || !valid_token(&token)
    {
        return Err(pkg.error(SETUP));
    }
    Ok((url, token))
}

fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic())
}

fn request(method: &str, url: &str, config: String) -> Option<Vec<u8>> {
    // Keep bearer credentials out of argv and diagnostics.
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--write-out",
            "\n%{http_code}",
            "--globoff",
            "--proto",
            "=https",
            "--max-time",
            "30",
            "--user-agent",
            concat!("bumpthis/", env!("CARGO_PKG_VERSION")),
            "--header",
            "Content-Type: application/json",
            "--request",
            method,
            "--config",
            "-",
            "--url",
            url,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let sent = child.stdin.take()?.write_all(config.as_bytes());
    let output = child.wait_with_output().ok()?;
    let split = output.stdout.iter().rposition(|b| *b == b'\n')?;
    let body = &output.stdout[..split];
    let status = &output.stdout[split + 1..];
    (sent.is_ok() && output.status.success() && matches!(status, [b'2', b'0'..=b'9', b'0'..=b'9']))
        .then(|| body.to_vec())
}

fn bearer(token: &str) -> String {
    format!(
        "header = {}\n",
        json!(format!("Authorization: Bearer {token}"))
    )
}

fn field(bytes: Option<Vec<u8>>, key: &str) -> Option<String> {
    let record: Value = serde_json::from_slice(&bytes?).ok()?;
    record[key]
        .as_str()
        .filter(|s| valid_token(s))
        .map(str::to_owned)
}

pub(super) fn publish_crate(pkg: &Package, upload: &mut Command) -> Result<(), Diagnostic> {
    let (mut url, request_token) = identity(pkg)?;
    url.push(if url.contains('?') { '&' } else { '?' });
    url.push_str("audience=crates.io");
    let jwt = field(request("GET", &url, bearer(&request_token)), "value")
        .ok_or_else(|| pkg.error(SETUP))?;
    let body = json!({"jwt": jwt}).to_string();
    let config = format!("data-binary = {}\n", json!(body));
    let token = field(request("POST", TOKENS, config), "token").ok_or_else(|| pkg.error(SETUP))?;
    let result = pkg.checked(upload
        .arg("--config")
        .arg(r#"registry.credential-provider="cargo:token-from-stdout printenv BUMPTHIS_CRATES_IO_TOKEN""#)
        .env("BUMPTHIS_CRATES_IO_TOKEN", &token)
        .env_remove("ACTIONS_ID_TOKEN_REQUEST_TOKEN")
        .env_remove("CARGO_REGISTRY_TOKEN"));
    if request("DELETE", TOKENS, bearer(&token)).is_none() {
        eprintln!(
            "warning: could not revoke the temporary crates.io token for {}.",
            pkg.name
        );
    }
    result
        .map(|_| ())
        .map_err(|_| pkg.error(&format!("cargo publish failed. {SETUP}")))
}
