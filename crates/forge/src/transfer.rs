use crate::{Error, drafts::Provider, github, http::Rest};
use serde_json::json;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
pub(super) enum Format<'a> {
    Bitbucket(&'a str),
    GitHub,
    Gitea,
    GitLab,
}
impl From<Provider> for Format<'_> {
    fn from(provider: Provider) -> Self {
        match provider {
            Provider::GitHub => Self::GitHub,
            Provider::Gitea => Self::Gitea,
        }
    }
}

fn curl() -> Command {
    let mut cmd = Command::new("curl");
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args([
            "--disable",
            "--silent",
            "--globoff",
            "--proto",
            "=https",
            "--max-time",
            "300",
            "--config",
            "-",
        ]);
    cmd
}

pub(super) fn file(
    api: &Rest,
    provider: Format<'_>,
    url: &str,
    path: &Path,
    upload: bool,
) -> Result<Vec<u8>, Error> {
    let mut cmd = curl();
    let github_download = matches!(provider, Format::GitHub) && !upload;
    let trailer = if github_download {
        "%{redirect_url}%{http_code}"
    } else {
        "%{http_code}"
    };
    cmd.args(["--url", url, "--write-out", trailer]);
    if matches!(provider, Format::GitHub) {
        cmd.args(["--header", github::rest_version(&api.token.host)]);
        if upload {
            cmd.args(["--header", github::REST_ACCEPT]);
        }
    }
    let config = match provider {
        Format::GitLab => format!("user = {}\n", json!(format!("oauth2:{}", api.token.secret))),
        Format::Bitbucket(_) | Format::GitHub | Format::Gitea => {
            let scheme = if !matches!(provider, Format::Gitea) {
                "Bearer"
            } else {
                "token"
            };
            format!(
                "header = {}\n",
                json!(format!("Authorization: {scheme} {}", api.token.secret))
            )
        }
    };
    if upload {
        cmd.args([
            "--request",
            if matches!(provider, Format::GitLab) {
                "PUT"
            } else {
                "POST"
            },
        ]);
        if !matches!(provider, Format::Gitea) {
            cmd.args(["--output", if cfg!(windows) { "NUL" } else { "/dev/null" }]);
        }
        let path = path
            .to_str()
            .ok_or(Error::Invalid("Non-UTF8 evidence path"))?;
        match provider {
            Format::GitLab | Format::GitHub => {
                cmd.args([
                    "--header",
                    "Content-Type: application/octet-stream",
                    "--data-binary",
                    &format!("@{path}"),
                ]);
            }
            Format::Bitbucket(name) => {
                let path = serde_json::to_string(path).map_err(|_| Error::InvalidResponse)?;
                let name = serde_json::to_string(name).map_err(|_| Error::InvalidResponse)?;
                cmd.args(["--form", &format!("files=@{path};filename={name}")]);
            }
            Format::Gitea => {
                let quoted = path.replace('\\', "\\\\").replace('"', "\\\"");
                cmd.args(["--form", &format!("attachment=@\"{quoted}\"")]);
            }
        }
    } else {
        // curl strips Authorization on cross-origin redirects, but forwards custom headers.
        if !github_download {
            cmd.args(["--location", "--proto-redir", "=https"]);
        }
        cmd.args([
            "--request",
            "GET",
            "--header",
            "Accept: application/octet-stream",
            "--output",
        ])
        .arg(path);
    }
    let (mut status, mut body) = run(cmd, &config)?;
    if github_download && status == 302 {
        // A signed storage URL is itself a credential. Keep it on stdin and
        // start a clean transfer without the GitHub headers or bearer token.
        let location = std::str::from_utf8(&body).map_err(|_| Error::InvalidResponse)?;
        if !location.starts_with("https://") || location.contains(char::is_control) {
            return Err(Error::InvalidResponse);
        }
        let mut download = curl();
        download
            .args([
                "--location",
                "--proto-redir",
                "=https",
                "--write-out",
                "%{http_code}",
                "--output",
            ])
            .arg(path);
        (status, body) = run(download, &format!("url = {}\n", json!(location)))?;
    }
    if !(200..300).contains(&status) {
        return Err(Error::Http(status));
    }
    Ok(body)
}

fn run(mut cmd: Command, config: &str) -> Result<(u16, Vec<u8>), Error> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Error::Transport)?;
    let sent = child.stdin.take().unwrap().write_all(config.as_bytes());
    let output = child.wait_with_output().map_err(|_| Error::Transport)?;
    if sent.is_err() || !output.status.success() {
        return Err(Error::Transport);
    }
    // Attachment metadata or a redirect URL can precede the three-digit status.
    let mut body = output.stdout;
    let end = body.len().checked_sub(3).ok_or(Error::Transport)?;
    let status: u16 = std::str::from_utf8(&body[end..])
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or(Error::Transport)?;
    body.truncate(end);
    Ok((status, body))
}

/// A lost upload response is recoverable when the subsequent read finds the file.
pub(super) fn stage_file(
    download: impl Fn() -> Result<(), Error>,
    upload: Option<impl FnOnce() -> Result<(), Error>>,
) -> Result<(), Error> {
    match (download(), upload) {
        (Err(Error::Http(404)), Some(upload)) => {
            let result = upload();
            download().map_err(|err| result.err().unwrap_or(err))
        }
        (result, _) => result,
    }
}

pub fn artifact_sha256(path: &Path) -> Result<String, Error> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let failure = |_| Error::Invalid("Cannot compute artifact SHA-256.");
    let mut file = std::fs::File::open(path).map_err(failure)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        let n = file.read(&mut buffer).map_err(failure)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
