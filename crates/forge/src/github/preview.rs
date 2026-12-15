use super::*;
use bumpthis_git::{
    MergeStrategy,
    preview::{PreviewHistory, PullHead},
};
use serde::de::DeserializeOwned;
use std::{collections::BTreeSet, path::Path};

const MARKER: &str = "<!-- bumpthis:pr-preview -->\n";
const CHECK_NAME: &str = "bumpthis / PR title";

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
    #[serde(rename = "ref")]
    pub branch: String,
}

impl PreviewPull {
    pub fn is_managed_release(&self) -> bool {
        self.head.branch.starts_with("bumpthis/release/")
    }
}

#[derive(Deserialize)]
pub struct PreviewFile {
    pub filename: String,
    pub previous_filename: Option<String>,
    pub status: Option<String>,
    sha: Option<String>,
}

impl GitHub {
    pub fn preview_merge_method(&self, pull: &PreviewPull) -> Result<Option<MergeStrategy>, Error> {
        use MergeStrategy::Merge;

        #[derive(Deserialize)]
        struct Rule {
            #[serde(rename = "type")]
            kind: String,
            parameters: Option<Value>,
        }
        let mut allowed = self.repository_merge_methods()?;

        let branch = encode(&pull.base.branch);
        for rule in self.preview_pages::<Rule>(&format!("/rules/branches/{branch}"))? {
            match rule.kind.as_str() {
                "required_linear_history" => allowed.retain(|method| *method != Merge),
                "pull_request" => {
                    if let Some(methods) = rule
                        .parameters
                        .as_ref()
                        .and_then(|p| p.get("allowed_merge_methods"))
                    {
                        let methods = methods.as_array().ok_or(Error::InvalidResponse)?;
                        allowed.retain(|method| {
                            methods
                                .iter()
                                .any(|entry| entry.as_str() == Some(method.as_str()))
                        });
                    }
                }
                "merge_queue" => {
                    let method = rule
                        .parameters
                        .as_ref()
                        .and_then(|p| p["merge_method"].as_str())
                        .ok_or(Error::InvalidResponse)?;
                    allowed.retain(|candidate| method.eq_ignore_ascii_case(candidate.as_str()));
                }
                _ => (),
            }
        }

        if allowed.first() == Some(&Merge) && self.classic_linear_history(&branch)? {
            allowed.remove(0);
        }
        Ok(allowed.first().copied())
    }

    fn repository_merge_methods(&self) -> Result<Vec<MergeStrategy>, Error> {
        #[derive(Deserialize)]
        struct Response {
            data: Option<Data>,
        }
        #[derive(Deserialize)]
        struct Data {
            repository: Option<Settings>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Settings {
            squash_merge_allowed: bool,
            merge_commit_allowed: bool,
            rebase_merge_allowed: bool,
        }
        let (owner, name) = self.repository.project().split_once('/').unwrap();
        let base = self
            .api
            .endpoint
            .strip_suffix(&format!("/repos/{owner}/{name}"))
            .unwrap();
        let url = match base.strip_suffix("/api/v3") {
            Some(server) => format!("{server}/api/graphql"),
            None => format!("{base}/graphql"),
        };
        // The REST repository response can omit these fields for read-only callers.
        let response: Response = self.api.request_url("POST", &url, Some(&json!({
            "query": "query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { squashMergeAllowed mergeCommitAllowed rebaseMergeAllowed } }",
            "variables": {"owner": owner, "name": name},
        })))?;
        let settings = response
            .data
            .and_then(|data| data.repository)
            .ok_or(Error::InvalidResponse)?;
        Ok([
            (MergeStrategy::Squash, settings.squash_merge_allowed),
            (MergeStrategy::Merge, settings.merge_commit_allowed),
            (MergeStrategy::Rebase, settings.rebase_merge_allowed),
        ]
        .into_iter()
        .filter_map(|(method, allowed)| allowed.then_some(method))
        .collect())
    }

    fn classic_linear_history(&self, branch: &str) -> Result<bool, Error> {
        let path = format!("/branches/{branch}");
        let info: Value = self.api.request("GET", &path, None)?;
        if info["protection"]["enabled"] == false || info["protected"] == false {
            return Ok(false);
        }
        let protection: Value = self
            .api
            .request("GET", &format!("{path}/protection"), None)?;
        Ok(protection["required_linear_history"]["enabled"] == true)
    }

    pub fn preview_history(
        &self,
        root: &Path,
        pull: &PreviewPull,
        method: MergeStrategy,
    ) -> Result<PreviewHistory, Error> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let base = ObjectId::new(&pull.base.sha)?;
        let head = ObjectId::new(&pull.head.sha)?;
        let credential = STANDARD.encode(format!("x-access-token:{}", self.api.token.secret));
        PreviewHistory::new(
            root,
            base.as_str(),
            PullHead {
                id: head.as_str(),
                url: &format!("https://{}.git", self.repository),
                reference: &format!("refs/pull/{}/head", pull.number),
                authorization: &format!("Authorization: Basic {credential}"),
            },
            method,
            &pull.title,
        )
        .map_err(|_| {
            Error::Invalid("Could not project the pull request history against the current base")
        })
    }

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
        conclusion: &str,
        title: &str,
        app: &AppIdentity,
        comment: bool,
    ) -> Result<String, Error> {
        let head = ObjectId::new(&expected.head.sha)?;
        if self.current_preview(expected)?.is_none() {
            return Ok("stale".into());
        }
        let external_id = format!("bumpthis:pr-preview:{}", expected.number);
        let owned = self.owned_preview_check(&head, &external_id, app)?;
        let mut payload = json!({
            "name": CHECK_NAME,
            "external_id": external_id,
            "status": "completed",
            "conclusion": conclusion,
            "output": {"title": title, "summary": summary},
        });
        let (method, path) = match owned {
            Some(id) => ("PATCH", format!("/check-runs/{id}")),
            None => {
                payload["head_sha"] = json!(head.as_str());
                ("POST", "/check-runs".into())
            }
        };
        if self.current_preview(expected)?.is_none() {
            return Ok("stale".into());
        }
        self.api
            .request::<Value>(method, &path, Some(&payload))
            .map_err(check_permission)?;

        if comment && !expected.is_managed_release() {
            match self.preview_comment(expected, app, summary) {
                Ok(false) => return Ok("stale".into()),
                Ok(true) => (),
                Err(Error::Http(401 | 403)) => {
                    return Ok("missing write permission for comment".into());
                }
                Err(error) => return Ok(format!("check delivered; comment failed: {error}")),
            }
        }
        Ok("delivered".into())
    }

    fn owned_preview_check(
        &self,
        head: &ObjectId,
        external_id: &str,
        app: &AppIdentity,
    ) -> Result<Option<u64>, Error> {
        #[derive(Deserialize)]
        struct CheckRuns {
            check_runs: Vec<CheckRun>,
        }
        #[derive(Deserialize)]
        struct CheckRun {
            id: u64,
            name: String,
            head_sha: String,
            external_id: Option<String>,
            app: Option<CheckApp>,
        }
        #[derive(Deserialize)]
        struct CheckApp {
            slug: Option<String>,
        }

        for page in 1.. {
            let path = format!(
                "/commits/{}/check-runs?check_name={}&filter=all&per_page=100&page={page}",
                head.as_str(),
                encode(CHECK_NAME)
            );
            let checks: CheckRuns = self
                .api
                .request("GET", &path, None)
                .map_err(check_permission)?;
            let done = checks.check_runs.len() < 100;
            if let Some(check) = checks.check_runs.into_iter().find(|check| {
                check.name == CHECK_NAME
                    && check.head_sha == head.as_str()
                    && check.external_id.as_deref() == Some(external_id)
                    && check
                        .app
                        .as_ref()
                        .and_then(|check_app| check_app.slug.as_deref())
                        == Some(app.slug.as_str())
            }) {
                return Ok(Some(check.id));
            }
            if done {
                break;
            }
        }
        Ok(None)
    }

    fn preview_comment(
        &self,
        expected: &PreviewPull,
        app: &AppIdentity,
        summary: &str,
    ) -> Result<bool, Error> {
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
        let login = format!("{}[bot]", app.slug);
        let owned = self.preview_pages::<Comment>(&path)?.into_iter().find(|c| {
            c.user.r#type == "Bot" && c.user.login == login && c.body.starts_with(MARKER)
        });
        let body = format!("{MARKER}{summary}");
        if self.current_preview(expected)?.is_none() {
            return Ok(false);
        }
        let (method, path) = match owned {
            Some(c) if c.body == body => return Ok(true),
            Some(c) => ("PATCH", format!("/issues/comments/{}", c.id)),
            None => ("POST", path),
        };
        self.api
            .request::<Value>(method, &path, Some(&json!({"body": body})))?;
        Ok(true)
    }
}

fn check_permission(error: Error) -> Error {
    match error {
        Error::Http(401 | 403) => Error::Invalid(
            "GitHub denied access to the PR title check. Grant the publish token checks: write.",
        ),
        other => other,
    }
}
