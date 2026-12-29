use super::*;
use crate::{Token, http::Http};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::VecDeque};

const PROJECT: &str = "https://api.bitbucket.org/2.0/repositories/team/repo";
const SHA: &str = "0123456789012345678901234567890123456789";

struct Exchange(&'static str, &'static str, Option<Value>, u16, Value);
struct Server(RefCell<VecDeque<Exchange>>);

impl Http for Server {
    fn send(
        &self,
        method: &str,
        url: &str,
        token: &Token,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), Error> {
        let Exchange(verb, path, payload, status, response) =
            self.0.borrow_mut().pop_front().expect("unexpected request");
        let expected = if path.starts_with("https://") {
            path.to_owned()
        } else {
            format!("{PROJECT}{path}")
        };
        assert_eq!((method, url), (verb, expected.as_str()));
        assert_eq!(token.secret, "test-token");
        assert_eq!(body, payload.as_ref());
        Ok((status, serde_json::to_vec(&response).unwrap()))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert!(self.0.get_mut().is_empty(), "expected more requests");
        }
    }
}

fn token() -> BitbucketToken {
    BitbucketToken(Token::new("bitbucket.org", "test-token".into()).unwrap())
}

fn server(steps: Vec<Exchange>) -> BitbucketCloud {
    let mut cloud = BitbucketCloud::new(
        Repository::new("bitbucket.org", "team/repo").unwrap(),
        token(),
    )
    .unwrap();
    cloud.api.http = Box::new(Server(RefCell::new(steps.into())));
    cloud
}

fn get(path: &'static str, status: u16, response: Value) -> Exchange {
    Exchange("GET", path, None, status, response)
}

fn pull(state: &str) -> Value {
    json!({"id":7,"title":"Release","description":"Notes","state":state,
        "source":{"branch":{"name":"release/main"},"repository":{"full_name":"team/repo"},"commit":{"hash":SHA}},
        "destination":{"branch":{"name":"main"},"repository":{"full_name":"team/repo"}}})
}

#[test]
fn cloud_repository_and_pull_metadata() {
    for (host, project, valid) in [
        ("bitbucket.org", "team/repo", true),
        ("bitbucket.company.test", "team/repo", false),
        ("bitbucket.org", "group/team/repo", false),
    ] {
        assert_eq!(
            BitbucketCloud::new(Repository::new(host, project).unwrap(), token()).is_ok(),
            valid
        );
    }
    for (remote, state, merged) in [
        ("OPEN", "open", false),
        ("MERGED", "closed", true),
        ("DECLINED", "closed", false),
        ("SUPERSEDED", "closed", false),
    ] {
        let pr = server(vec![get("/pullrequests/7", 200, pull(remote))])
            .pull_request(7)
            .unwrap()
            .unwrap();
        assert_eq!(
            pr,
            PullRequest {
                number: 7,
                title: "Release".into(),
                body: "Notes".into(),
                state: state.into(),
                merged,
                head: "release/main".into(),
                head_oid: ObjectId::new(SHA).unwrap(),
                base: "main".into()
            }
        );
    }
    for status in [403, 404] {
        let result = server(vec![get("/pullrequests/7", status, json!({}))]).pull_request(7);
        match status {
            404 => assert_eq!(result.unwrap(), None),
            _ => assert!(matches!(result, Err(Error::Http(403)))),
        }
    }
}

fn tag_change() -> Change {
    Change::Tag {
        tag: Tag::new("pkg/v1").unwrap(),
        target: ObjectId::new(SHA).unwrap(),
    }
}

#[test]
fn explicit_tag_creation_and_native_release_preflight() {
    let tag = Tag::new("pkg/v1").unwrap();
    let cloud = server(vec![]);
    let caps = cloud.capabilities().unwrap();
    assert!(caps.contains(&Capability::TagCreate));
    assert!(!caps.contains(&Capability::ReleaseLookup));
    assert!(!caps.contains(&Capability::ReleaseCreate));
    assert!(matches!(
        cloud.release_by_tag(&tag),
        Err(Error::Unsupported(Capability::ReleaseLookup))
    ));
    let release = Change::Release {
        tag,
        target: ObjectId::new(SHA).unwrap(),
        name: "1".into(),
        body: String::new(),
    };
    assert!(matches!(
        cloud.apply(&[tag_change(), release]),
        Err(Error::Unsupported(
            Capability::ReleaseLookup | Capability::ReleaseCreate
        ))
    ));

    let matching = json!({"name":"pkg/v1","target":{"hash":SHA}});
    let other =
        json!({"name":"pkg/v1","target":{"hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}});
    for (status, found, result) in [
        (404, json!({}), true),
        (200, matching.clone(), true),
        (200, other, false),
    ] {
        let mut steps = vec![get("/refs/tags/pkg%2Fv1", status, found)];
        if status == 404 {
            steps.push(Exchange(
                "POST",
                "/refs/tags",
                Some(matching.clone()),
                201,
                matching.clone(),
            ));
        }
        let applied = server(steps).apply(&[tag_change()]);
        if result {
            assert_eq!(applied.unwrap(), [Applied::Tag]);
        } else {
            assert!(matches!(applied, Err(Error::ReleaseTargetMismatch { .. })));
        }
    }
}

fn managed_pull() -> Change {
    Change::PullRequest {
        head: crate::Branch::new("release/main").unwrap(),
        base: crate::Branch::new("main").unwrap(),
        title: "Release".into(),
        body: "Notes".into(),
    }
}

const FIRST: &str = "/pullrequests?state=OPEN&pagelen=50";
const NEXT: &str = "/pullrequests?state=OPEN&pagelen=50&page=2";

#[test]
fn managed_pulls_match_open_same_repository_branches_across_pages() {
    for mode in [
        "create",
        "update",
        "unchanged",
        "ambiguous",
        "foreign next",
        "cycle",
    ] {
        let mut fork = pull("OPEN");
        fork["source"]["repository"]["full_name"] = json!("fork/repo");
        let mut other_base = pull("OPEN");
        other_base["destination"]["branch"]["name"] = json!("dev");
        let mut existing = pull("OPEN");
        let values = match mode {
            "create" => vec![],
            "update" => {
                existing["description"] = json!("old");
                vec![existing]
            }
            "ambiguous" => vec![existing.clone(), existing],
            _ => vec![existing],
        };
        let next = match mode {
            "foreign next" => "https://other.example/collect".to_owned(),
            "cycle" => format!("{PROJECT}{FIRST}"),
            _ => format!("{PROJECT}{NEXT}"),
        };
        let mut steps = vec![get(
            FIRST,
            200,
            json!({"values":[fork,other_base,pull("MERGED")],"next":next}),
        )];
        if !matches!(mode, "foreign next" | "cycle") {
            steps.push(get(NEXT, 200, json!({"values":values})));
        }
        match mode {
            "create" => steps.push(Exchange("POST","/pullrequests",Some(json!({"title":"Release","description":"Notes","source":{"branch":{"name":"release/main"}},"destination":{"branch":{"name":"main"}}})),201,pull("OPEN"))),
            "update" => steps.push(Exchange("PUT","/pullrequests/7",Some(json!({"title":"Release","description":"Notes"})),200,pull("OPEN"))),
            _ => {},
        }
        let result = server(steps).apply(&[managed_pull()]);
        if matches!(mode, "ambiguous" | "foreign next" | "cycle") {
            assert!(result.is_err(), "{mode}");
        } else {
            assert!(
                matches!(result.unwrap().as_slice(), [Applied::PullRequest(pr)] if pr.number==7 && pr.body=="Notes"),
                "{mode}"
            );
        }
    }
}

#[test]
fn creates_and_reuses_managed_branches_at_an_exact_commit() {
    let matching = json!({"name":"release/main", "target":{"hash":SHA}});
    for (status, found, created, ok) in [
        (404, json!({}), matching.clone(), true),
        (200, matching.clone(), Value::Null, true),
        (
            404,
            json!({}),
            json!({"name":"release/main","target":{"hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}),
            false,
        ),
        (403, json!({}), Value::Null, false),
    ] {
        let mut steps = vec![get("/refs/branches/release%2Fmain", status, found)];
        if status == 404 {
            steps.push(Exchange(
                "POST",
                "/refs/branches",
                Some(matching.clone()),
                201,
                created,
            ));
        }
        let result = server(steps).apply(&[Change::Branch {
            name: Branch::new("release/main").unwrap(),
            target: ObjectId::new(SHA).unwrap(),
        }]);
        if ok {
            assert_eq!(result.unwrap(), [Applied::Branch]);
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn expands_abbreviated_pull_heads_in_the_source_repository() {
    for (project, hash, resolved, ok) in [
        ("other/fork", "012345678901", Some(SHA), true),
        (
            "other/fork",
            "012345678901",
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            false,
        ),
        ("../fork", "012345678901", None, false),
        ("other/fork", "not-a-hash", None, false),
    ] {
        let mut pr = pull("OPEN");
        pr["source"]["commit"]["hash"] = json!(hash);
        pr["source"]["repository"]["full_name"] = json!(project);
        let mut steps = vec![get("/pullrequests/7", 200, pr)];
        if let Some(full) = resolved {
            steps.push(get(
                "https://api.bitbucket.org/2.0/repositories/other/fork/commit/012345678901",
                200,
                json!({"hash":full}),
            ));
        }
        let result = server(steps).pull_request(7);
        if ok {
            assert_eq!(result.unwrap().unwrap().head_oid.as_str(), SHA);
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn command_permissions_use_the_commenter_effective_repository_access() {
    use crate::ReleasePulls;
    let client = server(vec![
        get(
            "/pullrequests/7/comments?pagelen=50&page=1",
            200,
            json!({"values":[{"id":11,"user":{"uuid":"{abc}"},"content":{"raw":"/bumpthis notes hello"}}]}),
        ),
        get(
            "https://api.bitbucket.org/2.0/workspaces/team/permissions/repositories/repo?q=user.uuid%3D%22%7Babc%7D%22",
            200,
            json!({"values":[{"user":{"uuid":"{abc}"},"permission":"write"}]}),
        ),
        Exchange(
            "POST",
            "/pullrequests/7/comments",
            Some(json!({"content":{"raw":"ack"}})),
            201,
            json!({}),
        ),
    ]);
    let discussion = client.discussion(7).unwrap();
    let comments = discussion.comments().unwrap();
    assert!(discussion.can_write(&comments[0].author).unwrap());
    assert!(discussion.labels().unwrap().is_empty());
    discussion.reply("ack").unwrap();
}

#[test]
fn permission_lookup_explains_bitbucket_restrictions_without_echoing_the_response() {
    use crate::ReleasePulls;
    let url = "https://api.bitbucket.org/2.0/workspaces/team/permissions/repositories/repo?q=user.uuid%3D%22%7Babc%7D%22";
    for status in [403, 503] {
        let client = server(vec![get(
            url,
            status,
            json!({"error":{"message":"private"}}),
        )]);
        let error = client
            .discussion(7)
            .unwrap()
            .can_write("{abc}")
            .unwrap_err();
        if status == 403 {
            let message = error.to_string();
            assert!(message.contains("403") && message.contains("repository admin"));
            assert!(message.contains("access tokens cannot query permissions"));
            for secret in ["private", "test-token", "{abc}", url] {
                assert!(!message.contains(secret));
            }
        } else {
            assert!(matches!(error, Error::Http(503)));
        }
    }
}

#[test]
fn merged_pull_requires_the_integration_commit_from_the_same_project() {
    use crate::ReleasePulls;

    let mut pr = pull("MERGED");
    pr["title"] = json!("chore: release main");
    pr["description"] = json!(crate::MANAGED_MARKER);
    pr["source"]["branch"]["name"] = json!("bumpthis/release/main");
    let base = Branch::new("main").unwrap();
    let lookup = |pr| server(vec![get("/pullrequests/7", 200, pr)]).merged_pull(7, &base);
    assert!(lookup(pr.clone()).is_err());
    pr["merge_commit"] = json!({"hash": "abcdef1"});
    let integrated = "abcdef1234567890123456789012345678901234";
    let cloud = server(vec![
        get("/pullrequests/7", 200, pr.clone()),
        get("/commit/abcdef1", 200, json!({"hash": integrated})),
    ]);
    let merged = cloud.merged_pull(7, &base).unwrap();
    assert_eq!(merged.integrated.as_str(), integrated);
    assert_eq!(merged.head.as_str(), SHA);
    pr["source"]["repository"]["full_name"] = json!("fork/repo");
    assert!(lookup(pr).is_err());
}
