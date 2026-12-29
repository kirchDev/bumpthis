use super::{GitLab, GitLabRelease};
use crate::{
    ConfirmedRelease, Error, IntegratedRelease, PublicationMode, ReleaseText, Tag, artifact_sha256,
    http::encode, publication::publish_with, transfer,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;

#[derive(Default, Deserialize)]
pub(super) struct Assets {
    links: Vec<Link>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Link {
    name: String,
    url: String,
}

impl Assets {
    fn link(&self, name: &str) -> Result<&Link, Error> {
        let mut matches = self.links.iter().filter(|link| link.name == name);
        let link = matches
            .next()
            .ok_or(Error::Invalid("Missing GitLab release attachment"))?;
        if matches.next().is_some() {
            return Err(Error::Invalid("Ambiguous GitLab release attachment"));
        }
        Ok(link)
    }
}

impl GitLab {
    fn attachment_url(
        &self,
        existing: Option<&GitLabRelease>,
        name: &str,
        local: Option<&Path>,
    ) -> Result<(String, String), Error> {
        let base = format!("{}/packages/generic/bumpthis-", self.api.endpoint);
        let suffix = format!("/1.0.0/{}", encode(name));
        let existing_link = existing.map(|r| r.assets.link(name)).transpose()?;
        let digest = if let Some(path) = local {
            artifact_sha256(path)?
        } else {
            existing_link
                .and_then(|link| link.url.strip_prefix(&base))
                .and_then(|s| s.strip_suffix(&suffix))
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or(Error::Invalid("Invalid GitLab package attachment link"))?
                .to_owned()
        };
        let url = format!("{base}{digest}{suffix}");
        if existing_link.is_some_and(|link| link.url != url) {
            return Err(Error::Invalid(
                "GitLab release attachment has conflicting content",
            ));
        }
        Ok((digest, url))
    }

    /// Check the package bytes and any persisted release link using only reads.
    pub fn inspect_attachment(
        &self,
        tag: &Tag,
        name: &str,
        local: Option<&Path>,
        readback: &Path,
    ) -> Result<bool, Error> {
        self.require_package_read()?;
        let existing = self.lookup_release(tag)?;
        let (digest, url) = self.attachment_url(existing.as_ref(), name, local)?;
        match transfer::file(&self.api, transfer::Format::GitLab, &url, readback, false) {
            Err(Error::Http(404)) if existing.is_none() && local.is_some() => Ok(false),
            Err(err) => Err(err),
            Ok(_) if artifact_sha256(readback)? == digest => Ok(true),
            Ok(_) => Err(Error::Invalid(
                "GitLab package attachment has conflicting content",
            )),
        }
    }

    /// Stage content-addressed package files and create the release with all links at once.
    pub fn publish_attachments(
        &self,
        tag: &Tag,
        repo: &IntegratedRelease,
        text: ReleaseText<'_>,
        mode: PublicationMode,
        names: &[String],
        inputs: Option<&Path>,
    ) -> Result<ConfirmedRelease, Error> {
        let target = &repo.commit;
        self.require_package_read()?;
        let existing = self.lookup_release(tag)?;
        let mut links = Vec::new();
        let readback = repo.path().join(".git/package-readback");
        for name in names {
            let local = inputs.map(|dir| dir.join(name));
            let (digest, url) = self.attachment_url(existing.as_ref(), name, local.as_deref())?;
            let transfer = |path: &Path, upload| {
                transfer::file(&self.api, transfer::Format::GitLab, &url, path, upload).map(|_| ())
            };
            let upload = || {
                // A previously inspected package may have disappeared in the meantime.
                self.require_release_writes(mode, false, true)?;
                transfer(
                    local
                        .as_deref()
                        .ok_or(Error::Invalid("Missing package input"))?,
                    true,
                )
            };
            transfer::stage_file(
                || transfer(&readback, false),
                (existing.is_none() && mode != PublicationMode::VerifyOnly).then_some(upload),
            )?;
            if artifact_sha256(&readback)? != digest {
                return Err(Error::Invalid(
                    "GitLab package attachment has conflicting content",
                ));
            }
            links.push(Link {
                name: name.clone(),
                url,
            });
        }
        let result = publish_with(self, tag, target, text, false, mode, || {
            let record: GitLabRelease = self.api.request("POST", "/releases", Some(&json!({
                "tag_name": tag.as_str(), "name": text.title, "description": text.body, "assets": {"links": links}
            })))?;
            record.commit.check_target(tag, target)?;
            record.metadata(tag)
        })?;
        let winner = self
            .lookup_release(tag)?
            .ok_or(Error::Invalid("GitLab release is missing"))?;
        for link in &links {
            if winner.assets.link(&link.name)? != link {
                return Err(Error::Invalid(
                    "GitLab release attachment has conflicting content",
                ));
            }
        }
        Ok(result)
    }
}
