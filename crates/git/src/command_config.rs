//! Keep command-scope ownership settings without passing unrelated config
//! (for example an HTTP Authorization header) to a Git reader.
use std::ffi::{OsStr, OsString};
use std::process::Command;

use crate::Error;

fn invalid_config() -> Error {
    Error::new(
        "git.invalid_command_config",
        "Cannot read Git command-scope configuration.",
        "Check the Git configuration environment passed to this command.",
    )
}

fn trust_key(key: &[u8]) -> bool {
    let (first, last) = (
        key.split(|&b| b == b'.').next(),
        key.rsplit(|&b| b == b'.').next(),
    );
    key.eq_ignore_ascii_case(b"safe.directory")
        || key.eq_ignore_ascii_case(b"safe.bareRepository")
        || key.eq_ignore_ascii_case(b"include.path")
        || (first.is_some_and(|s| s.eq_ignore_ascii_case(b"includeIf"))
            && last.is_some_and(|s| s.eq_ignore_ascii_case(b"path")))
}

/// Git passes `-c` to child commands as single-quoted key/value pairs.
/// Consume one quoted field, including Git's escaped apostrophes and bangs.
fn quoted_field<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    let bytes = input.strip_prefix(b"'")?;
    let mut start = 0;
    loop {
        let end = start + bytes.get(start..)?.iter().position(|&b| b == b'\'')?;
        let rest = &bytes[end + 1..];
        if matches!(rest, [b'\\', b'\'' | b'!', b'\'', ..]) {
            start = end + 4;
        } else {
            *input = rest;
            return Some(&bytes[..end]);
        }
    }
}

fn filtered_parameters(input: &OsStr) -> Result<OsString, Error> {
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;
    let mut bytes = input.as_encoded_bytes().trim_ascii_start();
    let mut kept = Vec::new();
    while !bytes.is_empty() {
        let entry = bytes;
        let field = quoted_field(&mut bytes).ok_or_else(invalid_config)?;
        let key = if let Some(value) = bytes.strip_prefix(b"=") {
            bytes = value;
            if bytes.starts_with(b"'") {
                quoted_field(&mut bytes).ok_or_else(invalid_config)?;
            }
            field
        } else {
            // Older Git versions quote the entire key=value as one field.
            field.split(|&b| b == b'=').next().unwrap_or_default()
        };
        if !bytes.is_empty() && !bytes[0].is_ascii_whitespace() {
            return Err(invalid_config());
        }
        if trust_key(key) {
            kept.extend_from_slice(&entry[..entry.len() - bytes.len()]);
            kept.push(b' ');
        }
        bytes = bytes.trim_ascii_start();
    }
    #[cfg(unix)]
    return Ok(OsStr::from_bytes(&kept).to_owned());
    #[cfg(not(unix))]
    String::from_utf8(kept)
        .map(Into::into)
        .map_err(|_| invalid_config())
}

pub(super) fn apply(command: &mut Command) -> Result<(), Error> {
    let count = std::env::var_os("GIT_CONFIG_COUNT").unwrap_or_default();
    if !count.is_empty() {
        let count = count
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
            .ok_or_else(invalid_config)?;
        let mut kept = 0;
        for i in 0..count {
            let key = std::env::var_os(format!("GIT_CONFIG_KEY_{i}")).ok_or_else(invalid_config)?;
            if trust_key(key.as_encoded_bytes()) {
                let value =
                    std::env::var_os(format!("GIT_CONFIG_VALUE_{i}")).ok_or_else(invalid_config)?;
                command
                    .env(format!("GIT_CONFIG_KEY_{kept}"), key)
                    .env(format!("GIT_CONFIG_VALUE_{kept}"), value);
                kept += 1;
            }
        }
        command.env("GIT_CONFIG_COUNT", kept.to_string());
    }
    if let Some(input) = std::env::var_os("GIT_CONFIG_PARAMETERS") {
        let parameters = filtered_parameters(&input)?;
        command.env("GIT_CONFIG_PARAMETERS", parameters);
    }
    Ok(())
}
