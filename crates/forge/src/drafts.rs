//! Stage evidence on draft-capable forges and re-read persisted assets before publication.
use crate::{
    Capability, ConfirmedRelease, Error, ObjectId, PublicationMode, Repository, Tag,
    http::{Rest, encode, validated_base},
    publication::Publisher,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Provider {
    GitHub,
    Gitea,
}

pub struct Drafts<'a> {
    api: &'a Rest,
    forge: &'a dyn Publisher,
    provider: Provider,
    repo: &'a Repository,
}

#[derive(Deserialize)]
pub struct DraftRelease {
    id: u64,
    pub draft: bool,
    prerelease: bool,
    tag_name: String,
    name: String,
    // Forges may return null for empty notes.
    body: Option<String>,
    target_commitish: String,
    html_url: Option<String>,
    upload_url: Option<String>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    browser_download_url: Option<String>,
    state: Option<String>,
    size: Option<u64>,
}

impl DraftRelease {
    pub fn validate(
        &self,
        tag: &Tag,
        target: &ObjectId,
        text: crate::ReleaseText<'_>,
        prerelease: bool,
        verify_only: bool,
    ) -> Result<(), Error> {
        if self.tag_name != tag.as_str()
            || !text.matches(tag, &self.name, self.body.as_deref().unwrap_or_default())
            || self.prerelease != prerelease
            || self.draft && (verify_only || self.target_commitish != target.as_str())
        {
            return Err(Error::Invalid(
                "Existing release does not match the verified publication",
            ));
        }
        Ok(())
    }
}

impl Asset {
    fn is_empty_starter(&self) -> bool {
        self.state.as_deref() == Some("starter") && self.size == Some(0)
    }
}

impl<'a> Drafts<'a> {
    pub(super) fn new(
        api: &'a Rest,
        forge: &'a dyn Publisher,
        provider: Provider,
        repo: &'a Repository,
    ) -> Self {
        Self {
            api,
            forge,
            provider,
            repo,
        }
    }

    pub fn source_uri(&self) -> String {
        format!("git+https://{}.git", self.repo)
    }

    fn pages<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        mut select: impl FnMut(&T) -> bool,
    ) -> Result<Option<T>, Error> {
        let size = if self.provider == Provider::GitHub {
            "per_page"
        } else {
            "limit"
        };
        let mut found = None;
        for page in 1.. {
            let rows: Vec<T> =
                self.api
                    .request("GET", &format!("{path}?{size}=100&page={page}"), None)?;
            // Servers may enforce a smaller page size.
            if rows.is_empty() {
                break;
            }
            for row in rows.into_iter().filter(&mut select) {
                if found.replace(row).is_some() {
                    return Err(Error::Invalid("Ambiguous release or asset identity"));
                }
            }
        }
        Ok(found)
    }

    pub fn lookup(&self, tag: &Tag) -> Result<Option<DraftRelease>, Error> {
        #[derive(Deserialize)]
        struct Summary {
            id: u64,
            tag_name: String,
        }

        self.pages("/releases", |r: &Summary| r.tag_name == tag.as_str())?
            .map(|r| {
                self.api
                    .request("GET", &format!("/releases/{}", r.id), None)
            })
            .transpose()
    }

    pub fn has_asset(&self, release: &DraftRelease, name: &str) -> Result<bool, Error> {
        Ok(self.asset(release, name)?.is_some_and(|a| {
            !(self.provider == Provider::GitHub && release.draft && a.is_empty_starter())
        }))
    }

    pub fn stage(
        &self,
        tag: &Tag,
        target: &ObjectId,
        text: crate::ReleaseText<'_>,
        prerelease: bool,
        mode: PublicationMode,
    ) -> Result<DraftRelease, Error> {
        if mode != PublicationMode::VerifyOnly {
            self.forge.require(&[Capability::ReleaseCreate])?;
        }
        let lookup = || self.lookup(tag);
        let existing = lookup()?;
        if !self.forge.tag_at(tag, target)? {
            if mode != PublicationMode::Publish {
                return Err(Error::Invalid("Required release tag is missing"));
            }
            let created = self.forge.create_annotated_tag(tag, target);
            if !self.forge.tag_at(tag, target)? {
                return Err(created
                    .err()
                    .unwrap_or(Error::Invalid("Created tag is missing")));
            }
        }
        let release = match existing {
            Some(record) => record,
            None if mode == PublicationMode::VerifyOnly => {
                return Err(Error::Invalid("Published release is missing"));
            }
            None => {
                let created = self.api.request::<DraftRelease>("POST", "/releases", Some(&json!({
                    "tag_name": tag.as_str(), "target_commitish": target.as_str(), "name": text.title,
                    "body": text.body, "prerelease": prerelease, "draft": true
                })));
                // The list can lag behind the create response. It still reveals a
                // lost response or a second draft from a concurrent publisher.
                match lookup()? {
                    Some(record) => record,
                    None => created?,
                }
            }
        };
        release.validate(
            tag,
            target,
            text,
            prerelease,
            mode == PublicationMode::VerifyOnly,
        )?;
        Ok(release)
    }

    fn asset(&self, release: &DraftRelease, name: &str) -> Result<Option<Asset>, Error> {
        self.pages(&format!("/releases/{}/assets", release.id), |a: &Asset| {
            a.name == name
        })
    }

    pub fn download(&self, release: &DraftRelease, name: &str, dest: &Path) -> Result<bool, Error> {
        let Some(asset) = self.asset(release, name)? else {
            return Ok(false);
        };
        if self.provider == Provider::GitHub && release.draft && asset.is_empty_starter() {
            return Ok(false);
        }
        let url = match self.provider {
            Provider::GitHub => format!("{}/releases/assets/{}", self.api.endpoint, asset.id),
            Provider::Gitea => validated_base(
                asset
                    .browser_download_url
                    .as_deref()
                    .ok_or(Error::InvalidResponse)?,
                self.repo.host(),
                None,
            )?
            .to_owned(),
        };
        self.transfer(&url, dest, false)?;
        Ok(true)
    }

    pub fn upload(&self, release: &DraftRelease, name: &str, file: &Path) -> Result<(), Error> {
        if !release.draft {
            return Err(Error::Invalid("Cannot add evidence to a published release"));
        }
        let base = match self.provider {
            Provider::GitHub => {
                let base = release
                    .upload_url
                    .as_deref()
                    .and_then(|u| u.strip_suffix("{?name,label}"))
                    .ok_or(Error::InvalidResponse)?;
                let alternate = (self.repo.host() == "github.com").then_some("uploads.github.com");
                let url = validated_base(base, self.repo.host(), alternate)?;
                if !url.to_ascii_lowercase().ends_with(&format!(
                    "/repos/{}/releases/{}/assets",
                    self.repo.project(),
                    release.id
                )) {
                    return Err(Error::InvalidResponse);
                }
                url.to_owned()
            }
            Provider::Gitea => format!("{}/releases/{}/assets", self.api.endpoint, release.id),
        };
        // A failed GitHub upload can leave an empty asset that reserves the name.
        if self.provider == Provider::GitHub
            && let Some(asset) = self.asset(release, name)?.filter(Asset::is_empty_starter)
        {
            let placeholder = format!("{}/releases/assets/{}", self.api.endpoint, asset.id);
            let (status, _) = self
                .api
                .http
                .send("DELETE", &placeholder, &self.api.token, None)?;
            if !matches!(status, 204 | 404) {
                return Err(Error::Http(status));
            }
        }
        self.transfer(&format!("{base}?name={}", encode(name)), file, true)
    }

    fn transfer(&self, url: &str, path: &Path, upload: bool) -> Result<(), Error> {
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
                "--url",
                url,
                "--write-out",
                "%{http_code}",
            ]);
        let scheme = match self.provider {
            Provider::GitHub => "Bearer",
            Provider::Gitea => "token",
        };
        let config = format!(
            "header = {}\n",
            json!(format!("Authorization: {scheme} {}", self.api.token.secret))
        );
        if upload {
            cmd.args([
                "--request",
                "POST",
                "--output",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            ]);
            let path = path
                .to_str()
                .ok_or(Error::Invalid("Non-UTF8 evidence path"))?;
            match self.provider {
                Provider::GitHub => {
                    cmd.args([
                        "--header",
                        "Content-Type: application/octet-stream",
                        "--data-binary",
                        &format!("@{path}"),
                    ]);
                }
                Provider::Gitea => {
                    let quoted = path.replace('\\', "\\\\").replace('"', "\\\"");
                    cmd.args(["--form", &format!("attachment=@\"{quoted}\"")]);
                }
            }
        } else {
            // curl strips Authorization on cross-origin redirects.
            cmd.args([
                "--request",
                "GET",
                "--location",
                "--proto-redir",
                "=https",
                "--header",
                "Accept: application/octet-stream",
                "--output",
            ])
            .arg(path);
        }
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
        let status: u16 = std::str::from_utf8(&output.stdout)
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or(Error::Transport)?;
        if !(200..300).contains(&status) {
            return Err(Error::Http(status));
        }
        Ok(())
    }

    pub fn finish(
        &self,
        release: &DraftRelease,
        tag: &Tag,
        target: &ObjectId,
    ) -> Result<ConfirmedRelease, Error> {
        self.finish_with_visibility(release, tag, target, false, None)
    }

    pub fn finish_with_visibility(
        &self,
        release: &DraftRelease,
        tag: &Tag,
        target: &ObjectId,
        keep_draft: bool,
        latest: Option<bool>,
    ) -> Result<ConfirmedRelease, Error> {
        if !self.forge.tag_at(tag, target)? {
            return Err(Error::Invalid("Verified release tag disappeared"));
        }
        let path = format!("/releases/{}", release.id);
        let read = || -> Result<DraftRelease, Error> {
            let current: DraftRelease = self.api.request("GET", &path, None)?;
            if current.id != release.id
                || current.tag_name != tag.as_str()
                || current.name != release.name
                || current.body != release.body
                || current.prerelease != release.prerelease
                || current.target_commitish != release.target_commitish
            {
                return Err(Error::Invalid(
                    "Release changed during evidence verification",
                ));
            }
            Ok(current)
        };
        let mut current = read()?;
        let mut created = false;
        if current.draft {
            if !release.draft {
                return Err(Error::Invalid("Published release is now a draft"));
            }
            if keep_draft {
                return Ok(ConfirmedRelease {
                    draft: true,
                    created: false,
                    notes_url: current.html_url,
                });
            }
            let mut payload = json!({"draft":false});
            if let Some(latest) = latest.filter(|_| self.provider == Provider::GitHub) {
                payload["make_latest"] = latest.to_string().into();
            }
            let patched = self.api.request::<Value>("PATCH", &path, Some(&payload));
            current = read()?;
            if current.draft {
                return Err(patched
                    .err()
                    .unwrap_or(Error::Invalid("Release is still a draft")));
            }
            created = patched.is_ok();
        }
        Ok(ConfirmedRelease {
            draft: false,
            created,
            notes_url: current.html_url,
        })
    }
}
