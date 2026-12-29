use crate::{Error, github, repository::host};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{
    io::Write,
    process::{Command, Stdio},
};

pub(super) trait Http {
    fn send(
        &self,
        method: &str,
        url: &str,
        token: &Token,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), Error>;
}

struct Curl {
    accept: &'static str,
    auth_scheme: &'static str,
    github_repo: Option<String>,
}

impl Http for Curl {
    fn send(
        &self,
        method: &str,
        url: &str,
        token: &Token,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), Error> {
        // Both the credential and potentially large release notes travel on stdin.
        // JSON string quoting is also valid curl config quoting for these
        // values: the token has no controls and the body is serialized JSON.
        let header = format!("Authorization: {} {}", self.auth_scheme, token.secret);
        let mut config = format!("header = {}\n", Value::String(header));
        if let Some(body) = body {
            config.push_str(&format!(
                "data-binary = {}\n",
                Value::String(body.to_string())
            ));
        }
        let mut cmd = Command::new("curl");
        cmd.env_remove("GITHUB_TOKEN")
            .env_remove("GH_TOKEN")
            .env_remove("GITLAB_TOKEN")
            .env_remove("BITBUCKET_TOKEN")
            .env_remove("GITEA_TOKEN")
            .arg("--disable");
        // GraphQL shares the host and token but is outside the REST repository URL.
        if self
            .github_repo
            .as_ref()
            .is_some_and(|repo| url.starts_with(repo))
        {
            cmd.args([
                "--header",
                github::REST_ACCEPT,
                "--header",
                github::rest_version(&token.host),
            ]);
        } else {
            cmd.args(["--header", self.accept]);
        }
        let mut child = cmd
            .args([
                "--silent",
                "--globoff",
                "--proto",
                "=https",
                "--max-time",
                "60",
                "--request",
                method,
                "--header",
                "Content-Type: application/json",
                "--config",
                "-",
                "--write-out",
                "\n%{http_code}:%header{x-ratelimit-remaining}",
                "--url",
                url,
            ])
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
        let mut bytes = output.stdout;
        let split = bytes
            .iter()
            .rposition(|b| *b == b'\n')
            .ok_or(Error::Transport)?;
        let trailer = std::str::from_utf8(&bytes[split + 1..]).map_err(|_| Error::Transport)?;
        let (status, remaining) = trailer.split_once(':').unwrap_or((trailer, ""));
        let status = status.parse().map_err(|_| Error::Transport)?;
        if matches!(status, 401 | 403) && remaining.trim() == "0" {
            return Err(Error::Invalid("Forge API rate limit exhausted"));
        }
        bytes.truncate(split);
        Ok((status, bytes))
    }
}

/// The operator chooses the credential host independently of repository discovery.
/// Construct this only when starting an online operation.
pub struct Token {
    pub(super) host: String,
    pub(super) secret: String,
}

impl Token {
    pub fn from_env(trusted_host: &str) -> Result<Self, Error> {
        Self::from_lookup(trusted_host, |name| std::env::var(name).ok())
    }

    pub(super) fn from_lookup(
        trusted_host: &str,
        mut lookup: impl FnMut(&str) -> Option<String>,
    ) -> Result<Self, Error> {
        let secret = ["GITHUB_TOKEN", "GH_TOKEN"]
            .into_iter()
            .find_map(|name| lookup(name).filter(|s| !s.is_empty()))
            .ok_or(Error::Invalid(
                "Set GITHUB_TOKEN or GH_TOKEN for this forge operation",
            ))?;
        Self::new(trusted_host, secret)
    }

    pub(super) fn new(trusted_host: &str, secret: String) -> Result<Self, Error> {
        if secret.is_empty() || !secret.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::Invalid("Invalid forge token"));
        }
        Ok(Self {
            host: host(trusted_host)?,
            secret,
        })
    }
}

pub(super) struct Rest {
    pub(super) endpoint: String,
    pub(super) token: Token,
    pub(super) http: Box<dyn Http>,
}

impl Rest {
    pub(super) fn new(
        endpoint: String,
        token: Token,
        accept: &'static str,
        auth_scheme: &'static str,
    ) -> Self {
        Self {
            endpoint,
            token,
            http: Box::new(Curl {
                accept,
                auth_scheme,
                github_repo: None,
            }),
        }
    }

    pub(super) fn github(endpoint: String, token: Token) -> Self {
        Self {
            http: Box::new(Curl {
                accept: "Accept: application/json",
                auth_scheme: "Bearer",
                github_repo: Some(endpoint.clone()),
            }),
            endpoint,
            token,
        }
    }

    pub(super) fn request<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T, Error> {
        let url = format!("{}{path}", self.endpoint);
        self.request_url(method, &url, body)
    }

    pub(super) fn request_url<T: DeserializeOwned>(
        &self,
        method: &str,
        url: &str,
        body: Option<&Value>,
    ) -> Result<T, Error> {
        let (status, bytes) = self.http.send(method, url, &self.token, body)?;
        if !(200..300).contains(&status) {
            return Err(Error::Http(status));
        }
        serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)
    }

    pub(super) fn lookup<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>, Error> {
        match self.request("GET", path, None) {
            Err(Error::Http(404)) => Ok(None),
            result => result.map(Some),
        }
    }
}

pub(super) fn validated_base<'a>(
    base: &'a str,
    credential_host: &str,
    alternate_host: Option<&str>,
) -> Result<&'a str, Error> {
    let invalid = || Error::Invalid("Expected an HTTPS API base on the credential host");
    let base = base.trim_end_matches('/');
    let url = base.strip_prefix("https://").ok_or_else(invalid)?;
    let (authority, path) = url.split_once('/').unwrap_or((url, ""));
    let authority = host(authority)?;
    if authority != credential_host && Some(authority.as_str()) != alternate_host
        || path.split('/').any(|p| {
            matches!(p, "." | "..")
                || !p
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
        })
    {
        return Err(invalid());
    }
    Ok(base)
}

pub(super) fn encode(value: &str) -> String {
    use std::fmt::Write as _;
    let mut result = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            result.push(char::from(byte));
        } else {
            write!(result, "%{byte:02X}").unwrap();
        }
    }
    result
}
