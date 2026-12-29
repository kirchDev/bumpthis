use super::*;
use crate::http::Http;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::VecDeque};

#[test]
fn selects_each_v1_api_on_the_credentials_host() {
    let foreign = GiteaToken(Token::new("other.test", "test-token".into()).unwrap());
    assert!(
        Gitea::new(
            Repository::new("codeberg.org", "org/repo").unwrap(),
            None,
            foreign
        )
        .is_err()
    );
    for (host, base, expected) in [
        (
            "codeberg.org",
            None,
            Some("https://codeberg.org/api/v1/repos/org/repo"),
        ),
        (
            "forgejo.test",
            None,
            Some("https://forgejo.test/api/v1/repos/org/repo"),
        ),
        (
            "gitea.test:8443",
            Some("https://gitea.test:8443/git/api/v1/"),
            Some("https://gitea.test:8443/git/api/v1/repos/org/repo"),
        ),
        ("codeberg.org", Some("https://gitea.test/api/v1"), None),
    ] {
        let token = GiteaToken(Token::new(host, "test-token".into()).unwrap());
        let client = Gitea::new(Repository::new(host, "org/repo").unwrap(), base, token);
        assert_eq!(client.ok().map(|g| g.api.endpoint).as_deref(), expected);
    }
}

struct Exchange(&'static str, &'static str, Option<Value>, u16, Value);
struct Server(RefCell<VecDeque<Exchange>>);
const ENDPOINT: &str = "https://forge.test/prefix/api/v1/repos/org/repo";
const VERSION_URL: &str = "https://forge.test/prefix/api/v1/version";
const SHA: &str = "0123456789012345678901234567890123456789";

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
            format!("{ENDPOINT}{path}")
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

fn server(steps: Vec<Exchange>) -> Gitea {
    let host = "forge.test";
    let token = GiteaToken(Token::new(host, "test-token".into()).unwrap());
    let mut client = Gitea::new(
        Repository::new(host, "org/repo").unwrap(),
        Some("https://forge.test/prefix/api/v1"),
        token,
    )
    .unwrap();
    client.api.http = Box::new(Server(RefCell::new(steps.into())));
    client
}

fn get(path: &'static str, status: u16, data: Value) -> Exchange {
    Exchange("GET", path, None, status, data)
}

fn project() -> Value {
    json!({"archived":false,"mirror":false,"permissions":{"pull":true,"push":true},"has_pull_requests":true,"has_releases":true})
}

#[test]
fn repository_features_and_access_control_each_capability() {
    use Capability::*;
    for (field, value, missing) in [
        (
            "has_pull_requests",
            json!(false),
            vec![PullRequestMetadata, ManagedPullRequest],
        ),
        (
            "has_releases",
            json!(false),
            vec![ReleaseLookup, ReleaseCreate],
        ),
        (
            "archived",
            json!(true),
            vec![ManagedPullRequest, ManagedBranch, ReleaseCreate],
        ),
        (
            "mirror",
            json!(true),
            vec![ManagedPullRequest, ManagedBranch, ReleaseCreate],
        ),
        (
            "permissions",
            json!({"pull":true,"push":false}),
            vec![ManagedPullRequest, ManagedBranch, ReleaseCreate],
        ),
        ("has_releases", json!(true), vec![]),
    ] {
        let mut repo = project();
        repo[field] = value;
        let actual = server(vec![get("", 200, repo)]).capabilities().unwrap();
        for capability in [
            PullRequestMetadata,
            ManagedPullRequest,
            ManagedBranch,
            ReleaseLookup,
            ReleaseCreate,
        ] {
            assert_eq!(
                actual.contains(&capability),
                !missing.contains(&capability),
                "{field} {capability:?}"
            );
        }
    }
}

fn pull(source: &str, title: &str) -> Value {
    json!({"number":17,"title":title,"body":null,"state":"open","merged_at":null,
        "head":{"ref":"rel/main","sha":SHA,"repo":{"full_name":source}},
        "base":{"ref":"main"}})
}

#[test]
fn looks_up_pull_requests_and_reports_missing_or_inaccessible_metadata() {
    for status in [200, 404, 403] {
        let mut data = pull("org/repo", "notes");
        data["merged_at"] = json!("2026-01-02T03:04:05Z");
        data["state"] = json!("closed");
        let result = server(vec![get("/pulls/17", status, data)]).pull_request(17);
        match status {
            200 => {
                let pr = result.unwrap().unwrap();
                assert_eq!(
                    (
                        pr.number,
                        pr.head_oid.as_str(),
                        pr.head.as_str(),
                        pr.base.as_str()
                    ),
                    (17, SHA, "rel/main", "main")
                );
                assert_eq!(
                    (
                        pr.title.as_str(),
                        pr.body.as_str(),
                        pr.state.as_str(),
                        pr.merged
                    ),
                    ("notes", "", "closed", true)
                );
            }
            404 => assert_eq!(result.unwrap(), None),
            _ => assert!(matches!(result, Err(Error::Http(403)))),
        }
    }
}

#[test]
fn reconciles_only_open_same_repository_pulls_across_pages() {
    let desired = pull("org/repo", "release");
    for title in [None, Some("old"), Some("release")] {
        let mut steps = vec![
            get("", 200, project()),
            get(
                "/pulls?state=open&limit=50&page=1",
                200,
                json!([pull("fork/repo", "release")]),
            ),
        ];
        let last = if let Some(title) = title {
            steps.push(get(
                "/pulls?state=open&limit=50&page=2",
                200,
                json!([pull("Org/Repo", title)]),
            ));
            "/pulls?state=open&limit=50&page=3"
        } else {
            "/pulls?state=open&limit=50&page=2"
        };
        steps.push(get(last, 200, json!([])));
        match title {
            None => steps.push(Exchange(
                "POST",
                "/pulls",
                Some(json!({"head":"rel/main","base":"main","title":"release","body":""})),
                201,
                desired.clone(),
            )),
            Some("old") => steps.push(Exchange(
                "PATCH",
                "/pulls/17",
                Some(json!({"title":"release","body":""})),
                200,
                desired.clone(),
            )),
            _ => (),
        }
        let result = server(steps)
            .apply(&[Change::PullRequest {
                head: Branch::new("rel/main").unwrap(),
                base: Branch::new("main").unwrap(),
                title: "release".into(),
                body: String::new(),
            }])
            .unwrap();
        assert!(
            matches!(&result[..], [Applied::PullRequest(pr)] if pr.title == "release" && pr.number == 17)
        );
    }
}

fn release_change() -> Change {
    Change::Release {
        tag: Tag::new("pkg/v1").unwrap(),
        target: ObjectId::new(SHA).unwrap(),
        name: "Version 1".into(),
        body: "notes".into(),
    }
}

#[test]
fn creates_or_reuses_releases_only_at_the_requested_commit() {
    let tag_path = "/tags/pkg%2Fv1";
    let release_path = "/releases/tags/pkg%2Fv1";
    let release = json!({"id":81,"tag_name":"pkg/v1","name":"Version 1","body":"notes"});
    let other = "1111111111111111111111111111111111111111";
    for (exists, before, after, ok) in [
        (false, None, SHA, true),
        (true, Some(SHA), SHA, true),
        (true, Some(other), other, false),
        (false, Some(other), other, false),
        (false, None, other, false),
    ] {
        let mut steps = vec![
            get("", 200, project()),
            get(
                release_path,
                if exists { 200 } else { 404 },
                release.clone(),
            ),
            get(
                tag_path,
                if before.is_some() { 200 } else { 404 },
                json!({"name":"pkg/v1","commit":{"sha":before}}),
            ),
        ];
        if !exists && before != Some(other) {
            let payload = json!({
                "tag_name": "pkg/v1", "target_commitish": SHA, "name": "Version 1", "body": "notes"
            });
            steps.push(Exchange(
                "POST",
                "/releases",
                Some(payload),
                201,
                release.clone(),
            ));
            steps.push(get(
                tag_path,
                200,
                json!({"name":"pkg/v1","commit":{"sha":after}}),
            ));
        }
        let result = server(steps).apply(&[release_change()]);
        if ok {
            assert_eq!(
                result.unwrap(),
                [Applied::Release(Release {
                    notes_url: None,
                    id: Some(81),
                    tag: Tag::new("pkg/v1").unwrap(),
                    name: "Version 1".into(),
                    body: "notes".into(),
                })]
            );
        } else {
            assert!(
                matches!(result,Err(Error::ReleaseTargetMismatch { actual, .. }) if actual.as_str() == other)
            );
        }
    }
}

#[test]
fn checks_the_whole_batch_before_a_write() {
    let mut repo = project();
    repo["has_releases"] = json!(false);
    let result = server(vec![get("", 200, repo)]).apply(&[
        Change::Branch {
            name: Branch::new("release").unwrap(),
            target: ObjectId::new(SHA).unwrap(),
        },
        release_change(),
    ]);
    assert!(matches!(
        result,
        Err(Error::Unsupported(Capability::ReleaseLookup))
    ));
}

#[test]
fn creates_a_branch_at_a_commit_or_keeps_the_existing_target() {
    let path = "/branches/rel%2Fmain";
    let branch = json!({"name":"rel/main","commit":{"id":SHA}});
    for exists in [true, false] {
        let mut steps = vec![
            get("", 200, project()),
            get(path, if exists { 200 } else { 404 }, branch.clone()),
        ];
        if !exists {
            steps.push(Exchange(
                "POST",
                "/branches",
                Some(json!({"new_branch_name":"rel/main","old_ref_name":SHA})),
                201,
                branch.clone(),
            ));
        }
        let result = server(steps)
            .apply(&[Change::Branch {
                name: Branch::new("rel/main").unwrap(),
                target: ObjectId::new(SHA).unwrap(),
            }])
            .unwrap();
        assert_eq!(result, [Applied::Branch]);
    }
}

#[test]
fn rejects_branch_pushes_to_another_host_or_project() {
    for url in [
        "https://untrusted.test/org/repo.git",
        "https://forge.test/prefix/other/repo.git",
    ] {
        let mut repo = project();
        repo["clone_url"] = json!(url);
        let result = server(vec![
            get("", 200, repo),
            get(
                "/branches/main",
                200,
                json!({"name":"main","commit":{"id":"1111111111111111111111111111111111111111"}}),
            ),
        ])
        .apply(&[Change::Branch {
            name: Branch::new("main").unwrap(),
            target: ObjectId::new(SHA).unwrap(),
        }]);
        assert!(result.is_err());
    }
}

#[test]
fn publishes_the_annotated_tag_before_the_gitea_release() {
    use crate::ReleasePulls;
    let tag = Tag::new("lib-v1.2.0").unwrap();
    let target = ObjectId::new(SHA).unwrap();
    let record = json!({"id":12,"tag_name":tag.as_str(),"name":tag.as_str(),"body":"saved notes"});
    let found = json!({"name":tag.as_str(),"commit":{"sha":SHA}});
    let forge = server(vec![
        get("", 200, project()),
        get("/releases/tags/lib-v1.2.0", 404, json!({})),
        get("/tags/lib-v1.2.0", 404, json!({})),
        Exchange(
            "POST",
            "/tags",
            Some(json!({"tag_name":tag.as_str(),"target":SHA,"message":tag.as_str()})),
            201,
            found.clone(),
        ),
        get("/tags/lib-v1.2.0", 200, found.clone()),
        Exchange(
            "POST",
            "/releases",
            Some(
                json!({"tag_name":tag.as_str(),"name":tag.as_str(),"body":"saved notes","target_commitish":SHA}),
            ),
            201,
            record.clone(),
        ),
        get("/releases/tags/lib-v1.2.0", 200, record),
        get("/tags/lib-v1.2.0", 200, found),
    ]);
    forge.publish_release(&tag, &target, "saved notes").unwrap();
}

#[test]
fn only_supported_gitea_releases_set_latest() {
    use crate::{ReleaseText, publication::Publisher};
    let tag = Tag::new("v1.0.0").unwrap();
    let target = ObjectId::new(SHA).unwrap();
    let record = json!({"id":12,"tag_name":tag.as_str(),"name":"v1","body":"notes"});
    for (status, version, latest, prerelease, expected) in [
        (200, "29.0.0", true, false, Some("true")),
        (200, "29.0.1", false, false, Some("false")),
        (200, "30.0.0", true, true, Some("false")),
        (200, "28.0.0", true, false, None),
        (200, "1.26.0", false, false, None),
        (200, "17.0.5+gitea-1.22.0", true, false, None),
        (200, "30.0.0+gitea-1.22.0", true, false, None),
        (200, "29.0.0-rc.1", true, false, None),
        (200, "29.invalid", true, false, None),
        (404, "29.0.0", true, false, None),
        (503, "29.0.0", false, false, None),
    ] {
        let mut payload = json!({
            "tag_name": tag.as_str(), "target_commitish": SHA, "name": "v1", "body": "notes"
        });
        if prerelease {
            payload["prerelease"] = json!(true);
        }
        if let Some(value) = expected {
            payload["make_latest"] = json!(value);
        }
        let forge = server(vec![
            get(VERSION_URL, status, json!({"version":version})),
            Exchange("POST", "/releases", Some(payload), 201, record.clone()),
        ]);
        let text = ReleaseText {
            title: "v1",
            body: "notes",
            latest: Some(latest),
        };
        forge
            .create_release(&tag, &target, text, prerelease)
            .unwrap();
        // All components use the same decision, even if the lookup failed.
        assert_eq!(forge.make_latest(Some(true), false), expected.map(|_| true));
    }
}

#[test]
fn latest_is_applied_only_when_publishing_a_draft() {
    use crate::ReleasePulls;
    let tag = Tag::new("v1.0.0").unwrap();
    let target = ObjectId::new(SHA).unwrap();
    for (keep, latest, prerelease, version, expected) in [
        (true, Some(true), false, None, None),
        (false, None, false, None, None),
        (false, Some(true), false, Some("29.0.0"), Some("true")),
        (false, Some(true), true, Some("29.0.0"), Some("false")),
        (false, Some(false), false, Some("29.0.0"), Some("false")),
        (false, Some(true), false, Some("28.0.0"), None),
    ] {
        let draft = json!({
            "id":12, "tag_name":tag.as_str(), "target_commitish":SHA, "name":"v1", "body":"notes",
            "draft":true, "prerelease":prerelease
        });
        let mut steps = vec![
            get(
                "/tags/v1.0.0",
                200,
                json!({"name":tag.as_str(),"commit":{"sha":SHA}}),
            ),
            get("/releases/12", 200, draft.clone()),
        ];
        if let Some(version) = version {
            steps.push(get(VERSION_URL, 200, json!({"version":version})));
        }
        if !keep {
            let mut payload = json!({"draft":false});
            if let Some(value) = expected {
                payload["make_latest"] = json!(value);
            }
            let mut published = draft.clone();
            published["draft"] = json!(false);
            steps.push(Exchange(
                "PATCH",
                "/releases/12",
                Some(payload),
                200,
                published.clone(),
            ));
            steps.push(get("/releases/12", 200, published));
        }
        let forge = server(steps);
        let release = serde_json::from_value(draft).unwrap();
        let result = forge
            .drafts()
            .unwrap()
            .finish_with_visibility(&release, &tag, &target, keep, latest)
            .unwrap();
        assert_eq!(result.draft, keep);
    }
}

#[test]
fn forgejo_and_gitea_use_repository_collaborator_permissions_for_commands() {
    use crate::ReleasePulls;
    let client = server(vec![
        get(
            "/issues/7/comments?limit=50&page=1",
            200,
            json!([{"id":11,"user":{"login":"maintainer"},"body":"/bumpthis notes hello"}]),
        ),
        get("/issues/7/comments?limit=50&page=2", 200, json!([])),
        get(
            "/collaborators/maintainer/permission",
            200,
            json!({"permission":"write"}),
        ),
        get("/issues/7", 200, json!({"labels":[{"name":"release: rc"}]})),
        Exchange(
            "POST",
            "/issues/7/comments",
            Some(json!({"body":"ack"})),
            201,
            json!({}),
        ),
    ]);
    let discussion = client.discussion(7).unwrap();
    let comments = discussion.comments().unwrap();
    assert!(discussion.can_write(&comments[0].author).unwrap());
    assert_eq!(discussion.labels().unwrap(), ["release: rc"]);
    discussion.reply("ack").unwrap();
}
