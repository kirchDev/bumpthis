use super::*;
use crate::http::Http;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::VecDeque};

const SHA: &str = "0123456789012345678901234567890123456789";
const OTHER: &str = "1111111111111111111111111111111111111111";
const PROJECT: &str = "https://forge.test:8443/prefix/api/v4/projects/org%2Fgroup%2Frepo";

struct Exchange(&'static str, String, Option<Value>, u16, Value);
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
        let expected = if path == "token" {
            "https://forge.test:8443/prefix/api/v4/personal_access_tokens/self".into()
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

fn server(steps: Vec<Exchange>) -> GitLab {
    let host = "forge.test:8443";
    let mut lab = GitLab::new(
        Repository::new(host, "org/group/repo").unwrap(),
        Some("https://forge.test:8443/prefix/api/v4/"),
        token(host),
    )
    .unwrap();
    lab.api.http = Box::new(Server(RefCell::new(steps.into())));
    lab
}

fn token(host: &str) -> GitLabToken {
    GitLabToken(Token::new(host, "test-token".into()).unwrap())
}

fn get(path: &str, status: u16, response: Value) -> Exchange {
    Exchange("GET", path.to_owned(), None, status, response)
}

fn mr() -> Value {
    json!({"iid":17,"title":"release","description":null,"state":"merged","source_branch":"rel/main","sha":SHA,"target_branch":"main","source_project_id":23,"target_project_id":23})
}

#[test]
fn binds_tokens_to_the_project_host_and_preserves_api_prefixes() {
    for (host, credential, base, expected) in [
        (
            "gitlab.com",
            "gitlab.com",
            None,
            Some("https://gitlab.com/api/v4/projects/org%2Frepo"),
        ),
        (
            "forge.test",
            "forge.test",
            Some("https://forge.test/sub/api/v4/"),
            Some("https://forge.test/sub/api/v4/projects/org%2Frepo"),
        ),
        ("other.test", "forge.test", None, None),
        (
            "forge.test",
            "forge.test",
            Some("https://forge.test@other.test/api"),
            None,
        ),
        (
            "forge.test",
            "forge.test",
            Some("http://forge.test/api"),
            None,
        ),
    ] {
        let result = GitLab::new(
            Repository::new(host, "Org/Repo").unwrap(),
            base,
            token(credential),
        );
        assert_eq!(result.ok().map(|lab| lab.api.endpoint).as_deref(), expected);
    }
}

#[test]
fn reads_merge_requests_by_project_iid() {
    for (status, data) in [(200, mr()), (404, json!({})), (403, json!({}))] {
        let result = server(vec![get("/merge_requests/17", status, data)]).pull_request(17);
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
                    (pr.state.as_str(), pr.merged, pr.body.as_str()),
                    ("closed", true, "")
                );
            }
            404 => assert_eq!(result.unwrap(), None),
            _ => assert!(matches!(result, Err(Error::Http(403)))),
        }
    }
}

fn project() -> Value {
    json!({"id":23,"archived":false,"permissions":{"project_access":null,"group_access":{"access_level":30}},
        "repository_access_level":"enabled","merge_requests_access_level":"enabled","releases_access_level":"enabled",
        "http_url_to_repo":"https://forge.test:8443/prefix/org/group/repo.git"})
}

fn managed_mr() -> Change {
    Change::PullRequest {
        head: Branch::new("rel/main").unwrap(),
        base: Branch::new("main").unwrap(),
        title: "release".into(),
        body: "notes".into(),
    }
}

#[test]
fn denies_the_whole_batch_when_permissions_or_features_are_missing() {
    for (field, value) in [
        ("archived", json!(true)),
        ("permissions", json!(null)),
        ("permissions", json!({"project_access":{"access_level":20}})),
        ("merge_requests_access_level", json!("disabled")),
    ] {
        let mut access = project();
        access[field] = value;
        let lab = server(vec![get("", 200, access)]);
        let changes = [
            Change::Branch {
                name: Branch::new("rel/main").unwrap(),
                target: ObjectId::new(SHA).unwrap(),
            },
            managed_mr(),
        ];
        assert!(
            matches!(lab.apply(&changes), Err(Error::Unsupported(_))),
            "{field}"
        );
    }
}

fn writable() -> Vec<Exchange> {
    vec![
        get("", 200, project()),
        get("token", 200, json!({"active":true,"scopes":["api"]})),
    ]
}

#[test]
fn rejects_insufficient_token_scopes_before_the_first_write() {
    for reply in [
        get("token", 200, json!({"active":true,"scopes":["read_api"]})),
        get("token", 200, json!({"active":false,"scopes":["api"]})),
        get(
            "token",
            200,
            json!({"active":true,"scopes":["granular"],"granular":true}),
        ),
        get("token", 403, json!({})),
    ] {
        assert!(
            server(vec![get("", 200, project()), reply])
                .apply(&[managed_mr()])
                .is_err()
        );
    }
}

fn granular(permissions: &[&str]) -> Value {
    json!({"active":true,"granular":true,"scopes":["granular"],"granular_scopes":[
        {"access":"user","permissions":["read_personal_access_token"]},
        {"access":"selected_memberships","project_id":23,"group_id":null,"permissions":permissions}
    ]})
}

fn with_token(info: Value) -> GitLab {
    server(vec![get("", 200, project()), get("token", 200, info)])
}

#[test]
fn fine_grained_preparation_and_publication_have_independent_permissions() {
    use Capability::*;
    for (required, excluded, permissions) in [
        (
            [PullRequestMetadata, ManagedBranch, ManagedPullRequest],
            ReleaseCreate,
            &[
                "read_project",
                "download_code",
                "push_code",
                "read_merge_request",
                "create_merge_request",
                "update_merge_request",
            ][..],
        ),
        (
            [PullRequestMetadata, ReleaseLookup, ReleaseCreate],
            ManagedBranch,
            &[
                "read_project",
                "download_code",
                "read_merge_request",
                "read_repository_tag",
                "create_repository_tag",
                "read_release",
                "create_release",
            ][..],
        ),
    ] {
        let token = granular(permissions);
        with_token(token.clone()).require(&required).unwrap();
        let available = with_token(token).capabilities().unwrap();
        assert!(required.iter().all(|cap| available.contains(cap)));
        assert!(!available.contains(&excluded));
        for missing in 0..permissions.len() {
            let mut partial = permissions.to_vec();
            let removed = partial.remove(missing);
            assert!(
                with_token(granular(&partial)).require(&required).is_err(),
                "{removed}"
            );
        }
    }
}

#[test]
fn fine_grained_push_requires_an_active_grant_covering_this_project() {
    let mut token = granular(&["read_project", "download_code"]);
    let grants = token["granular_scopes"].as_array_mut().unwrap();
    grants.push(json!({"access":"all_memberships","permissions":["push_code"]}));
    let branch = &[Capability::ManagedBranch];
    with_token(token.clone()).require(branch).unwrap();
    let mut inactive = token.clone();
    inactive["active"] = json!(false);
    assert!(with_token(inactive).require(branch).is_err());
    token["scopes"] = json!(["api"]);
    for boundary in [
        json!({"access":"selected_memberships","project_id":24}),
        json!({"access":"selected_memberships","group_id":23}),
        json!({"access":"selected_memberships","project_id":23,"group_id":23}),
        json!({"access":"personal_projects"}),
        json!({"access":"user"}),
        json!({"access":"all_memberships","project_id":23}),
    ] {
        token["granular_scopes"][2] = boundary;
        token["granular_scopes"][2]["permissions"] = json!(["push_code"]);
        let error = with_token(token.clone()).require(branch).unwrap_err();
        assert!(error.to_string().contains("fine-grained permissions"));
    }
}

#[test]
fn fine_grained_batch_checks_rest_branch_permissions_before_any_write() {
    let branch = Change::Branch {
        name: Branch::new("rel/main").unwrap(),
        target: ObjectId::new(SHA).unwrap(),
    };
    let changes = [managed_mr(), branch];
    let permissions = [
        "read_project",
        "read_merge_request",
        "create_merge_request",
        "update_merge_request",
        "read_branch",
        "create_branch",
        "push_code",
    ];
    for missing in 0..permissions.len() {
        let mut partial = permissions.to_vec();
        let removed = partial.remove(missing);
        assert!(
            with_token(granular(&partial)).apply(&changes).is_err(),
            "{removed}"
        );
    }
}

#[test]
fn manages_only_an_open_merge_request_with_the_same_project_and_branches() {
    for mode in ["new", "fork", "update", "unchanged", "ambiguous"] {
        let mut existing = mr();
        existing["state"] = json!("opened");
        existing["description"] = json!(if mode == "unchanged" { "notes" } else { "old" });
        if mode == "fork" {
            existing["source_project_id"] = json!(99);
        }
        let mut steps = writable();
        if mode == "new" {
            steps[1] = get(
                "token",
                200,
                granular(&[
                    "read_project",
                    "read_merge_request",
                    "create_merge_request",
                    "update_merge_request",
                ]),
            );
        }
        let list = match mode {
            "new" => json!([]),
            "ambiguous" => json!([existing, existing]),
            _ => json!([existing]),
        };
        steps.push(get("/merge_requests?scope=all&state=opened&source_branch=rel%2Fmain&target_branch=main&per_page=100&page=1",200,list));
        let mut response = mr();
        response["state"] = json!("opened");
        response["description"] = json!("notes");
        match mode {
            "new" | "fork" => steps.push(Exchange("POST","/merge_requests".into(),Some(json!({"source_branch":"rel/main","target_branch":"main","title":"release","description":"notes"})),201,response)),
            "update" => steps.push(Exchange("PUT","/merge_requests/17".into(),Some(json!({"title":"release","description":"notes"})),200,response)),
            _ => {}
        }
        let result = server(steps).apply(&[managed_mr()]);
        if mode == "ambiguous" {
            assert!(matches!(result, Err(Error::Invalid(_))));
        } else {
            assert!(
                matches!(result.unwrap().as_slice(), [Applied::PullRequest(pr)] if pr.number == 17 && pr.body == "notes")
            );
        }
    }
}

#[test]
fn creates_or_reuses_a_release_only_at_the_requested_commit() {
    let path = "/releases/Core%2Fv1%2Btest";
    let tag_path = "/repository/tags/Core%2Fv1%2Btest";
    for mode in [
        "exists",
        "new",
        "tag exists",
        "wrong tag target",
        "wrong release target",
        "racing tag",
        "forbidden",
    ] {
        let mut steps = writable();
        let data = json!({"tag_name":"Core/v1+test","name":"release","description":"notes","commit":{"id":if matches!(mode,"wrong release target"|"racing tag") {OTHER} else {SHA}}});
        match mode {
            "exists" | "wrong release target" => steps.push(get(path, 200, data.clone())),
            "forbidden" => steps.push(get(path, 403, json!({}))),
            _ => {
                steps.push(get(path, 404, json!({})));
                if matches!(mode, "tag exists" | "wrong tag target") {
                    steps.push(get(tag_path,200,json!({"name":"Core/v1+test","commit":{"id":if mode == "tag exists" {SHA} else {OTHER}}})));
                } else {
                    steps.push(get(tag_path, 404, json!({})));
                }
                if mode != "wrong tag target" {
                    steps.push(Exchange("POST","/releases".into(),Some(json!({"tag_name":"Core/v1+test","ref":SHA,"name":"release","description":"notes"})),201,data));
                }
            }
        }
        let change = Change::Release {
            tag: Tag::new("Core/v1+test").unwrap(),
            target: ObjectId::new(SHA).unwrap(),
            name: "release".into(),
            body: "notes".into(),
        };
        let result = server(steps).apply(&[change]);
        match mode {
            "exists" | "new" | "tag exists" => assert!(
                matches!(result.unwrap().as_slice(), [Applied::Release(r)] if r.tag.as_str()=="Core/v1+test" && r.name=="release" && r.body=="notes")
            ),
            "forbidden" => assert!(matches!(result, Err(Error::Http(403)))),
            _ => assert!(
                matches!(result,Err(Error::ReleaseTargetMismatch{actual,..}) if actual.as_str()==OTHER)
            ),
        }
    }
}

#[test]
fn creates_and_retains_branches_and_checks_push_access_and_clone_host() {
    for mode in ["new", "unchanged", "protected", "untrusted clone"] {
        let mut steps = writable();
        if mode == "untrusted clone" {
            let mut misleading = project();
            misleading["http_url_to_repo"] = json!("https://other.test/org/group/repo.git");
            steps[0] = get("", 200, misleading);
        }
        let branch = "/repository/branches/rel%2Fmain";
        if mode == "new" {
            steps.push(get(branch, 404, json!({})));
            steps.push(Exchange(
                "POST",
                "/repository/branches".into(),
                Some(json!({"branch":"rel/main","ref":SHA})),
                201,
                json!({"name":"rel/main","commit":{"id":SHA},"can_push":true}),
            ));
        } else {
            steps.push(get(branch,200,json!({"name":"rel/main","commit":{"id":if mode == "unchanged" {SHA} else {OTHER}},"can_push":mode != "protected"})));
        }
        let change = Change::Branch {
            name: Branch::new("rel/main").unwrap(),
            target: ObjectId::new(SHA).unwrap(),
        };
        let result = server(steps).apply(&[change]);
        if matches!(mode, "new" | "unchanged") {
            assert_eq!(result.unwrap(), vec![Applied::Branch]);
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn looks_up_a_release_by_tag_without_requesting_write_access() {
    let tag = Tag::new("Core/v1").unwrap();
    for (status, returned) in [(200, "Core/v1"), (200, "core/v1"), (404, ""), (403, "")] {
        let data =
            json!({"tag_name":returned, "name":"v1", "description":null, "commit":{"id":SHA}});
        let lab = server(vec![get("/releases/Core%2Fv1", status, data)]);
        let result = lab.release_by_tag(&tag);
        match (status, returned) {
            (200, "Core/v1") => {
                let release = result.unwrap().unwrap();
                assert_eq!(
                    (release.tag, release.id, release.body.as_str()),
                    (tag.clone(), None, "")
                );
            }
            (404, _) => assert_eq!(result.unwrap(), None),
            _ => assert!(result.is_err()),
        }
    }
}

#[test]
fn waits_for_the_annotated_tag_before_the_gitlab_release() {
    use crate::ReleasePulls;
    let tag = Tag::new("lib-v1.2.0").unwrap();
    let target = ObjectId::new(SHA).unwrap();
    let record = json!({"tag_name":tag.as_str(),"name":tag.as_str(),"description":"saved notes","commit":{"id":SHA}});
    let found = json!({"name":tag.as_str(),"commit":{"id":SHA}});
    let lab = server(vec![
        get("", 200, project()),
        get("token", 200, json!({"active":true,"scopes":["api"]})),
        get("/releases/lib-v1.2.0", 404, json!({})),
        get("/repository/tags/lib-v1.2.0", 404, json!({})),
        Exchange(
            "POST",
            "/repository/tags".into(),
            Some(json!({"tag_name":tag.as_str(),"ref":SHA,"message":tag.as_str()})),
            201,
            found.clone(),
        ),
        get("/repository/tags/lib-v1.2.0", 404, json!({})),
        get("/repository/tags/lib-v1.2.0", 200, found.clone()),
        Exchange(
            "POST",
            "/releases".into(),
            Some(json!({"tag_name":tag.as_str(),"name":tag.as_str(),"description":"saved notes"})),
            201,
            record.clone(),
        ),
        get("/releases/lib-v1.2.0", 200, record),
        get("/repository/tags/lib-v1.2.0", 200, found),
    ]);
    lab.publish_release(&tag, &target, "saved notes").unwrap();
}

#[test]
fn stops_publication_if_it_cannot_confirm_the_created_tag() {
    use crate::ReleasePulls;

    let tag = Tag::new("lib-v1.2.0").unwrap();
    let target = ObjectId::new(SHA).unwrap();
    let tag_path = "/repository/tags/lib-v1.2.0";
    let missing_tag = || get(tag_path, 404, json!({}));
    for (status, later_checks, expected) in [
        (403, vec![], "Forge API returned HTTP 403".to_owned()),
        (
            201,
            vec![get(
                tag_path,
                200,
                json!({"name":tag.as_str(),"commit":{"id":OTHER}}),
            )],
            format!(
                "Release tag {} points to {OTHER}, expected {SHA}. Resolve the tag conflict, then rerun the release.",
                tag.as_str()
            ),
        ),
        (
            201,
            (0..4).map(|_| missing_tag()).collect(),
            "Created tag is still missing after retrying. Rerun the release.".to_owned(),
        ),
    ] {
        let mut steps = vec![
            get("", 200, project()),
            get("token", 200, json!({"active":true,"scopes":["api"]})),
            get("/releases/lib-v1.2.0", 404, json!({})),
            missing_tag(),
            Exchange(
                "POST",
                "/repository/tags".into(),
                Some(json!({"tag_name":tag.as_str(),"ref":SHA,"message":tag.as_str()})),
                status,
                json!({}),
            ),
            missing_tag(),
        ];
        steps.extend(later_checks);
        let error = server(steps)
            .publish_release(&tag, &target, "saved notes")
            .unwrap_err();
        assert_eq!(error.to_string(), expected);
    }
}

#[test]
fn reads_the_integrated_gitlab_revision_from_the_same_project_merge_request() {
    use crate::ReleasePulls;
    const SQUASH: &str = "2222222222222222222222222222222222222222";
    for (state, merge, squash, legacy, expected) in [
        ("merged", None, None, None, Some(SHA)),
        ("merged", Some(OTHER), None, None, Some(OTHER)),
        ("merged", None, Some(SQUASH), None, Some(SQUASH)),
        ("merged", Some(OTHER), Some(SQUASH), Some(SHA), Some(OTHER)),
        ("merged", None, Some(SQUASH), Some(OTHER), Some(SQUASH)),
        ("merged", None, None, Some(OTHER), Some(OTHER)),
        ("merged", Some("invalid"), Some(SQUASH), Some(OTHER), None),
        ("closed", None, None, None, None),
    ] {
        let mut record = mr();
        record["title"] = json!("chore: release main");
        record["description"] = json!("Managed by bumpthis for main.");
        record["source_branch"] = json!("bumpthis/release/main");
        record["state"] = json!(state);
        if let Some(legacy) = legacy {
            record["merged_commit_sha"] = json!(legacy);
        }
        record["merge_commit_sha"] = json!(merge);
        record["squash_commit_sha"] = json!(squash);
        let lab = server(vec![
            get("/merge_requests/17", 200, record),
            get("", 200, project()),
        ]);
        let verified = lab.merged_pull(17, &Branch::new("main").unwrap()).ok();
        assert_eq!(
            verified
                .as_ref()
                .map(|pr| (pr.head.as_str(), pr.integrated.as_str())),
            expected.map(|integrated| (SHA, integrated))
        );
    }
}

#[test]
fn command_permissions_include_inherited_project_members() {
    use crate::ReleasePulls;
    let client = server(vec![
        get(
            "/merge_requests/7/notes?per_page=50&page=1",
            200,
            json!([{"id":11,"author":{"id":3},"body":"/bumpthis notes hello"}]),
        ),
        get(
            "/members/all/3",
            200,
            json!({"access_level":20,"state":"active"}),
        ),
        get("/merge_requests/7", 200, json!({"labels":["release: rc"]})),
        Exchange(
            "POST",
            "/merge_requests/7/notes".into(),
            Some(json!({"body":"denied"})),
            201,
            json!({}),
        ),
    ]);
    let discussion = client.discussion(7).unwrap();
    let comments = discussion.comments().unwrap();
    assert!(!discussion.can_write(&comments[0].author).unwrap());
    assert_eq!(discussion.labels().unwrap(), ["release: rc"]);
    discussion.reply("denied").unwrap();
}

#[test]
fn blocked_developer_cannot_issue_commands() {
    use crate::ReleasePulls;
    for (state, allowed) in [("active", true), ("blocked", false)] {
        let client = server(vec![get(
            "/members/all/3",
            200,
            json!({"access_level":30,"state":state}),
        )]);
        assert_eq!(
            client.discussion(7).unwrap().can_write("3").unwrap(),
            allowed
        );
    }
}

#[test]
fn release_comments_follow_the_latest_local_issue_closure() {
    let lab = server(vec![
        get(
            &format!("/repository/commits/{SHA}/merge_requests?per_page=100&page=1"),
            200,
            json!([mr()]),
        ),
        get("/merge_requests/17", 200, json!({"id": 100})),
        get(
            "/merge_requests/17/closes_issues?per_page=100&page=1",
            200,
            json!([
                {"state":"closed","project_id":23,"iid":3},
                {"state":"closed","project_id":99,"iid":3},
                {"state":"closed","project_id":23,"iid":5},
                {"state":"closed","project_id":23,"iid":4}
            ]),
        ),
        get(
            "/issues/3/resource_state_events?per_page=100&page=1",
            200,
            json!([{"id":10,"state":"closed","source_merge_request_id":100}]),
        ),
        get(
            "/issues/5/resource_state_events?per_page=100&page=1",
            503,
            json!({}),
        ),
        get(
            "/issues/4/resource_state_events?per_page=100&page=1",
            200,
            json!([
                {"id":10,"state":"closed","source_merge_request_id":100},
                {"id":12,"state":"closed","source_merge_request_id":null}
            ]),
        ),
    ]);
    let comments = crate::ReleaseComments::GitLab(&lab, 23);
    let pull = comments
        .pull(&ObjectId::new(SHA).unwrap(), &[])
        .unwrap()
        .unwrap();
    assert_eq!((pull.number, pull.base.as_deref()), (17, Some("main")));
    let mut closures = Vec::new();
    comments
        .visit_closed_issues(17, |issue, closed| closures.push((issue, closed.ok())))
        .unwrap();
    assert_eq!(closures, [(3, Some(true)), (5, None), (4, Some(false))]);
}

#[test]
fn a_promotion_yields_to_the_merge_request_that_introduced_the_commit() {
    let commit = ObjectId::new(SHA).unwrap();
    let row = |iid: u64, source: &str, target: &str, project: u64| {
        json!({"iid":iid,"state":"merged","source_branch":source,"target_branch":target,
            "source_project_id":project,"target_project_id":23,"description":"Closes #3",
            "merged_at":"2026-01-10T13:00:00.000+01:00"})
    };
    let feature = || row(17, "topic", "dev", 23);
    let promotion = || row(30, "dev", "main", 23);
    for (rows, expected) in [
        (vec![feature(), promotion()], Some(17)),
        // A direct commit on the integration branch has only the promotion.
        (vec![promotion()], Some(30)),
        // The same branch name in a fork is an ordinary contribution.
        (vec![row(18, "dev", "dev", 99), promotion()], Some(18)),
        (vec![feature(), row(19, "other", "dev", 23)], None),
    ] {
        let lab = server(vec![get(
            &format!("/repository/commits/{SHA}/merge_requests?per_page=100&page=1"),
            200,
            Value::Array(rows),
        )]);
        let pull = crate::ReleaseComments::GitLab(&lab, 23)
            .pull(&commit, &["dev".into()])
            .unwrap();
        assert_eq!(pull.map(|pull| pull.number), expected);
    }
}

#[test]
fn reads_and_closes_an_issue_of_this_project() {
    use crate::{NamedIssue, ReleaseComments};
    let merged = json!([{"iid":17,"state":"merged","target_project_id":23,
        "merged_at":"2026-01-10T13:00:00.000+01:00"}]);
    let issue = |fields: Value| {
        let mut row = json!({"iid":3,"project_id":23,"state":"opened","moved_to_id":null});
        row.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        row
    };
    let events = |state: &str, at: &str| json!([{"id":4,"state":state,"created_at":at}]);
    for (row, history, expected) in [
        (json!({}), Some(json!([])), Ok(NamedIssue::Open)),
        (
            json!({}),
            Some(events("reopened", "2026-01-10T11:59:59Z")),
            Ok(NamedIssue::Open),
        ),
        (
            json!({}),
            Some(events("reopened", "2026-01-10T12:00:01Z")),
            Ok(NamedIssue::Reopened),
        ),
        (
            json!({}),
            Some(events("closed", "2026-01-11T12:00:00Z")),
            Ok(NamedIssue::Open),
        ),
        (json!({}), Some(events("reopened", "unknown")), Err(())),
        (json!({"state":"closed"}), None, Ok(NamedIssue::Closed)),
        (json!({"moved_to_id":9}), None, Ok(NamedIssue::Elsewhere)),
        (json!({"project_id":99}), None, Ok(NamedIssue::Elsewhere)),
    ] {
        let mut steps = vec![
            get(
                &format!("/repository/commits/{SHA}/merge_requests?per_page=100&page=1"),
                200,
                merged.clone(),
            ),
            get("/issues/3", 200, issue(row)),
        ];
        steps.extend(history.map(|events| {
            get(
                "/issues/3/resource_state_events?per_page=100&page=1",
                200,
                events,
            )
        }));
        let lab = server(steps);
        let forge = ReleaseComments::GitLab(&lab, 23);
        let pull = forge
            .pull(&ObjectId::new(SHA).unwrap(), &[])
            .unwrap()
            .unwrap();
        assert_eq!(forge.named_issue(3, &[&pull]).map_err(|_| ()), expected);
    }

    let close = |status, state: &str| {
        let lab = server(vec![Exchange(
            "PUT",
            "/issues/3".into(),
            Some(json!({"state_event":"close"})),
            status,
            json!({"state":state}),
        )]);
        ReleaseComments::GitLab(&lab, 23).close_issue(3).is_ok()
    };
    assert!(close(200, "closed"));
    assert!(!close(200, "opened"));
    assert!(!close(403, "opened"));
}

#[test]
fn reads_every_commit_message_of_a_merge_request() {
    let page = |count: usize| Value::Array(vec![json!({"message":"fix: one\n\nCloses #3"}); count]);
    let lab = server(vec![
        get(
            "/merge_requests/17/commits?per_page=100&page=1",
            200,
            page(100),
        ),
        get(
            "/merge_requests/17/commits?per_page=100&page=2",
            200,
            page(100),
        ),
        get(
            "/merge_requests/17/commits?per_page=100&page=3",
            200,
            page(60),
        ),
    ]);
    let (messages, cut) = crate::ReleaseComments::GitLab(&lab, 23)
        .commit_messages(17)
        .unwrap();
    assert_eq!((messages.len(), cut), (260, false));
}
