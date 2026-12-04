use crate::Error;
use std::{fmt, path::Path};

/// Canonical repository identity. The project is its namespace and repository name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Repository {
    pub(crate) host: String,
    pub(crate) project: String,
}

fn name(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub(crate) fn host(value: &str) -> Result<String, Error> {
    let (domain, port) = value.split_once(':').unwrap_or((value, ""));
    if domain.split('.').any(|label| {
        label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) {
        return Err(Error::Invalid("Invalid forge host"));
    }
    let domain = domain.to_ascii_lowercase();
    if value.contains(':') {
        return match port.parse::<u16>() {
            Ok(443) => Ok(domain),
            Ok(port) if port != 0 => Ok(format!("{domain}:{port}")),
            _ => Err(Error::Invalid("Invalid forge port")),
        };
    }
    Ok(domain)
}

impl Repository {
    /// Explicit host/project override, independent of any Git configuration.
    pub fn new(hostname: &str, project: &str) -> Result<Self, Error> {
        if !project.contains('/') {
            return Err(Error::Invalid("Expected namespace/repository"));
        }
        if !project.split('/').all(name) {
            return Err(Error::Invalid("Invalid repository project"));
        }
        Ok(Self {
            host: host(hostname)?,
            project: project.to_ascii_lowercase(),
        })
    }

    fn from_url(url: &str) -> Result<Self, Error> {
        let invalid = Error::Invalid("Expected an HTTPS or SSH remote");
        let (hostname, path) = if let Some(url) = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
        {
            let (authority, path) = url.split_once('/').ok_or(invalid)?;
            (authority.rsplit('@').next().unwrap_or(authority), path)
        } else if let Some(url) = url.strip_prefix("ssh://") {
            let (authority, path) = url.split_once('/').ok_or(invalid)?;
            let server = authority.rsplit('@').next().unwrap_or(authority);
            // SSH's transport port is independent of the API's HTTPS port.
            let domain = match server.split_once(':') {
                Some((domain, port)) if port.parse::<u16>().is_ok() => domain,
                _ => server,
            };
            (domain, path)
        } else {
            let (server, path) = url.split_once(':').ok_or(invalid)?;
            (server.rsplit('@').next().unwrap_or(server), path)
        };
        let path = path.trim_end_matches('/');
        Self::new(hostname, path.strip_suffix(".git").unwrap_or(path))
    }

    pub fn from_git(directory: &Path, remote: Option<&str>) -> Result<Self, Error> {
        let urls = bumpthis_git::remote_urls(directory, remote).map_err(Error::Git)?;
        let mut repos = urls.iter().map(|url| Self::from_url(url));
        let first = repos
            .next()
            .ok_or(Error::Invalid("No matching Git remote"))??;
        for repo in repos {
            if repo? != first {
                return Err(Error::Invalid(
                    "Ambiguous remotes: select a remote or specify host/project",
                ));
            }
        }
        Ok(first)
    }

    pub(crate) fn checked_clone_url<'a>(&self, url: Option<&'a str>) -> Result<&'a str, Error> {
        let url =
            crate::http::validated_base(url.ok_or(Error::InvalidResponse)?, &self.host, None)?;
        if !url
            .to_ascii_lowercase()
            .ends_with(&format!("/{}.git", self.project))
        {
            return Err(Error::InvalidResponse);
        }
        Ok(url)
    }

    pub fn host(&self) -> &str {
        &self.host
    }
    pub fn project(&self) -> &str {
        &self.project
    }
}

impl fmt::Display for Repository {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.host, self.project)
    }
}
