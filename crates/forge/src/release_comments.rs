//! Forge evidence and idempotent delivery for post-publication comments.
use crate::{Discussion, Error, GitHub, GitLab, ObjectId, ReleasePulls};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ReleasedItem {
    Pull(u64),
    Issue(u64),
}

pub enum ReleaseComments<'a> {
    Bitbucket(&'a crate::BitbucketCloud),
    GitHub(&'a GitHub),
    GitLab(&'a GitLab, u64),
}

impl ReleaseComments<'_> {
    fn discussion(&self, number: u64) -> Result<Discussion<'_>, Error> {
        match self {
            Self::Bitbucket(forge) => forge.discussion(number),
            Self::GitHub(forge) => forge.discussion(number),
            Self::GitLab(forge, _) => forge.discussion(number),
        }
    }

    pub fn runner(&self) -> Result<String, Error> {
        self.discussion(0)?.runner()
    }

    pub fn pull(&self, commit: &ObjectId) -> Result<Option<u64>, Error> {
        match self {
            Self::Bitbucket(forge) => forge.released_pull(commit),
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

    pub fn visit_closed_issues(
        &self,
        pull: u64,
        mut visit: impl FnMut(u64, Result<bool, Error>),
    ) -> Result<(), Error> {
        let discussion = self.discussion(pull)?;
        match self {
            Self::Bitbucket(_) => {}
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
                            visit(number(issue, "number")?, Ok(true));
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
                    let closed = self
                        .pages(&format!("/issues/{iid}/resource_state_events"))
                        .map(|events| {
                            events
                                .iter()
                                .max_by_key(|row| row["id"].as_u64())
                                .is_some_and(|event| {
                                    event["state"] == "closed"
                                        && event["source_merge_request_id"] == id
                                })
                        });
                    visit(iid, closed);
                }
            }
        }
        Ok(())
    }

    fn comment_path(&self, item: ReleasedItem) -> Result<(u64, String), Error> {
        Ok(match (self, item) {
            (Self::Bitbucket(_), ReleasedItem::Pull(n)) => {
                (n, format!("/pullrequests/{n}/comments"))
            }
            (Self::Bitbucket(_), ReleasedItem::Issue(_)) => {
                return Err(Error::Invalid(
                    "Bitbucket supports release comments on pull requests only",
                ));
            }
            (Self::GitLab(..), ReleasedItem::Pull(n)) => (n, format!("/merge_requests/{n}/notes")),
            (Self::GitLab(..), ReleasedItem::Issue(n)) => (n, format!("/issues/{n}/notes")),
            (_, ReleasedItem::Pull(n) | ReleasedItem::Issue(n)) => {
                (n, format!("/issues/{n}/comments"))
            }
        })
    }

    pub fn delivered(&self, item: ReleasedItem, author: &str, marker: &str) -> Result<bool, Error> {
        let (number, path) = self.comment_path(item)?;
        Ok(self
            .discussion(number)?
            .comments_at(&path)?
            .iter()
            .any(|c| c.author == author && c.body.lines().any(|line| line == marker)))
    }

    pub fn deliver(
        &self,
        item: ReleasedItem,
        author: &str,
        marker: &str,
        message: &str,
    ) -> Result<(), Error> {
        if !self.delivered(item, author, marker)? {
            let (number, path) = self.comment_path(item)?;
            self.discussion(number)?
                .reply_at(&path, &format!("{message}\n\n{marker}"))?;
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
