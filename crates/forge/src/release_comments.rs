//! Forge evidence and idempotent delivery for post-publication comments.
use crate::{Discussion, Error, GitHub, GitLab, ObjectId, ReleasePulls, http::encode};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ReleasedItem {
    Pull(u64),
    Issue(u64),
}

pub enum ReleaseComments<'a> {
    GitHub(&'a GitHub),
    GitLab(&'a GitLab, u64),
}

impl ReleaseComments<'_> {
    fn discussion(&self, number: u64) -> Result<Discussion<'_>, Error> {
        match self {
            Self::GitHub(forge) => forge.discussion(number),
            Self::GitLab(forge, _) => forge.discussion(number),
        }
    }

    pub fn runner(&self) -> Result<String, Error> {
        self.discussion(0)?.runner()
    }

    pub fn pull(&self, commit: &ObjectId) -> Result<Option<u64>, Error> {
        match self {
            Self::GitHub(forge) => Ok(forge.merged_pull_details(commit)?.map(|p| p.number)),
            Self::GitLab(_, project) => {
                let rows = self.pages(&format!(
                    "/repository/commits/{}/merge_requests",
                    commit.as_str()
                ))?;
                let mut merged = rows
                    .iter()
                    .filter(|row| row["state"] == "merged" && row["target_project_id"] == *project);
                match (merged.next(), merged.next()) {
                    (Some(row), None) => Ok(Some(number(row, "iid")?)),
                    _ => Ok(None),
                }
            }
        }
    }

    fn pages(&self, path: &str) -> Result<Vec<Value>, Error> {
        let discussion = self.discussion(0)?;
        let mut rows = Vec::new();
        for page in 1.. {
            let batch: Vec<Value> =
                discussion
                    .api
                    .request("GET", &format!("{path}?per_page=100&page={page}"), None)?;
            let done = batch.len() < 100;
            rows.extend(batch);
            if done {
                break;
            }
        }
        Ok(rows)
    }

    pub fn closed_issues(&self, pull: u64) -> Result<Vec<u64>, Error> {
        let discussion = self.discussion(pull)?;
        let mut issues = Vec::new();
        match self {
            Self::GitHub(_) => {
                let (owner, repo) = discussion
                    .project
                    .split_once('/')
                    .ok_or(Error::InvalidResponse)?;
                let mut after = None::<String>;
                loop {
                    let result = discussion.graphql(&json!({"query": GITHUB_CLOSURES,
                        "variables":{"owner":owner,"repo":repo,"pr":pull,"after":after}}))?;
                    let pr = &result["data"]["repository"]["pullRequest"];
                    let id = pr["id"].as_str().ok_or(Error::InvalidResponse)?;
                    let refs = &pr["closingIssuesReferences"];
                    for issue in refs["nodes"].as_array().ok_or(Error::InvalidResponse)? {
                        if issue["closed"] == true
                            && issue["repository"]["nameWithOwner"]
                                .as_str()
                                .is_some_and(|s| s.eq_ignore_ascii_case(discussion.project))
                            && issue["timelineItems"]["nodes"][0]["closer"]["id"] == id
                        {
                            issues.push(number(issue, "number")?);
                        }
                    }
                    if !refs["pageInfo"]["hasNextPage"]
                        .as_bool()
                        .ok_or(Error::InvalidResponse)?
                    {
                        break;
                    }
                    let next = refs["pageInfo"]["endCursor"]
                        .as_str()
                        .ok_or(Error::InvalidResponse)?;
                    if after.as_deref() == Some(next) {
                        return Err(Error::InvalidResponse);
                    }
                    after = Some(next.to_owned());
                }
            }
            Self::GitLab(_, project) => {
                let path = format!("/merge_requests/{pull}");
                let mr: Value = discussion.api.request("GET", &path, None)?;
                let id = number(&mr, "id")?;
                for issue in self.pages(&format!("{path}/closes_issues"))? {
                    if issue["state"] != "closed" || issue["project_id"] != *project {
                        continue;
                    }
                    let iid = number(&issue, "iid")?;
                    let events = self.pages(&format!("/issues/{iid}/resource_state_events"))?;
                    if events
                        .iter()
                        .max_by_key(|row| row["id"].as_u64())
                        .is_some_and(|event| {
                            event["state"] == "closed" && event["source_merge_request_id"] == id
                        })
                    {
                        issues.push(iid);
                    }
                }
            }
        }
        Ok(issues)
    }

    /// The forge atomically creates a per-release branch. Only its creator delivers.
    pub fn with_lock(&self, commit: &ObjectId, deliver: impl FnOnce()) -> Result<(), Error> {
        let name = format!("bumpthis/comments/{}", commit.as_str());
        let discussion = self.discussion(0)?;
        let (create, payload, delete) = match self {
            Self::GitHub(_) => (
                "/git/refs",
                json!({"ref":format!("refs/heads/{name}"),"sha":commit.as_str()}),
                format!("/git/refs/heads/{name}"),
            ),
            Self::GitLab(..) => (
                "/repository/branches",
                json!({"branch":name,"ref":commit.as_str()}),
                format!("/repository/branches/{}", encode(&name)),
            ),
        };
        discussion
            .api
            .request::<Value>("POST", create, Some(&payload))?;
        deliver();
        let url = format!("{}{delete}", discussion.api.endpoint);
        let (status, _) = discussion
            .api
            .http
            .send("DELETE", &url, &discussion.api.token, None)?;
        if !(200..300).contains(&status) {
            return Err(Error::Http(status));
        }
        Ok(())
    }

    pub fn deliver(
        &self,
        item: ReleasedItem,
        author: &str,
        marker: &str,
        message: &str,
    ) -> Result<(), Error> {
        let (number, path) = match (self, item) {
            (Self::GitLab(..), ReleasedItem::Pull(n)) => (n, format!("/merge_requests/{n}/notes")),
            (Self::GitLab(..), ReleasedItem::Issue(n)) => (n, format!("/issues/{n}/notes")),
            (_, ReleasedItem::Pull(n) | ReleasedItem::Issue(n)) => {
                (n, format!("/issues/{n}/comments"))
            }
        };
        let discussion = self.discussion(number)?;
        if !discussion
            .comments_at(&path)?
            .iter()
            .any(|c| c.author == author && c.body.lines().any(|line| line == marker))
        {
            discussion.reply_at(&path, &format!("{message}\n\n{marker}"))?;
        }
        Ok(())
    }
}

fn number(row: &Value, key: &str) -> Result<u64, Error> {
    row[key].as_u64().ok_or(Error::InvalidResponse)
}

const GITHUB_CLOSURES: &str = r#"
query($owner:String!, $repo:String!, $pr:Int!, $after:String) {
  repository(owner:$owner, name:$repo) {
    pullRequest(number:$pr) {
      id
      closingIssuesReferences(first:100, after:$after) {
        nodes { number closed repository { nameWithOwner }
          timelineItems(last:1, itemTypes:[CLOSED_EVENT]) {
            nodes { ... on ClosedEvent { closer { ... on PullRequest { id } } } }
          }
        }
        pageInfo { hasNextPage endCursor }
      }
    }
  }
}"#;
