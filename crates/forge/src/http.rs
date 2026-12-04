use crate::{Error, Token};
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

pub(super) struct Curl;

impl Http for Curl {
    fn send(
        &self,
        method: &str,
        url: &str,
        token: &Token,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), Error> {
        // Both the bearer and potentially large release notes travel on stdin.
        // JSON string quoting is also valid curl config quoting for these
        // values: the token has no controls and the body is serialized JSON.
        let header = format!("Authorization: Bearer {}", token.secret);
        let mut config = format!("header = {}\n", Value::String(header));
        if let Some(body) = body {
            config.push_str(&format!(
                "data-binary = {}\n",
                Value::String(body.to_string())
            ));
        }
        let mut child = Command::new("curl")
            .env_remove("GITHUB_TOKEN")
            .env_remove("GH_TOKEN")
            .args([
                "--disable",
                "--silent",
                "--globoff",
                "--proto",
                "=https",
                "--max-time",
                "60",
                "--request",
                method,
                "--header",
                "Accept: application/vnd.github+json",
                "--header",
                "Content-Type: application/json",
                "--config",
                "-",
                "--write-out",
                "\n%{http_code}",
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
        let status = std::str::from_utf8(&bytes[split + 1..])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or(Error::Transport)?;
        bytes.truncate(split);
        Ok((status, bytes))
    }
}
