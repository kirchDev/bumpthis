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
        let path = self.path();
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
            let result: Value = self.api.request_url("GET", &url, None)?;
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
        let Some(row) = self.api.lookup::<Value>(&path)? else {
            return Ok(false);
        };
        Ok(match self.service {
            Service::Gitlab => row["access_level"].as_u64().ok_or(Error::InvalidResponse)? >= 30,
            _ => matches!(
                string(&row["permission"])?,
                "write" | "maintain" | "admin" | "owner"
            ),
        })
    }

    pub fn reply(&self, body: &str) -> Result<(), Error> {
        let payload = if matches!(self.service, Service::Bitbucket) {
            json!({"content":{"raw":body}})
        } else {
            json!({"body":body})
        };
        self.api
            .request::<Value>("POST", &self.path(), Some(&payload))?;
        Ok(())
    }
}
