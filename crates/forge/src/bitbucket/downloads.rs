use super::BitbucketCloud;
use crate::{Error, Tag, artifact_sha256, http::encode, transfer};
use std::path::Path;

impl BitbucketCloud {
    /// An encoded tag cannot contain the literal separator, even for nested tag names.
    fn stored_name(tag: &Tag, name: &str) -> String {
        format!("{}+{name}", encode(tag.as_str()))
    }

    pub fn download_url(&self, tag: &Tag, name: &str) -> String {
        format!(
            "https://{}/downloads/{}",
            self.repository,
            encode(&Self::stored_name(tag, name))
        )
    }

    /// Check existing bytes before a multipart upload, then verify the bytes served by Downloads.
    pub fn reconcile_download(
        &self,
        tag: &Tag,
        name: &str,
        local: Option<&Path>,
        readback: &Path,
        upload: bool,
    ) -> Result<bool, Error> {
        let stored = Self::stored_name(tag, name);
        let collection = format!("{}/downloads", self.api.endpoint);
        let url = format!("{collection}/{}", encode(&stored));
        let format = || transfer::Format::Bitbucket(&stored);
        let download = || transfer::file(&self.api, format(), &url, readback, false).map(|_| ());
        let send = || {
            transfer::file(
                &self.api,
                format(),
                &collection,
                local.ok_or(Error::Invalid("Missing attachment input"))?,
                true,
            )
            .map(|_| ())
        };
        match transfer::stage_file(download, upload.then_some(send)) {
            Err(Error::Http(404)) if !upload => return Ok(false),
            result => result?,
        }
        if let Some(local) = local
            && artifact_sha256(readback)? != artifact_sha256(local)?
        {
            return Err(Error::Invalid("Bitbucket download has conflicting content"));
        }
        Ok(true)
    }
}
