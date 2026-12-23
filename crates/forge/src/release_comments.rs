//! Forge evidence and idempotent delivery for post-publication comments.
use crate::{Discussion, Error, GitHub, GitLab, ObjectId, ReleasePulls};
use jiff::Timestamp;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ReleasedItem {
    Pull(u64),
    Issue(u64),
}

/// A merged pull request that carried a released commit.
#[derive(Debug, PartialEq, Eq)]
pub struct ReleasedPull {
    pub number: u64,
    /// The branch it merged into, when the forge reports one.
    pub base: Option<String>,
    pub body: String,
    merged_at: Option<Timestamp>,
    promotion: bool,
}

/// An issue number named by released pull requests, as the forge records it now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamedIssue {
    Open,
    Closed,
    /// Reopened since the last of the pull requests merged.
    Reopened,
    /// A pull request, or an issue that moved to another repository.
    Elsewhere,
}

/// GitHub's limit for the commit list of one pull request.
const GITHUB_COMMIT_LIMIT: usize = 250;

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

    /// The one pull request that introduced this commit. A promotion of an
    /// integration branch lists the commit too and yields to the other pull request.
    pub fn pull(
        &self,
        commit: &ObjectId,
        integration_branches: &[String],
    ) -> Result<Option<ReleasedPull>, Error> {
        let promotes = |local: bool, head: Option<&str>| {
            local && head.is_some_and(|head| integration_branches.iter().any(|b| b == head))
        };
        let mut pulls: Vec<_> = match self {
            Self::Bitbucket(forge) => {
                return Ok(forge.released_pull(commit)?.map(|number| ReleasedPull {
                    number,
                    base: None,
                    body: String::new(),
                    merged_at: None,
                    promotion: false,
                }));
            }
            Self::GitHub(forge) => forge
                .merged_commit_pulls(commit)?
                .into_iter()
                .map(|pull| ReleasedPull {
                    number: pull.number,
                    promotion: promotes(pull.local_head, pull.head_ref.as_deref()),
                    merged_at: pull.merged_at.as_deref().and_then(timestamp),
                    base: pull.base_ref,
                    body: pull.body,
                })
                .collect(),
            Self::GitLab(_, project) => {
                let rows = self.pages(&format!(
                    "/repository/commits/{}/merge_requests",
                    commit.as_str()
                ))?;
                rows.iter()
                    .filter(|row| row["state"] == "merged" && row["target_project_id"] == *project)
                    .map(|row| {
                        Ok(ReleasedPull {
                            number: number(row, "iid")?,
                            base: row["target_branch"].as_str().map(str::to_owned),
                            body: row["description"].as_str().unwrap_or_default().to_owned(),
                            merged_at: row["merged_at"].as_str().and_then(timestamp),
                            promotion: promotes(
                                row["source_project_id"] == *project,
                                row["source_branch"].as_str(),
                            ),
                        })
                    })
                    .collect::<Result<_, Error>>()?
            }
        };
        if pulls.len() > 1 {
            pulls.retain(|pull| !pull.promotion);
        }
        Ok(if pulls.len() == 1 { pulls.pop() } else { None })
    }

    /// Every commit message of a pull request, and whether the forge may have cut the list off.
    pub fn commit_messages(&self, pull: u64) -> Result<(Vec<String>, bool), Error> {
        let (path, field) = match self {
            Self::Bitbucket(_) => return Ok(Default::default()),
            Self::GitHub(_) => (format!("/pulls/{pull}/commits"), "/commit/message"),
            Self::GitLab(..) => (format!("/merge_requests/{pull}/commits"), "/message"),
        };
        let messages = self
            .pages(&path)?
            .iter()
            .map(|row| {
                let message = row.pointer(field).and_then(Value::as_str);
                message.map(str::to_owned).ok_or(Error::InvalidResponse)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let cut = matches!(self, Self::GitHub(_)) && messages.len() >= GITHUB_COMMIT_LIMIT;
        Ok((messages, cut))
    }

    /// Read an issue that these pull requests name.
    pub fn named_issue(&self, issue: u64, pulls: &[&ReleasedPull]) -> Result<NamedIssue, Error> {
        let reopened = match self {
            Self::Bitbucket(_) => return Ok(NamedIssue::Elsewhere),
            Self::GitHub(_) => {
                let discussion = self.discussion(issue)?;
                let (owner, repo) = discussion
                    .project
                    .split_once('/')
                    .ok_or(Error::InvalidResponse)?;
                let result = discussion.graphql(&json!({"query": GITHUB_ISSUE,
                    "variables":{"owner":owner,"repo":repo,"number":issue}}))?;
                let row = &result["data"]["repository"]["issueOrPullRequest"];
                match row["__typename"].as_str() {
                    Some("Issue") => {}
                    Some("PullRequest") => return Ok(NamedIssue::Elsewhere),
                    _ => return Err(Error::InvalidResponse),
                }
                let home = row["repository"]["nameWithOwner"]
                    .as_str()
                    .ok_or(Error::InvalidResponse)?;
                if !home.eq_ignore_ascii_case(discussion.project) {
                    return Ok(NamedIssue::Elsewhere);
                }
                match row["state"].as_str() {
                    Some("OPEN") => {}
                    Some("CLOSED") => return Ok(NamedIssue::Closed),
                    _ => return Err(Error::InvalidResponse),
                }
                row["timelineItems"]["nodes"]
                    .as_array()
                    .ok_or(Error::InvalidResponse)?
                    .iter()
                    .map(|event| instant(event, "createdAt"))
                    .collect::<Result<Vec<_>, _>>()?
            }
            Self::GitLab(forge, project) => {
                let path = format!("/issues/{issue}");
                let row: Value = forge.discussion(issue)?.api.request("GET", &path, None)?;
                if row["project_id"] != *project || row["moved_to_id"].is_u64() {
                    return Ok(NamedIssue::Elsewhere);
                }
                match row["state"].as_str() {
                    Some("opened") => {}
                    Some("closed") => return Ok(NamedIssue::Closed),
                    _ => return Err(Error::InvalidResponse),
                }
                self.pages(&format!("{path}/resource_state_events"))?
                    .iter()
                    .filter(|event| event["state"] != "closed")
                    .map(|event| instant(event, "created_at"))
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        let merged = pulls.iter().filter_map(|pull| pull.merged_at).max();
        // Without a merge time, any reopening keeps the issue open.
        Ok(match reopened.into_iter().max() {
            Some(reopened) if merged.is_none_or(|merged| merged <= reopened) => {
                NamedIssue::Reopened
            }
            _ => NamedIssue::Open,
        })
    }

    /// Close an issue as completed.
    pub fn close_issue(&self, issue: u64) -> Result<(), Error> {
        let (method, payload) = match self {
            Self::Bitbucket(_) => {
                return Err(Error::Invalid("Bitbucket Cloud has no issue tracker"));
            }
            Self::GitHub(_) => (
                "PATCH",
                json!({"state":"closed", "state_reason":"completed"}),
            ),
            Self::GitLab(..) => ("PUT", json!({"state_event":"close"})),
        };
        let path = format!("/issues/{issue}");
        let row: Value = self
            .discussion(issue)?
            .api
            .request(method, &path, Some(&payload))?;
        if row["state"] == "closed" {
            Ok(())
        } else {
            Err(Error::InvalidResponse)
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

fn timestamp(text: &str) -> Option<Timestamp> {
    text.parse().ok()
}

fn instant(row: &Value, key: &str) -> Result<Timestamp, Error> {
    row[key]
        .as_str()
        .and_then(timestamp)
        .ok_or(Error::InvalidResponse)
}

const GITHUB_ISSUE: &str = r#"
query($owner:String!, $repo:String!, $number:Int!) {
  repository(owner:$owner, name:$repo) {
    issueOrPullRequest(number:$number) {
      __typename
      ... on Issue {
        state
        repository { nameWithOwner }
        timelineItems(last:1, itemTypes:[REOPENED_EVENT]) {
          nodes { ... on ReopenedEvent { createdAt } }
        }
      }
    }
  }
}"#;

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
