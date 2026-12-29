//! Comments and effective repository permissions on an existing managed PR.
use crate::{
    Error,
    http::{Rest, encode},
};
use serde_json::{Value, json};

pub struct Comment {
    pub id: u64,
    pub author: String,
    pub body: String,
}

#[derive(Clone, Copy)]
pub(crate) enum Service {
    Github,
    Gitea,
    Gitlab,
    Bitbucket,
}

pub struct Discussion<'a> {
    pub(crate) api: &'a Rest,
    pub(crate) service: Service,
    pub(crate) project: &'a str,
    pub(crate) number: u64,
}

fn string(value: &Value) -> Result<&str, Error> {
    value.as_str().ok_or(Error::InvalidResponse)
}

impl Discussion<'_> {
    fn path(&self) -> String {
        match self.service {
            Service::Github | Service::Gitea => format!("/issues/{}/comments", self.number),
            Service::Gitlab => format!("/merge_requests/{}/notes", self.number),
            Service::Bitbucket => format!("/pullrequests/{}/comments", self.number),
        }
    }

    pub fn comments(&self) -> Result<Vec<Comment>, Error> {
        self.comments_at(&self.path())
    }

    pub(crate) fn comments_at(&self, path: &str) -> Result<Vec<Comment>, Error> {
        let mut comments = Vec::new();
        let collection = format!("{}{path}?", self.api.endpoint);
        let mut next = None;
        let mut seen = std::collections::BTreeSet::new();
        for page in 1.. {
            let query = match self.service {
                Service::Github | Service::Gitlab => "per_page=50",
                Service::Gitea => "limit=50",
                Service::Bitbucket => "pagelen=50",
            };
            let url = next
                .take()
                .unwrap_or_else(|| format!("{collection}{query}&page={page}"));
            if !url.starts_with(&collection) || !seen.insert(url.clone()) {
                return Err(Error::InvalidResponse);
            }
            let value: Value = self.api.request_url("GET", &url, None)?;
            let cloud = matches!(self.service, Service::Bitbucket);
            let rows = if cloud { &value["values"] } else { &value }
                .as_array()
                .ok_or(Error::InvalidResponse)?;
            for row in rows {
                if row["deleted"] == true || row["system"] == true {
                    continue;
                }
                let author = match self.service {
                    Service::Bitbucket => string(&row["user"]["uuid"])?.to_owned(),
                    Service::Gitlab => row["author"]["id"]
                        .as_u64()
                        .ok_or(Error::InvalidResponse)?
                        .to_string(),
                    _ => string(&row["user"]["login"])?.to_owned(),
                };
                comments.push(Comment {
                    id: row["id"].as_u64().ok_or(Error::InvalidResponse)?,
                    author,
                    body: string(if cloud {
                        &row["content"]["raw"]
                    } else {
                        &row["body"]
                    })?
                    .to_owned(),
                });
            }
            if cloud {
                next = value["next"].as_str().map(str::to_owned);
            }
            if rows.is_empty()
                || (cloud && next.is_none())
                || (!cloud && !matches!(self.service, Service::Gitea) && rows.len() < 50)
            {
                break;
            }
        }
        comments.sort_by_key(|c| c.id);
        Ok(comments)
    }

    pub fn labels(&self) -> Result<Vec<String>, Error> {
        let path = match self.service {
            Service::Bitbucket => return Ok(Vec::new()),
            Service::Gitlab => format!("/merge_requests/{}", self.number),
            _ => format!("/issues/{}", self.number),
        };
        let row: Value = self.api.request("GET", &path, None)?;
        row["labels"]
            .as_array()
            .ok_or(Error::InvalidResponse)?
            .iter()
            .map(|label| {
                string(if matches!(self.service, Service::Gitlab) {
                    label
                } else {
                    &label["name"]
                })
                .map(str::to_owned)
            })
            .collect()
    }

    pub fn can_write(&self, author: &str) -> Result<bool, Error> {
        if matches!(self.service, Service::Bitbucket) {
            let (workspace, repo) = self.project.split_once('/').ok_or(Error::InvalidResponse)?;
            let query = encode(&format!("user.uuid=\"{author}\""));
            let url = format!(
                "https://api.bitbucket.org/2.0/workspaces/{workspace}/permissions/repositories/{repo}?q={query}"
            );
            let result: Value = match self.api.request_url("GET", &url, None) {
                Err(Error::Http(403)) => {
                    return Err(Error::Invalid(
                        "HTTP 403 from Bitbucket Cloud. Permission checks require repository admin access. Repository, project and workspace access tokens cannot query permissions",
                    ));
                }
                response => response?,
            };
            return Ok(result["values"]
                .as_array()
                .ok_or(Error::InvalidResponse)?
                .iter()
                .any(|entry| {
                    entry["user"]["uuid"] == author
                        && matches!(entry["permission"].as_str(), Some("write" | "admin"))
                }));
        }
        let author = encode(author);
        let path = match self.service {
            Service::Gitlab => format!("/members/all/{author}"),
            _ => format!("/collaborators/{author}/permission"),
        };
        let access = self.api.lookup::<Value>(&path);
        if matches!(self.service, Service::Gitea) && matches!(access, Err(Error::Http(403))) {
            return Err(Error::Invalid(
                "HTTP 403: the runner needs repository administrator access to look up another user's permission on Gitea or Forgejo",
            ));
        }
        let Some(row) = access? else {
            return Ok(false);
        };
        Ok(match self.service {
            Service::Gitlab => {
                row["state"] == "active"
                    && row
                        .get("membership_state")
                        .is_none_or(|value| value == "active")
                    && row["access_level"].as_u64().ok_or(Error::InvalidResponse)? >= 30
            }
            _ => matches!(
                string(&row["permission"])?,
                "write" | "maintain" | "admin" | "owner"
            ),
        })
    }

    pub(crate) fn graphql(&self, payload: &Value) -> Result<Value, Error> {
        let base = self
            .api
            .endpoint
            .strip_suffix(&format!("/repos/{}", self.project))
            .ok_or(Error::InvalidResponse)?;
        let url = format!("{}/graphql", base.strip_suffix("/v3").unwrap_or(base));
        let result: Value = self.api.request_url("POST", &url, Some(payload))?;
        if result.get("errors").is_some() {
            return Err(Error::InvalidResponse);
        }
        Ok(result)
    }

    /// Return the authenticated account in the same form as Comment::author.
    pub fn runner(&self) -> Result<String, Error> {
        let collection = match self.service {
            Service::Github | Service::Gitea => format!("/repos/{}", self.project),
            Service::Gitlab => format!("/projects/{}", encode(self.project)),
            Service::Bitbucket => format!("/repositories/{}", self.project),
        };
        let base = self
            .api
            .endpoint
            .strip_suffix(&collection)
            .ok_or(Error::InvalidResponse)?;
        if matches!(self.service, Service::Github) {
            // The REST /user endpoint requires a user token. Actions uses an installation token.
            let viewer = self.graphql(&json!({"query":"{ viewer { login } }"}))?;
            return string(&viewer["data"]["viewer"]["login"]).map(str::to_owned);
        }
        let viewer: Value = self.api.request_url("GET", &format!("{base}/user"), None)?;
        match self.service {
            Service::Gitlab => viewer["id"]
                .as_u64()
                .map(|id| id.to_string())
                .ok_or(Error::InvalidResponse),
            Service::Bitbucket => string(&viewer["uuid"]).map(str::to_owned),
            _ => string(&viewer["login"]).map(str::to_owned),
        }
    }

    pub fn reply(&self, body: &str) -> Result<(), Error> {
        self.reply_at(&self.path(), body)
    }

    pub(crate) fn reply_at(&self, path: &str, body: &str) -> Result<(), Error> {
        let payload = if matches!(self.service, Service::Bitbucket) {
            json!({"content":{"raw":body}})
        } else {
            json!({"body":body})
        };
        self.api.request::<Value>("POST", path, Some(&payload))?;
        Ok(())
    }
}
