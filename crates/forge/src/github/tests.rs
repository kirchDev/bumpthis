use super::*;
use crate::Repository;
use crate::http::Http;

#[test]
fn binds_the_preferred_token_to_one_https_api_origin() {
    for (primary, fallback, expected) in [
        (Some("one"), Some("two"), Some("one")),
        (Some(""), Some("two"), Some("two")),
        (None, None, None),
    ] {
        let token = Token::from_lookup("github.com", |key| {
            if key == "GITHUB_TOKEN" {
                primary
            } else {
                fallback
            }
            .map(str::to_owned)
        });
        assert_eq!(token.ok().map(|t| t.secret).as_deref(), expected);
    }
    for (host, credential_host, base, expected) in [
        (
            "github.com",
            "github.com",
            None,
            Some("https://api.github.com/repos/org/repo"),
        ),
        (
            "ghe.test:8443",
            "ghe.test:8443",
            Some("https://ghe.test:8443/custom/api/v3/"),
            Some("https://ghe.test:8443/custom/api/v3/repos/org/repo"),
        ),
        (
            "acme.ghe.com",
            "acme.ghe.com",
            None,
            Some("https://api.acme.ghe.com/repos/org/repo"),
        ),
        (
            "acme.ghe.com",
            "acme.ghe.com",
            Some("https://api.other.ghe.com"),
            None,
        ),
        ("ghe.test", "github.com", None, None),
        (
            "ghe.test",
            "ghe.test",
            Some("https://ghe.test@other.test/api"),
            None,
        ),
        (
            "ghe.test",
            "ghe.test",
            Some("https://ghe.test:9443/api"),
            None,
        ),
        ("ghe.test", "ghe.test", Some("http://ghe.test/api"), None),
    ] {
        let repo = Repository::new(host, "Org/Repo").unwrap();
        let token = Token::from_lookup(credential_host, |_| Some("secret".into())).unwrap();
        assert_eq!(
            GitHub::new(repo, base, token)
                .ok()
                .map(|g| g.api.endpoint)
                .as_deref(),
            expected
        );
    }
}

use crate::Forge;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::VecDeque;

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
        assert_eq!(method, verb);
        assert_eq!(token.secret.trim_start_matches("ghs_"), "test-token");
        if path == "/graphql" {
            assert_eq!(url, "https://api.github.com/graphql");
            let body = body.unwrap();
            assert_eq!(body["variables"], payload.unwrap());
            assert!(
                body["query"]
                    .as_str()
                    .unwrap()
                    .contains("mergeCommit { oid }")
            );
        } else {
            assert_eq!(url, format!("https://api.github.com/repos/org/repo{path}"));
            assert_eq!(body, payload.as_ref());
        }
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

fn server(exchanges: Vec<Exchange>) -> GitHub {
    let token = Token::from_lookup("github.com", |_| Some("test-token".into())).unwrap();
    let mut hub = GitHub::new(
        Repository::new("github.com", "org/repo").unwrap(),
        None,
        token,
    )
    .unwrap();
    hub.api.http = Box::new(Server(RefCell::new(exchanges.into())));
    hub
}

const SHA: &str = "abcdefabcdefabcdefabcdefabcdefabcdefabcd";
fn pull_json() -> Value {
    json!({"number": 17, "title":"release", "body":null, "state":"open", "merged_at":null,
           "head":{"ref":"release/main", "sha":SHA.to_uppercase()}, "base":{"ref":"main"}})
}

#[test]
fn a_cloud_upload_url_cannot_switch_tenants() {
    let host = "acme.ghe.com";
    let repo = Repository::new(host, "org/repo").unwrap();
    let token = Token::new(host, "test-token".into()).unwrap();
    let mut hub = GitHub::new(repo, None, token).unwrap();
    hub.api.http = Box::new(Server(RefCell::default()));
    let release = serde_json::from_value(json!({
        "id": 3, "draft": true, "prerelease": false, "name": "v1", "tag_name": "v1",
        "target_commitish": SHA,
        "upload_url": "https://uploads.other.ghe.com/repos/org/repo/releases/3/assets{?name,label}"
    }))
    .unwrap();
    let result = hub
        .drafts()
        .unwrap()
        .upload(&release, "asset", std::path::Path::new("unused"));
    assert!(matches!(result, Err(Error::Invalid(_))));
}

#[test]
fn release_requires_the_actual_merge_commit_of_the_requested_pull() {
    let head = "1".repeat(40);
    let pr = json!({"number":17, "title":"chore: release main", "body":crate::MANAGED_MARKER,
        "state":"closed", "merged_at":"2026-03-10T00:00:00Z",
        "head":{"ref":"bumpthis/release/main","sha":head,"repo":{"full_name":"org/repo"}},
        "base":{"ref":"main","repo":{"full_name":"org/repo"}}});
    for mode in [
        "merged",
        "legacy",
        "wrong number",
        "unmerged",
        "missing",
        "invalid",
        "partial",
    ] {
        let mut rest = pr.clone();
        let mut response = json!({"data":{"repository":{"pullRequest":{
            "number":17, "merged":true, "mergeCommit":{"oid":SHA}
        }}}});
        let pull = &mut response["data"]["repository"]["pullRequest"];
        match mode {
            "legacy" => rest["merge_commit_sha"] = json!(SHA),
            "wrong number" => pull["number"] = json!(33),
            "unmerged" => pull["merged"] = json!(false),
            "missing" => pull["mergeCommit"] = Value::Null,
            "invalid" => pull["mergeCommit"]["oid"] = json!("abc"),
            "partial" => response["errors"] = json!([{}]),
            _ => {}
        }
        let mut steps = vec![Exchange("GET", "/pulls/17", None, 200, rest)];
        if mode != "legacy" {
            steps.push(Exchange(
                "POST",
                "/graphql",
                Some(json!({"owner":"org","repo":"repo","number":17})),
                200,
                response,
            ));
        }
        let merged = server(steps).merged_pull(17, &Branch::new("main").unwrap());
        if matches!(mode, "merged" | "legacy") {
            let merged = merged.unwrap();
            assert_eq!(merged.head.as_str(), head);
            assert_eq!(merged.integrated.as_str(), SHA);
        } else {
            assert!(merged.is_err(), "{mode}");
        }
    }
}

#[test]
fn reads_pull_metadata_and_distinguishes_absence_from_failure() {
    for (status, data, expected) in [
        (200, pull_json(), "found"),
        (404, json!({}), "missing"),
        (401, json!({}), "error"),
        (200, json!({"number":17}), "error"),
    ] {
        let hub = server(vec![Exchange("GET", "/pulls/17", None, status, data)]);
        let result = hub.pull_request(17);
        match expected {
            "found" => {
                let pull = result.unwrap().unwrap();
                assert_eq!(
                    (
                        pull.number,
                        pull.head.as_str(),
                        pull.base.as_str(),
                        pull.head_oid.as_str()
                    ),
                    (17, "release/main", "main", SHA)
                );
                assert_eq!(
                    (
                        pull.title.as_str(),
                        pull.body.as_str(),
                        pull.state.as_str(),
                        pull.merged
                    ),
                    ("release", "", "open", false)
                );
            }
            "missing" => assert!(result.unwrap().is_none()),
            _ => assert!(result.is_err()),
        }
    }
}

use crate::{Applied, Branch, Capability, Change};

fn permissions(write: bool) -> Exchange {
    Exchange(
        "GET",
        "",
        None,
        200,
        json!({"archived":false,"disabled":false,"permissions":{"push":write}}),
    )
}

#[test]
fn creates_fast_forwards_or_retains_a_managed_branch_after_preflight() {
    let get = "/git/ref/heads/release/main";
    let update = "/git/refs/heads/release/main";
    for (status, current) in [
        (404, ""),
        (200, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        (200, SHA),
    ] {
        let mut steps = vec![
            permissions(true),
            Exchange("GET", get, None, status, json!({"object":{"sha":current}})),
        ];
        if status == 404 {
            steps.push(Exchange(
                "POST",
                "/git/refs",
                Some(json!({"ref":"refs/heads/release/main","sha":SHA})),
                201,
                json!({}),
            ));
        } else if current != SHA {
            steps.push(Exchange(
                "PATCH",
                update,
                Some(json!({"sha":SHA,"force":false})),
                200,
                json!({}),
            ));
        }
        let hub = server(steps);
        let change = Change::Branch {
            name: Branch::new("refs/heads/release/main").unwrap(),
            target: ObjectId::new(SHA).unwrap(),
        };
        assert_eq!(hub.apply(&[change]).unwrap(), vec![Applied::Branch]);
    }
}

#[test]
fn omitted_permissions_leave_write_authorization_to_github() {
    let change = Change::Branch {
        name: Branch::new("managed").unwrap(),
        target: ObjectId::new(SHA).unwrap(),
    };
    for status in [201, 403] {
        let hub = server(vec![
            Exchange("GET", "", None, 200, json!({})),
            Exchange("GET", "/git/ref/heads/managed", None, 404, json!({})),
            Exchange(
                "POST",
                "/git/refs",
                Some(json!({"ref":"refs/heads/managed","sha":SHA})),
                status,
                json!({}),
            ),
        ]);
        let result = hub.apply(std::slice::from_ref(&change));
        if status == 201 {
            assert_eq!(result.unwrap(), vec![Applied::Branch]);
        } else {
            assert!(matches!(result, Err(Error::Http(403))));
        }
    }
}

#[test]
fn installation_tokens_ignore_the_user_role_but_not_an_archived_repository() {
    for (archived, writable) in [(false, true), (true, false)] {
        let mut hub = server(vec![Exchange(
            "GET",
            "",
            None,
            200,
            json!({"archived":archived,"permissions":{"pull":false,"push":false}}),
        )]);
        hub.api.token.secret = "ghs_test-token".into();
        let available = hub.capabilities().unwrap();
        for capability in [
            Capability::ManagedBranch,
            Capability::ManagedPullRequest,
            Capability::ReleaseCreate,
        ] {
            assert_eq!(available.contains(&capability), writable);
        }
    }
}

#[test]
fn checks_all_required_capabilities_before_mutating() {
    let change = Change::Branch {
        name: Branch::new("managed").unwrap(),
        target: ObjectId::new(SHA).unwrap(),
    };
    for data in [
        json!({"permissions":{"push":false}}),
        json!({"archived":true,"permissions":{"push":true}}),
        json!({"disabled":true}),
    ] {
        let hub = server(vec![Exchange("GET", "", None, 200, data)]);
        assert!(matches!(
            hub.apply(std::slice::from_ref(&change)),
            Err(Error::Unsupported(Capability::ManagedBranch))
        ));
    }
}

fn managed_pull() -> Change {
    Change::PullRequest {
        head: Branch::new("release/main").unwrap(),
        base: Branch::new("main").unwrap(),
        title: "release".into(),
        body: "notes".into(),
    }
}

#[test]
fn opens_or_updates_only_the_managed_head_and_base_in_this_repository() {
    let list = "/pulls?state=open&head=org%3Arelease%2Fmain&base=main";
    for mode in ["new", "update", "unchanged", "fork"] {
        let mut existing = pull_json();
        existing["head"]["repo"] =
            json!({"full_name":if mode == "fork" {"Org/Other"} else {"Org/Repo"}});
        if mode == "unchanged" {
            existing["body"] = json!("notes");
        }
        let matches = if mode == "new" {
            json!([])
        } else {
            json!([existing])
        };
        let mut steps = vec![permissions(true), Exchange("GET", list, None, 200, matches)];
        match mode {
            "new" | "fork" => steps.push(Exchange(
                "POST",
                "/pulls",
                Some(json!({"head":"release/main","base":"main","title":"release","body":"notes"})),
                201,
                pull_json(),
            )),
            "update" => steps.push(Exchange(
                "PATCH",
                "/pulls/17",
                Some(json!({"title":"release","body":"notes"})),
                200,
                pull_json(),
            )),
            _ => {}
        }
        let result = server(steps).apply(&[managed_pull()]).unwrap();
        assert!(matches!(result.as_slice(), [Applied::PullRequest(pr)] if pr.number == 17));
    }
}

#[test]
fn a_missing_later_capability_stops_the_first_write() {
    let hub = server(vec![Exchange(
        "GET",
        "",
        None,
        200,
        json!({"has_pull_requests":false,"permissions":{"push":true}}),
    )]);
    let changes = [
        Change::Branch {
            name: Branch::new("release/main").unwrap(),
            target: ObjectId::new(SHA).unwrap(),
        },
        managed_pull(),
    ];
    assert!(matches!(
        hub.apply(&changes),
        Err(Error::Unsupported(Capability::ManagedPullRequest))
    ));
}

use crate::Tag;

fn tag_ref(kind: &str, sha: &str) -> Exchange {
    Exchange(
        "GET",
        "/git/ref/tags/Tools/v1.0%2Bbuild",
        None,
        200,
        json!({"object":{"type":kind,"sha":sha}}),
    )
}

#[test]
fn waits_for_the_annotated_tag_before_staging_a_github_draft() {
    use crate::{PublicationMode, ReleasePulls, ReleaseText};

    let tag = Tag::new("Tools/v1.0+build").unwrap();
    let target = ObjectId::new(SHA).unwrap();
    let object = "2222222222222222222222222222222222222222";
    let missing_tag = || {
        Exchange(
            "GET",
            "/git/ref/tags/Tools/v1.0%2Bbuild",
            None,
            404,
            json!({}),
        )
    };
    let release_list = || Exchange("GET", "/releases?per_page=100&page=1", None, 200, json!([]));
    let draft = json!({"tag_name":tag.as_str(),"target_commitish":SHA,"name":"Tools","body":"notes","prerelease":false,"draft":true});
    let mut created = draft.clone();
    created["id"] = json!(42);
    let hub = server(vec![
        permissions(true),
        release_list(),
        missing_tag(),
        Exchange(
            "POST",
            "/git/tags",
            Some(json!({"tag":tag.as_str(),"message":tag.as_str(),"object":SHA,"type":"commit"})),
            201,
            json!({"sha":object}),
        ),
        Exchange(
            "POST",
            "/git/refs",
            Some(json!({"ref":"refs/tags/Tools/v1.0+build","sha":object})),
            201,
            json!({}),
        ),
        missing_tag(),
        // The ref can appear before the tag object it points to.
        tag_ref("tag", object),
        Exchange(
            "GET",
            "/git/tags/2222222222222222222222222222222222222222",
            None,
            404,
            json!({}),
        ),
        tag_ref("tag", object),
        Exchange(
            "GET",
            "/git/tags/2222222222222222222222222222222222222222",
            None,
            200,
            json!({"object":{"type":"commit","sha":SHA}}),
        ),
        Exchange("POST", "/releases", Some(draft), 201, created),
        release_list(),
    ]);
    let text = ReleaseText {
        title: "Tools",
        body: "notes",
        latest: None,
    };
    let release = hub
        .drafts()
        .unwrap()
        .stage(&tag, &target, text, false, PublicationMode::Publish)
        .unwrap();
    assert!(release.draft);
}

#[test]
fn rejects_a_release_on_another_commit_even_when_only_the_tag_exists() {
    const OTHER: &str = "1111111111111111111111111111111111111111";
    const TAG_OBJECT: &str = "2222222222222222222222222222222222222222";
    for (release_status, annotated) in [(200, false), (404, true)] {
        let tag = Tag::new("Tools/v1.0+build").unwrap();
        let mut steps = vec![
            permissions(true),
            Exchange(
                "GET",
                "/releases/tags/Tools%2Fv1.0%2Bbuild",
                None,
                release_status,
                json!({"id":42,"tag_name":tag.as_str()}),
            ),
        ];
        if annotated {
            steps.push(tag_ref("tag", TAG_OBJECT));
            steps.push(Exchange(
                "GET",
                "/git/tags/2222222222222222222222222222222222222222",
                None,
                200,
                json!({"object":{"type":"commit","sha":OTHER}}),
            ));
        } else {
            steps.push(tag_ref("commit", OTHER));
        }
        let result = server(steps).apply(&[Change::Release {
            tag,
            target: ObjectId::new(SHA).unwrap(),
            name: "Tools".into(),
            body: "notes".into(),
        }]);
        assert!(
            matches!(result, Err(Error::ReleaseTargetMismatch { tag, expected, actual })
            if tag.as_str() == "Tools/v1.0+build" && expected.as_str() == SHA && actual.as_str() == OTHER)
        );
    }
}

#[test]
fn looks_up_or_creates_a_release_once_by_its_case_sensitive_tag() {
    for mode in ["exists", "missing", "racing tag", "forbidden", "wrong tag"] {
        let tag = Tag::new("refs/tags/Tools/v1.0+build").unwrap();
        let data = json!({"id":42,"tag_name":"Tools/v1.0+build","name":"Tools","body":"notes"});
        let (status, response) = match mode {
            "exists" => (200, data.clone()),
            "missing" | "racing tag" => (404, json!({})),
            "wrong tag" => (
                200,
                json!({"id":42,"tag_name":"other","name":null,"body":null}),
            ),
            _ => (403, json!({})),
        };
        let mut steps = vec![
            permissions(true),
            Exchange(
                "GET",
                "/releases/tags/Tools%2Fv1.0%2Bbuild",
                None,
                status,
                response,
            ),
        ];
        if mode == "exists" {
            steps.push(tag_ref("commit", SHA));
        } else if matches!(mode, "missing" | "racing tag") {
            steps.push(Exchange(
                "GET",
                "/git/ref/tags/Tools/v1.0%2Bbuild",
                None,
                404,
                json!({}),
            ));
            steps.push(Exchange(
                "POST",
                "/releases",
                Some(json!({"tag_name":tag.as_str(),"target_commitish":SHA,"name":"Tools","body":"notes"})),
                201,
                data,
            ));
            let actual = if mode == "racing tag" {
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            } else {
                SHA
            };
            steps.push(tag_ref("commit", actual));
        }
        let result = server(steps).apply(&[Change::Release {
            tag: tag.clone(),
            target: ObjectId::new(SHA).unwrap(),
            name: "Tools".into(),
            body: "notes".into(),
        }]);
        if matches!(mode, "exists" | "missing") {
            assert!(
                matches!(result.unwrap().as_slice(), [Applied::Release(r)] if r.id == Some(42) && r.tag == tag)
            );
        } else if mode == "racing tag" {
            assert!(matches!(result, Err(Error::ReleaseTargetMismatch { .. })));
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn validates_ref_names_and_normalizes_complete_object_ids() {
    for value in [
        "",
        "refs/heads/main",
        "foo..bar",
        ".hidden",
        "foo.lock",
        "ok/../bad",
        "v1\n",
        "a@{b",
        "tag/",
    ] {
        assert!(Tag::new(value).is_err(), "{value:?}");
    }
    for value in ["g".repeat(40), "abc123".into()] {
        assert!(ObjectId::new(&value).is_err());
    }
    assert_eq!(
        ObjectId::new(&"F".repeat(64)).unwrap().as_str(),
        "f".repeat(64)
    );
}

#[test]
fn preview_updates_only_the_app_check_for_this_pr_and_head() {
    let pr = json!({"number":43,"state":"open","title":"fix: search","changed_files":1,
        "base":{"sha":"a".repeat(40),"ref":"dev"},"head":{"sha":SHA,"ref":"topic"}});
    let expected = serde_json::from_value(pr.clone()).unwrap();
    let current = || Exchange("GET", "/pulls/43", None, 200, pr.clone());
    let name = "bumpthis / PR title";
    let external = "bumpthis:pr-preview:43";
    let app: AppIdentity = "42+release-app".parse().unwrap();
    let candidates = || {
        Exchange(
            "GET",
            "/commits/abcdefabcdefabcdefabcdefabcdefabcdefabcd/check-runs?check_name=bumpthis%20%2F%20PR%20title&filter=all&per_page=100&page=1",
            None,
            200,
            json!({"check_runs": [
                {"id":9,"name":name,"head_sha":SHA,"external_id":external,"app":{"slug":"github-actions"}},
                {"id":10,"name":name,"head_sha":SHA,"external_id":"bumpthis:pr-preview:99","app":{"slug":"release-app"}},
                {"id":11,"name":name,"head_sha":SHA,"external_id":external,"app":{"slug":"release-app"}},
            ]}),
        )
    };
    let payload = json!({"name":name,"external_id":external,"status":"completed","conclusion":"failure",
        "output":{"title":"Invalid PR title","summary":"summary"}});
    for code in [200, 403] {
        let github = server(vec![
            current(),
            candidates(),
            current(),
            Exchange(
                "PATCH",
                "/check-runs/11",
                Some(payload.clone()),
                code,
                json!({}),
            ),
        ]);
        let result = github.publish_preview(
            &expected,
            "summary",
            "failure",
            "Invalid PR title",
            &app,
            false,
        );
        if code == 403 {
            assert!(result.unwrap_err().to_string().contains("checks: write"));
        } else {
            assert_eq!(result.unwrap(), "delivered");
        }
    }
    for field in [
        "/base/ref",
        "/base/sha",
        "/head/sha",
        "/head/ref",
        "/state",
        "/title",
    ] {
        let mut changed = pr.clone();
        *changed.pointer_mut(field).unwrap() = json!("changed");
        let stale = Exchange("GET", "/pulls/43", None, 200, changed);
        let github = server(vec![current(), candidates(), stale]);
        assert_eq!(
            github
                .publish_preview(
                    &expected,
                    "summary",
                    "failure",
                    "Invalid PR title",
                    &app,
                    true
                )
                .unwrap(),
            "stale"
        );
    }
}

const FIRST: &str = "/commits/abcdefabcdefabcdefabcdefabcdefabcdefabcd/pulls?per_page=100&page=1";
const NEXT: &str = "/commits/abcdefabcdefabcdefabcdefabcdefabcdefabcd/pulls?per_page=100&page=2";

fn association(number: u64) -> Value {
    json!({"number":number,"title":"chore: release main", "merged_at":"2026-03-10T00:00:00Z",
        "head":{"ref":"bumpthis/release/main","repo":{"full_name":"Org/Repo"}},
        "base":{"ref":"main","repo":{"full_name":"org/repo"}}})
}

fn full_page() -> Vec<Value> {
    (100..200)
        .map(|number| {
            let mut row = association(number);
            row["merged_at"] = Value::Null;
            row
        })
        .collect()
}

fn managed(steps: Vec<Exchange>) -> Result<Option<CommitPull>, Error> {
    server(steps).managed_release_pull(&ObjectId::new(SHA).unwrap(), &Branch::new("main").unwrap())
}

#[test]
fn a_full_page_needs_a_final_page_before_identifying_the_merge() {
    let mut rows = full_page();
    rows[0] = association(17);
    let first = || Exchange("GET", FIRST, None, 200, json!(rows));
    let commit = ObjectId::new(SHA).unwrap();
    assert!(
        server(vec![first()])
            .merged_pull_details(&commit)
            .unwrap()
            .is_none()
    );
    assert!(
        server(vec![first()])
            .release_comments()
            .unwrap()
            .pull(&commit, &[])
            .unwrap()
            .is_none()
    );

    let merge = "1".repeat(40);
    let found = managed(vec![
        first(),
        Exchange("GET", NEXT, None, 200, json!([])),
        Exchange(
            "POST",
            "/graphql",
            Some(json!({"owner":"org","repo":"repo","number":17})),
            200,
            json!({"data":{"repository":{"pullRequest":{
                "number":17,"merged":true,"mergeCommit":{"oid":merge}
            }}}}),
        ),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(found.number, 17);
    assert_eq!(found.merge_commit_sha.as_deref(), Some(merge.as_str()));
}

#[test]
fn managed_associations_must_be_unique_across_all_pages() {
    for (a, b) in [(17, 18), (18, 17)] {
        let mut rows = full_page();
        rows[0] = association(a);
        let result = managed(vec![
            Exchange("GET", FIRST, None, 200, Value::Array(rows)),
            Exchange("GET", NEXT, None, 200, json!([association(b)])),
        ]);
        assert!(matches!(
            result,
            Err(Error::Invalid("Ambiguous managed pull request"))
        ));
    }
}

#[test]
fn incomplete_pages_cannot_establish_presence_or_absence() {
    for (status, response) in [
        (503, json!({})),
        (206, json!([])),
        (200, json!([{}])),
        (200, json!(full_page())),
        (200, json!(vec![association(17); 101])),
    ] {
        for candidate in [false, true] {
            let mut rows = full_page();
            if candidate {
                rows[0] = association(17);
            }
            assert!(
                managed(vec![
                    Exchange("GET", FIRST, None, 200, Value::Array(rows)),
                    Exchange("GET", NEXT, None, status, response.clone()),
                ])
                .is_err()
            );
        }
    }
}

#[test]
fn only_merged_local_release_branches_for_this_target_match() {
    let rows = [
        ("/head/repo/full_name", json!("fork/repo")),
        ("/base/repo/full_name", json!("org/elsewhere")),
        ("/head/ref", json!("dev")),
        ("/base/ref", json!("dev")),
        ("/merged_at", Value::Null),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (path, value))| {
        let mut row = association(index as u64 + 1);
        *row.pointer_mut(path).unwrap() = value;
        row
    })
    .collect();
    assert!(
        managed(vec![Exchange("GET", FIRST, None, 200, Value::Array(rows))])
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_managed_association_requires_branch_identity_and_a_valid_merge_oid() {
    let lookup = |row| managed(vec![Exchange("GET", FIRST, None, 200, json!([row]))]);
    for field in ["merged_at", "head", "base"] {
        let mut row = association(17);
        row.as_object_mut().unwrap().remove(field);
        assert!(lookup(row).is_err(), "{field}");
    }
    for (path, value) in [
        ("/number", json!(0)),
        ("/head/ref", Value::Null),
        ("/head/repo", Value::Null),
        ("/head/repo/full_name", json!("")),
        ("/base/ref", Value::Null),
        ("/merged_at", json!("")),
    ] {
        let mut row = association(17);
        *row.pointer_mut(path).unwrap() = value;
        assert!(lookup(row).is_err(), "{path}");
    }
    let mut row = association(17);
    row["merge_commit_sha"] = json!("invalid");
    assert!(lookup(row.clone()).is_err());
    row["merge_commit_sha"] = json!(SHA);
    assert_eq!(
        lookup(row).unwrap().unwrap().merge_commit_sha.as_deref(),
        Some(SHA)
    );
    assert!(
        managed(vec![
            Exchange("GET", FIRST, None, 200, json!([association(17)])),
            Exchange(
                "POST",
                "/graphql",
                Some(json!({"owner":"org","repo":"repo","number":17})),
                200,
                json!({"data":{"repository":{"pullRequest":{
                    "number":17,"merged":true,"mergeCommit":null
                }}}})
            ),
        ])
        .is_err()
    );
}

#[test]
fn a_promotion_yields_to_the_pull_request_that_introduced_the_commit() {
    let row = |number: u64, head: &str, owner: &str, base: &str| {
        json!({"number":number,"title":"feat: filters","body":"Closes #3",
            "merged_at":"2026-01-10T12:00:00Z",
            "head":{"ref":head,"repo":{"full_name":format!("{owner}/Repo")}},
            "base":{"ref":base,"repo":{"full_name":"org/repo"}}})
    };
    let promotion = || row(30, "dev", "Org", "main");
    let mut deleted_fork = row(19, "dev", "someone", "dev");
    deleted_fork["head"]["repo"] = Value::Null;
    for (rows, expected) in [
        (
            vec![row(17, "topic", "org", "dev"), promotion()],
            Some((17, "dev")),
        ),
        (vec![promotion()], Some((30, "main"))),
        (
            vec![row(18, "dev", "someone", "dev"), promotion()],
            Some((18, "dev")),
        ),
        (vec![deleted_fork, promotion()], Some((19, "dev"))),
        (
            vec![
                row(17, "topic", "org", "dev"),
                row(20, "next", "org", "main"),
            ],
            None,
        ),
    ] {
        let hub = server(vec![Exchange("GET", FIRST, None, 200, Value::Array(rows))]);
        let pull = crate::ReleaseComments::GitHub(&hub)
            .pull(&ObjectId::new(SHA).unwrap(), &["dev".into()])
            .unwrap();
        assert_eq!(
            pull.as_ref()
                .map(|pull| (pull.number, pull.base.as_deref().unwrap())),
            expected
        );
    }
}

#[test]
fn closes_an_issue_as_completed_and_requires_the_confirmed_state() {
    for (status, state, closed) in [
        (200, "closed", true),
        (200, "open", false),
        (403, "open", false),
    ] {
        let hub = server(vec![Exchange(
            "PATCH",
            "/issues/3",
            Some(json!({"state":"closed","state_reason":"completed"})),
            status,
            json!({"state":state}),
        )]);
        let result = crate::ReleaseComments::GitHub(&hub).close_issue(3);
        assert_eq!(result.is_ok(), closed, "{status} {state}");
    }
}
