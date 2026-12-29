//! Stage evidence on draft-capable forges and re-read persisted assets before publication.
use crate::{
    Capability, ConfirmedRelease, Error, ObjectId, PublicationMode, Repository, Tag,
    http::{Rest, encode, validated_base},
    publication::{Publisher, create_and_verify_tag},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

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
    pub html_url: Option<String>,
    upload_url: Option<String>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    browser_download_url: Option<String>,
    digest: Option<String>,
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
    fn gitea_download_url(&self, repository: &Repository) -> Result<String, Error> {
        let url = self
            .browser_download_url
            .as_deref()
            .ok_or(Error::InvalidResponse)?;
        if let Some((base, path)) = url.split_once("/releases/download/") {
            validated_base(base, repository.host(), None)?;
            // The tag is a URL path segment and can include @ or percent-encoded bytes.
            if !path.split('/').all(|part| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@%".contains(&b))
            }) {
                return Err(Error::InvalidResponse);
            }
        } else {
            // With duplicate names the list supplies an attachment-specific UUID URL.
            validated_base(url, repository.host(), None)?;
        }
        Ok(url.to_owned())
    }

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
            create_and_verify_tag(self.forge, tag, target)?;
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
        let path = format!("/releases/{}/assets", release.id);
        if self.provider == Provider::Gitea {
            let assets: Vec<Asset> = self.api.request("GET", &path, None)?;
            return Ok(assets
                .into_iter()
                .filter(|a| a.name == name)
                .min_by_key(|a| a.id));
        }
        self.pages(&path, |a: &Asset| a.name == name)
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
            Provider::Gitea => asset.gitea_download_url(self.repo)?,
        };
        crate::transfer::file(self.api, self.provider.into(), &url, dest, false)?;
        // Gitea 29 omits the digest for attachments stored before the upgrade.
        if self.provider == Provider::Gitea
            && let Some(digest) = asset.digest
        {
            let expected = digest.strip_prefix("sha256:").ok_or(Error::Invalid(
                "Expected a SHA-256 digest for the Gitea attachment",
            ))?;
            if !expected.eq_ignore_ascii_case(&crate::artifact_sha256(dest)?) {
                return Err(Error::Invalid(
                    "Downloaded Gitea attachment does not match its SHA-256 digest",
                ));
            }
        }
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
                let alternate = crate::github::cloud(self.repo.host())
                    .then(|| format!("uploads.{}", self.repo.host()));
                let url = validated_base(base, self.repo.host(), alternate.as_deref())?;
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
        let response = match crate::transfer::file(
            self.api,
            self.provider.into(),
            &format!("{base}?name={}", encode(name)),
            file,
            true,
        ) {
            Ok(body) => body,
            Err(error) => {
                // A failed create can mean another publisher won or the response was lost.
                return match self.asset(release, name)? {
                    Some(asset) if !asset.is_empty_starter() => Ok(()),
                    _ => Err(error),
                };
            }
        };

        if self.provider == Provider::Gitea {
            let created: Asset =
                serde_json::from_slice(&response).map_err(|_| Error::InvalidResponse)?;
            if created.name != name {
                return Err(Error::InvalidResponse);
            }
            for delay in [1, 2, 4] {
                match self.reconcile_gitea_upload(release, name, created.id) {
                    Err(Error::Http(429)) => {
                        std::thread::sleep(std::time::Duration::from_secs(delay))
                    }
                    result => return result,
                }
            }
            return self.reconcile_gitea_upload(release, name, created.id);
        }
        Ok(())
    }

    fn reconcile_gitea_upload(
        &self,
        release: &DraftRelease,
        name: &str,
        created: u64,
    ) -> Result<(), Error> {
        let winner = self
            .asset(release, name)?
            .ok_or(Error::Invalid("Uploaded attachment is missing"))?;
        if winner.id < created {
            let url = format!(
                "{}/releases/{}/assets/{created}",
                self.api.endpoint, release.id
            );
            let (status, _) = self.api.http.send("DELETE", &url, &self.api.token, None)?;
            if !matches!(status, 204 | 404) {
                return Err(Error::Http(status));
            }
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
                    attachment_urls: Vec::new(),
                    draft: true,
                    created: false,
                    notes_url: current.html_url,
                });
            }
            let mut payload = json!({"draft":false});
            if let Some(latest) = self.forge.make_latest(latest, current.prerelease) {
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
            attachment_urls: Vec::new(),
            draft: false,
            created,
            notes_url: current.html_url,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitea_attachment_urls_accept_encoded_tags_only_on_the_trusted_host() {
        let repo = Repository::new("forge.test", "org/repo").unwrap();
        for (host, valid) in [
            ("forge.test", true),
            ("other.test", false),
            ("forge.test@other.test", false),
        ] {
            let url = format!(
                "https://{host}/prefix/org/repo/releases/download/widget%2Fv1.2.3/tool.bin"
            );
            let asset: Asset = serde_json::from_value(
                json!({"id": 1, "name": "tool.bin", "browser_download_url": url}),
            )
            .unwrap();
            assert_eq!(asset.gitea_download_url(&repo).ok(), valid.then_some(url));
        }
    }
}
