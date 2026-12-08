use super::*;
use serde::de::DeserializeOwned;
use std::collections::BTreeSet;

const MARKER: &str = "<!-- bumpthis:pr-preview -->\n";

#[derive(Deserialize)]
pub struct PreviewPull {
    pub number: u64,
    pub title: String,
    state: String,
    pub base: PreviewBase,
    pub head: PreviewHead,
    pub changed_files: usize,
}

#[derive(Deserialize, PartialEq)]
pub struct PreviewBase {
    pub sha: String,
    #[serde(rename = "ref")]
    pub branch: String,
}

#[derive(Deserialize, PartialEq)]
pub struct PreviewHead {
    pub sha: String,
}

#[derive(Deserialize)]
pub struct PreviewFile {
    pub filename: String,
    pub previous_filename: Option<String>,
    pub status: Option<String>,
    sha: Option<String>,
}

impl GitHub {
    pub fn current_preview(&self, expected: &PreviewPull) -> Result<Option<PreviewPull>, Error> {
        let live: PreviewPull =
            self.api
                .request("GET", &format!("/pulls/{}", expected.number), None)?;
        Ok((live.number == expected.number
            && live.state == "open"
            && live.title == expected.title
            && live.base == expected.base
            && live.head == expected.head)
            .then_some(live))
    }

    fn preview_pages<T: DeserializeOwned>(&self, path: &str) -> Result<Vec<T>, Error> {
        let mut rows = Vec::new();
        for page in 1.. {
            let batch: Vec<T> =
                self.api
                    .request("GET", &format!("{path}?per_page=100&page={page}"), None)?;
            let done = batch.len() < 100;
            rows.extend(batch);
            if done {
                break;
            }
        }
        Ok(rows)
    }

    pub fn preview_paths(&self, pull: &PreviewPull) -> Result<Option<BTreeSet<String>>, Error> {
        Ok(self.preview_files(pull)?.map(|files| {
            files
                .into_iter()
                .flat_map(|f| std::iter::once(f.filename).chain(f.previous_filename))
                .collect()
        }))
    }

    pub fn preview_files(&self, pull: &PreviewPull) -> Result<Option<Vec<PreviewFile>>, Error> {
        let files = self.preview_pages(&format!("/pulls/{}/files", pull.number))?;
        Ok((files.len() == pull.changed_files).then_some(files))
    }

    /// Read the immutable Git blob named by the PR file listing.
    pub fn preview_blob(&self, file: &PreviewFile) -> Result<Vec<u8>, Error> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        #[derive(Deserialize)]
        struct Blob {
            encoding: String,
            content: String,
        }
        let sha = ObjectId::new(file.sha.as_deref().ok_or(Error::InvalidResponse)?)?;
        let blob: Blob = self
            .api
            .request("GET", &format!("/git/blobs/{}", sha.as_str()), None)?;
        if blob.encoding != "base64" {
            return Err(Error::InvalidResponse);
        }
        STANDARD
            .decode(blob.content.replace(['\r', '\n'], ""))
            .map_err(|_| Error::InvalidResponse)
    }

    pub fn publish_preview(
        &self,
        expected: &PreviewPull,
        summary: &str,
        state: &str,
        description: &str,
    ) -> Result<String, Error> {
        let base = ObjectId::new(&expected.base.sha)?;
        let head = ObjectId::new(&expected.head.sha)?;
        if self.current_preview(expected)?.is_none() {
            return Ok("stale".into());
        }
        #[derive(Deserialize)]
        struct Comment {
            id: u64,
            body: String,
            user: Author,
        }
        #[derive(Deserialize)]
        struct Author {
            login: String,
            r#type: String,
        }
        let path = format!("/issues/{}/comments", expected.number);
        let owned = self.preview_pages::<Comment>(&path)?.into_iter().find(|c| {
            c.user.r#type == "Bot"
                && c.user.login == "github-actions[bot]"
                && c.body.starts_with(MARKER)
        });
        let body = format!(
            "{MARKER}Assuming one squash commit with the current PR title on base `{}`, using the PR’s changed paths.\n\n{summary}",
            &base.as_str()[..12]
        );
        if self.current_preview(expected)?.is_none() {
            return Ok("stale".into());
        }
        let mut denied = Vec::new();
        let mut write = |operation, method, path: &str, payload| match self.api.request::<Value>(
            method,
            path,
            Some(&payload),
        ) {
            Ok(_) => Ok(()),
            Err(Error::Http(401 | 403)) => {
                denied.push(operation);
                Ok(())
            }
            Err(error) => Err(error),
        };
        match owned {
            None => write("comment", "POST", &path, json!({"body":body}))?,
            Some(c) if c.body != body => write(
                "comment",
                "PATCH",
                &format!("/issues/comments/{}", c.id),
                json!({"body":body}),
            )?,
            _ => {}
        }
        if self.current_preview(expected)?.is_none() {
            return Ok("stale".into());
        }
        write(
            "title status",
            "POST",
            &format!("/statuses/{}", head.as_str()),
            json!({
                "context":"bumpthis / PR title", "state":state, "description":description
            }),
        )?;
        Ok(if denied.is_empty() {
            "delivered".into()
        } else {
            format!("missing write permission for {}", denied.join(", "))
        })
    }
}
