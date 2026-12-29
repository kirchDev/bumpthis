#!/usr/bin/env python3
"""A local forge backed by a temporary Git repository and release records."""
import json
import os
import tempfile
import time
import subprocess
import sys
from pathlib import Path
from urllib.parse import unquote, urlsplit, parse_qs

root = Path(__file__).resolve().parent.parent
headers = [sys.argv[i + 1] for i, arg in enumerate(sys.argv) if arg == "--header"]
versions = [h for h in headers if h.lower().startswith("x-github-api-version:")]
if "--url" not in sys.argv:
    # The signed storage URL travels only on stdin, without forge credentials.
    (root / "followed-redirect").touch()
    config = sys.stdin.read().strip()
    assert config.startswith("url = ") and "Authorization" not in config and not headers
    assert "--location" in sys.argv and sys.argv[sys.argv.index("--proto-redir") + 1] == "=https"
    location = urlsplit(json.loads(config.removeprefix("url = ")))
    assert location.scheme == "https" and location.netloc == "storage.invalid" and location.query == "signed=fixture"
    assert all("signed=fixture" not in arg for arg in sys.argv)
    asset_id = int(location.path.removeprefix("/"))
    assets = sorted((root / f"assets-{asset_id // 1000}").iterdir())
    Path(sys.argv[sys.argv.index("--output") + 1]).write_bytes(assets[asset_id % 1000].read_bytes())
    print("200", end="")
    sys.exit(0)
url = sys.argv[sys.argv.index("--url") + 1]
rest = url.startswith(("https://api.github.com/repos/", "https://uploads.github.com/repos/"))
assert versions == (["X-GitHub-Api-Version: 2026-03-10"] if rest else [])
if rest:
    assert "--location" not in sys.argv
    binary = "--output" in sys.argv and "--data-binary" not in sys.argv
    assert ("Accept: application/octet-stream" if binary else "Accept: application/vnd.github+json") in headers
else:
    assert "Accept: application/vnd.github+json" not in headers
if url == "https://actions.invalid/token?job=1&audience=crates.io":
    assert 'Authorization: Bearer fixture-identity' in sys.stdin.read()
    print('{"value":"fixture-jwt"}')
    print(200, end="")
    sys.exit(0)
if url == "https://crates.io/api/v1/trusted_publishing/tokens":
    method = sys.argv[sys.argv.index("--request") + 1]
    config = sys.stdin.read()
    with (root / "token-requests").open("a", newline="\n") as log:
        if method == "POST":
            assert (root / "verified-crate").exists()
            assert "fixture-jwt" in config
            print("exchange", file=log)
            print('{"token":"temporary"}')
            print(200, end="")
        else:
            assert method == "DELETE" and "Bearer temporary" in config
            print("revoke", file=log)
            print("\n503", end="")
    sys.exit(0)
if url == "https://registry.npmjs.org/lib":
    assert not headers
    if (root / "unreadable-package").exists():
        print('{}', end="\n404")
    else:
        metadata = root / "npm-package"
        package = json.loads(metadata.read_text()) if metadata.exists() else {"name": "lib", "versions": ["0.0.0"]}
        print(json.dumps({"name": package["name"], "versions": {v: {} for v in package["versions"]}}), end="\n200")
    sys.exit(0)
if url == "https://registry.npmjs.org/@example%2Flib":
    print('{"name":"@example/lib","versions":{"0.0.1":{}}}', end="\n200")
    sys.exit(0)
if url == "https://crates.io/api/v1/crates/fixture-crate":
    print("{}")
    print(404 if (root / "first-publication").exists() else 200, end="")
    sys.exit(0)
if "--url" in sys.argv and sys.argv[sys.argv.index("--url") + 1].startswith("https://crates.io/"):
    version = (root / "preview-version").read_text() if (root / "preview-version").exists() else "0.1.0"
    assert url == f"https://crates.io/api/v1/crates/fixture-crate/{version}"
    record = root / "crate-record"
    print(record.read_text() if record.exists() else "{}")
    print(200 if record.exists() else 404, end="")
    sys.exit(0)

method = sys.argv[sys.argv.index("--request") + 1]
url = sys.argv[sys.argv.index("--url") + 1]
if url.startswith("https://gitlab.com/") and method != "GET":
    (root / "gitlab-write").touch()
if url.startswith("https://api.bitbucket.org/"):
    if "/downloads" in url:
        if method == "POST":
            form = sys.argv[sys.argv.index("--form") + 1]
            src, name = form.removeprefix("files=@").split(";filename=")
            dest = root / json.loads(name)
            dest.write_bytes(Path(json.loads(src)).read_bytes())
            print("201", end="")
        else:
            stored = root / unquote(urlsplit(url).path.split("/")[-1])
            if stored.exists():
                Path(sys.argv[sys.argv.index("--output") + 1]).write_bytes(stored.read_bytes())
            print("200" if stored.exists() else "404", end="")
        sys.exit(0)
    if url.endswith("/2.0/user"):
        print('{"uuid":"runner"}', end="\n200")
        sys.exit(0)
    if "/pullrequests/23/comments" in url:
        file = root / "cloud-comments.json"
        comments = json.loads(file.read_text()) if file.exists() else []
        if method == "POST":
            payload = next(json.loads(json.loads(line.removeprefix("data-binary = ")))
                           for line in sys.stdin if line.startswith("data-binary = "))
            payload.update(id=len(comments)+1, user={"uuid":"runner"})
            comments.append(payload)
            file.write_text(json.dumps(comments))
        print(json.dumps({"values":comments}), end="\n200")
        sys.exit(0)
    associated = "/commit/" in url and url.endswith("/pullrequests?pagelen=50")
    open_pull = root / "cloud-open.json"
    if url.endswith("/pullrequests?state=OPEN&pagelen=50"):
        rows = [json.loads(open_pull.read_text())] if open_pull.exists() else []
        print(json.dumps({"values": rows}), end="\n200")
        sys.exit(0)
    if method == "POST" and url.endswith("/pullrequests"):
        payload = next(json.loads(json.loads(line.removeprefix("data-binary = ")))
                       for line in sys.stdin if line.startswith("data-binary = "))
        head = payload["source"]["branch"]["name"]
        commit = subprocess.check_output(["git", "-C", root, "rev-parse", head]).decode().strip()
        for side in ["source", "destination"]:
            payload[side]["repository"] = {"full_name":"org/repo"}
        payload["source"]["commit"] = {"hash":commit}
        payload.update(id=18, state="OPEN")
        open_pull.write_text(json.dumps(payload))
        print(json.dumps(payload), end="\n201")
        sys.exit(0)
    assert method == "GET" and (associated or url.endswith(("/pullrequests/17","/pullrequests/18")))
    pr = json.loads((root / ("promotion.json" if url.endswith("/18") else "pull.json")).read_text())
    def branch(side):
        return {"repository": pr[side]["repo"], "branch": {"name": pr[side]["ref"]}}
    cloud_pr = {
        "id": 23 if associated else pr["number"], "state": "MERGED", "title": pr["title"], "description": pr["body"],
        "source": {**branch("head"), "commit": {"hash": pr["head"]["sha"]}},
        "destination": branch("base"), "merge_commit": {"hash": pr["merge_commit_sha"]},
    }
    print(json.dumps({"values":[cloud_pr]} if associated else cloud_pr), end="\n200")
    sys.exit(0)
gitea_host = urlsplit(url).netloc
gitea = gitea_host in ("codeberg.org", "gitea.test")
gitea_download = f"https://{gitea_host}/org/repo/releases/download/lib@0.1.0/"
if gitea and "--form" in sys.argv:
    attachment = sys.argv[sys.argv.index("--form") + 1]
    src = Path(attachment.removeprefix('attachment=@"').removesuffix('"'))
    name = parse_qs(urlsplit(url).query)["name"][0]
    created = 7 if name == "manual.txt" else 22
    if name == "tool.bin":
        assert not (root / "gitea-11").exists()
        (root / "gitea-11").write_bytes(b"winning build")
    assert not (root / f"gitea-{created}").exists()
    data = src.read_bytes()
    (root / f"gitea-{created}").write_bytes(data)
    asset = {"id": created, "name": name}
    if gitea_host == "gitea.test":
        import hashlib
        asset["digest"] = "sha256:" + hashlib.sha256(data).hexdigest()
        (root / f"gitea-{created}.digest").write_text(asset["digest"])
    print(json.dumps(asset), end="")
    print("201", end="")
    sys.exit(0)
if gitea and "--output" in sys.argv:
    asset_id = {gitea_download + "manual.txt": 7, gitea_download + "tool.bin": 11}[url]
    Path(sys.argv[sys.argv.index("--output") + 1]).write_bytes((root / f"gitea-{asset_id}").read_bytes())
    print("200", end="")
    sys.exit(0)
if "--output" in sys.argv:
    parts = urlsplit(url)
    if parts.hostname == "gitlab.com":
        assert "/packages/generic/bumpthis-" in parts.path
        digest, version, name = parts.path.split("/")[-3:]
        assert version == "1.0.0" and len(digest.removeprefix("bumpthis-")) == 64
        package = root / digest / name
        if method == "PUT":
            assert not package.exists()
            package.parent.mkdir(exist_ok=True)
            package.write_bytes(Path(sys.argv[sys.argv.index("--data-binary") + 1][1:]).read_bytes())
            print("201", end="")
        elif package.exists():
            Path(sys.argv[sys.argv.index("--output") + 1]).write_bytes(package.read_bytes())
            print("200", end="")
        else:
            print("404", end="")
        sys.exit(0)
    if method == "POST":
        assert parts.hostname == "uploads.github.com"
        assert "Content-Type: application/octet-stream" in headers
        release_id = parts.path.split("/")[-2]
        name = parse_qs(parts.query)["name"][0]
        dest = root / ("assets-" + release_id) / name
        dest.parent.mkdir(exist_ok=True)
        if dest.exists():
            print("422", end="")
        elif (root / "interrupt-upload").exists():
            (root / "interrupt-upload").rename(root / "starter-name")
            assert (root / "starter-name").read_text() == name
            dest.touch()
            print("502", end="")
        else:
            src = Path(sys.argv[sys.argv.index("--data-binary") + 1][1:])
            dest.write_bytes(src.read_bytes())
            print("201", end="")
    else:
        assert parts.hostname == "api.github.com"
        asset_id = int(parts.path.split("/")[-1])
        if (root / "redirect-assets").exists():
            assert "%{redirect_url}" in sys.argv[sys.argv.index("--write-out") + 1]
            scheme = (root / "redirect-assets").read_text()
            print(f"{scheme}://storage.invalid/{asset_id}?signed=fixture302", end="")
            sys.exit(0)
        assets = sorted((root / ("assets-" + str(asset_id // 1000))).iterdir())
        Path(sys.argv[sys.argv.index("--output") + 1]).write_bytes(assets[asset_id % 1000].read_bytes())
        print("200", end="")
    sys.exit(0)
path = unquote(url.removeprefix("https://api.github.com/repos/org/repo"))
payload = {}
for line in sys.stdin:
    if line.startswith("data-binary = "):
        payload = json.loads(json.loads(line.removeprefix("data-binary = ")))

# A repository with an integration branch: its pull requests, issues and injected failures.
tracker_file = root / "tracker.json"
tracker = json.loads(tracker_file.read_text()) if tracker_file.exists() else None


def tracked(item, answer, status=200):
    """Answer for one tracker item unless the test makes it fail."""
    failure = tracker["fail"].get(item)
    respond({} if failure else answer, failure or status)


def close_issue(number):
    with (root / "closed-issues").open("a") as log:
        print(number, file=log)
    if f"close {number}" not in tracker["fail"]:
        tracker["issues"][number]["state"] = "closed"
        tracker_file.write_text(json.dumps(tracker))
    tracked(f"close {number}", {"state": "closed"})


def git(*args, data=None):
    return subprocess.check_output(["git", "-C", root, *args], input=data.encode() if data is not None else None).decode().strip()

def respond(value, status=200):
    print(json.dumps(value))
    print(status, end="")
    sys.exit(0)

if gitea:
    base = f"https://{gitea_host}/api/v1"
    path = unquote(url.removeprefix(f"{base}/repos/org/repo"))
    if not path:
        assert method == "GET"
        project = {"clone_url": f"https://{gitea_host}/org/repo.git", "archived": False,
                   "mirror": False, "permissions": {"push": True}, "has_pull_requests": True, "has_releases": True}
        if gitea_host == "gitea.test":
            project["immutable_releases"] = True
        respond(project)
    if url == f"{base}/user":
        respond({"login": "fixture"})
    if url == f"{base}/version":
        assert method == "GET" and gitea_host == "gitea.test"
        with (root / "version-requests").open("a") as log:
            print("GET", file=log)
        respond({"version": "29.0.0"})
    if payload.get("draft") or gitea_host == "codeberg.org":
        assert "make_latest" not in payload
    if gitea_host == "gitea.test" and path.startswith("/releases") and method in ("POST", "PATCH"):
        assert "immutable" not in payload
        payload["immutable"] = not payload.get("draft", False)
    if path == "/tags" and method == "POST":
        git("update-ref", "refs/tags/" + payload["tag_name"], payload["target"], "0" * 40)
        respond({}, 201)
    if path.startswith("/tags/"):
        tag = path.split("/")[-1]
        if not git("tag", "--list", tag):
            respond({}, 404)
        respond({"name": tag, "commit": {"sha": git("rev-parse", tag)}})
    if "/assets" in path:
        if method == "DELETE":
            assert path.endswith("/assets/22")
            if not (root / "retried-delete").exists():
                (root / "retried-delete").touch()
                respond({}, 429)
            (root / "gitea-22").unlink()
            respond({}, 204)
        assert path.endswith("/assets")  # both providers return the entire list
        assets = []
        for i, name in [(7, "manual.txt"), (22, "tool.bin"), (11, "tool.bin")]:
            if (root / f"gitea-{i}").exists():
                asset = {"id": i, "name": name, "browser_download_url": gitea_download + name}
                digest = root / f"gitea-{i}.digest"
                if digest.exists():
                    asset["digest"] = digest.read_text()
                assets.append(asset)
        respond(assets)

if url.startswith("https://gitlab.com/"):
    path = unquote(url.removeprefix("https://gitlab.com/api/v4/projects/org%2Frepo"))
    if url.endswith("/personal_access_tokens/self"):
        permissions = root / "gitlab-permissions.json"
        if permissions.exists():
            respond({"active": True, "granular": True, "scopes": ["granular"], "granular_scopes": [
                {"access": "user", "permissions": ["read_personal_access_token"]},
                {"access": "selected_memberships", "project_id": 1, "permissions": json.loads(permissions.read_text())}
            ]})
        respond({"active": True, "scopes": ["api"]})
    if not path:
        if (root / "read-commits").exists():
            tracked("project after commits", {"id": 1, "http_url_to_repo": "https://gitlab.com/org/repo.git"})
        registry = {"package_registry_access_level": "disabled"} if (root / "registry-disabled").exists() else {}
        respond({"id": 1, "archived": False, "permissions": {"project_access": {"access_level": 30}},
                 "repository_access_level": "enabled", "merge_requests_access_level": "enabled",
                 "http_url_to_repo": "https://gitlab.com/org/repo.git", **registry})
    managed = root / "gitlab-mr.json"
    if path == "/merge_requests" and method == "POST":
        managed.write_text(json.dumps({"iid": 27, "state": "opened", "labels": [],
                                      "source_project_id": 1, "target_project_id": 1, **payload}))
    if managed.exists() and path.startswith("/merge_requests"):
        mr = json.loads(managed.read_text())
        mr["sha"] = git("rev-parse", mr["source_branch"])
        if path.startswith("/merge_requests/27/notes"):
            notes = root / "gitlab-notes.json"
            respond(json.loads(notes.read_text()) if notes.exists() else [])
        respond([mr] if path.startswith("/merge_requests?") else mr)
    if path == "/members/all/5":
        respond({"access_level": 30, "state": "active"})
    if path.startswith("/merge_requests?") and method == "GET":
        respond([])
    if tracker is not None:
        parts = path.split("?")[0].split("/")
        if url.endswith("/api/v4/user"):
            tracked("account", {"id": 5})
        if path.startswith("/repository/commits/"):
            if "project after commits" in tracker["fail"]:
                (root / "read-commits").touch()
            tracked("commit associations", [
                     {"iid": int(n), "state": "merged", "source_project_id": 1, "target_project_id": 1,
                      "source_branch": pull.get("head", "topic"), "target_branch": pull["base"],
                      "description": pull["body"], "merged_at": pull["merged_at"]}
                     for n, pull in tracker["pulls"].items()])
        if path.startswith("/merge_requests/") and parts[3:] == ["commits"]:
            respond([{"message": message} for message in tracker["pulls"][parts[2]]["commits"]])
        if path.startswith("/issues/"):
            number = parts[2]
            issue = tracker["issues"][number]
            if parts[3:] == ["resource_state_events"]:
                respond([{"id": 1, "state": "reopened", "created_at": issue["reopened"]}] if issue["reopened"] else [])
            if parts[3:] == ["notes"]:
                file = root / f"comments-{number}"
                comments = json.loads(file.read_text()) if file.exists() else []
                if method == "POST":
                    comments.append({"id": len(comments) + 1, "author": {"id": 5}, **payload})
                    file.write_text(json.dumps(comments))
                respond(comments)
            if method == "PUT":
                assert payload == {"state_event": "close"}
                close_issue(number)
            respond({"iid": int(number), "project_id": 1, "state": issue["state"].replace("open", "opened")})
    if path == "/merge_requests/17":
        pr = json.loads((root / "pull.json").read_text())
        merge = {} if pr["head"]["sha"] == pr["merge_commit_sha"] else {"merge_commit_sha": pr["merge_commit_sha"]}
        respond({"iid": 17, "source_project_id": 1, "target_project_id": 1,
                 "source_branch": pr["head"]["ref"], "target_branch": "main", "state": "merged",
                 "sha": pr["head"]["sha"], **merge,
                 "title": pr["title"], "description": pr["body"]})
    if path == "/repository/tags" and method == "POST":
        git("update-ref", "refs/tags/" + payload["tag_name"], payload["ref"], "0" * 40)
        respond({}, 201)
    if path.startswith("/repository/tags/"):
        tag = path.split("/")[-1]
        if not git("tag", "--list", tag):
            respond({}, 404)
        respond({"name": tag, "commit": {"id": git("rev-parse", tag + "^{commit}")}})
    if path.startswith("/releases/"):
        record = root / ("release-" + path.split("/")[-1])
        if (root / "racing-gitlab-release").exists():
            respond({}, 404)
        respond(json.loads(record.read_text()) if record.exists() else {}, 200 if record.exists() else 404)
    if path == "/releases" and method == "POST":
        record = root / ("release-" + payload["tag_name"])
        race = root / "racing-gitlab-release"
        if race.exists():
            assert record.exists()
            race.unlink()
            respond({}, 409)
        assert not record.exists()
        for link in payload.get("assets", {}).get("links", []):
            digest, _, name = urlsplit(link["url"]).path.split("/")[-3:]
            assert name == link["name"] and (root / digest / name).is_file()
        payload["commit"] = {"id": git("rev-parse", payload["tag_name"] + "^{commit}")}
        payload["_links"] = {"self": f"https://gitlab.com/org/repo/-/releases/{payload['tag_name']}"}
        record.write_text(json.dumps(payload))
        respond(payload, 201)
    respond({}, 500)

if url == "https://api.github.com/graphql" and "mergeCommit" in payload["query"]:
    assert method == "POST" and "mergeCommit { oid }" in payload["query"]
    number = payload["variables"]["number"]
    assert payload["variables"] == {"owner": "org", "repo": "repo", "number": number}
    pull = json.loads((root / ("promotion.json" if number == 18 else "pull.json")).read_text())
    if pull["number"] != number:
        history = json.loads((root / "pull-associations").read_text())
        pull = next(p for rows in history.values() for p in rows if p["number"] == number)
    respond({"data": {"repository": {"pullRequest": {
        "number": pull["number"], "merged": bool(pull.get("merged_at")),
        "mergeCommit": {"oid": pull.get("merge_commit_sha")}}}}})

if method == "POST":
    with (root / "writes").open("a") as log:
        print(path, file=log)

if (root / "mock-comments").exists():
    if path == "/git/refs" and payload["ref"].startswith("refs/heads/"):
        respond({}, 403)
    if url == "https://api.github.com/graphql":
        if "viewer" in payload["query"]:
            viewer = {"data": {"viewer": {"login": "release-bot"}}}
            tracked("account", viewer) if tracker is not None else respond(viewer)
        if "issueOrPullRequest" in payload["query"]:
            number = str(payload["variables"]["number"])
            issue = tracker["issues"].get(number)
            if issue is None:
                tracked(f"issue {number}", {"data": None, "errors": [{"type": "NOT_FOUND"}]})
            events = [{"createdAt": issue["reopened"]}] if issue.get("reopened") else []
            tracked(f"issue {number}", {"data": {"repository": {"issueOrPullRequest": {
                "__typename": issue.get("type", "Issue"), "state": issue["state"].upper(),
                "repository": {"nameWithOwner": issue.get("repo", "org/repo")},
                "timelineItems": {"nodes": events}}}}})
        if tracker is not None:
            respond({"data": {"repository": {"pullRequest": {"id": "pr", "closingIssuesReferences": {
                "nodes": [], "pageInfo": {"hasNextPage": False}}}}}})
        if payload["variables"]["pr"] == 24:
            respond({}, 503)
        assert payload["variables"]["pr"] == 23
        issue = {"number": 42, "closed": True, "repository": {"nameWithOwner": "org/repo"},
                 "timelineItems": {"nodes": [{"closer": {"id": "pr23"}}]}}
        refs = {"nodes": [issue], "pageInfo": {"hasNextPage": False}}
        respond({"data": {"repository": {"pullRequest": {"id": "pr23", "closingIssuesReferences": refs}}}})
    if path.startswith("/commits/") and "/pulls?" in path:
        failure = root / "fail-pull-lookup"
        if failure.exists() and path.split("/")[2] == failure.read_text():
            respond({}, 503)
        associations = (root / "mock-comments").read_text()
        number = json.loads(associations).get(path.split("/")[2]) if associations else 23
        if number is None:
            respond([])
        if tracker is not None:
            pull = tracker["pulls"][str(number)]
            respond([{"number": number, "title": "Add feature", "body": pull["body"], "merged_at": pull["merged_at"],
                      "head": {"ref": "topic", "repo": {"full_name": "org/repo"}},
                      "base": {"ref": pull["base"], "repo": {"full_name": "org/repo"}}}])
        respond([{"number": number, "title": "Add feature", "merged_at": "yesterday",
                  "base": {"repo": {"full_name": "org/repo"}}}])
    if path.startswith("/pulls/") and "/commits?" in path:
        number = path.split("/")[2]
        page = int(parse_qs(urlsplit(url).query)["page"][0])
        messages = tracker["pulls"][number]["commits"][(page - 1) * 100:page * 100]
        tracked(f"commits {number}", [{"commit": {"message": message}} for message in messages])
    if path.startswith("/issues/") and method == "PATCH":
        assert payload == {"state": "closed", "state_reason": "completed"}
        close_issue(path.split("/")[2])
    if path.startswith("/issues/") and "/comments" in path:
        if tracker is not None and method == "POST" and f"comment {path.split('/')[2]}" in tracker["fail"]:
            tracked(f"comment {path.split('/')[2]}", {})
        file = root / ("comments-" + path.split("/")[2])
        comments = json.loads(file.read_text()) if file.exists() else []
        if method == "POST":
            if path.startswith("/issues/42/") and (root / "fail-comment").exists():
                respond({}, 503)
            comments.append({"id": len(comments) + 1, "user": {"login": "release-bot"}, **payload})
            file.write_text(json.dumps(comments))
        respond(comments)
associations = root / "pull-associations"
if associations.exists() and path.startswith("/commits/") and "/pulls?" in path:
    pulls = json.loads(associations.read_text()).get(path.split("/")[2], [])
    query = parse_qs(urlsplit(url).query)
    assert query["per_page"] == ["100"]
    page = int(query.get("page", ["1"])[0])
    pulls = pulls[(page - 1) * 100:page * 100]
    for pull in pulls:
        pull.pop("merge_commit_sha", None)
    respond(pulls)
if path.startswith("/issues/") and "/comments?" in path:
    respond([])
if path.startswith("/issues/") and path.removeprefix("/issues/").isdigit():
    respond({"labels":[]})
if not path:
    respond({"permissions": {"push": not (root / "read-only").exists()}})
fault_file = root / "signing-fault"
fault = fault_file.read_text() if fault_file.exists() else ""
if path == "/git/trees" and method == "POST":
    if fault == "tree":
        respond({"sha": "0" * 40}, 201)
    with tempfile.TemporaryDirectory() as scratch:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(scratch) / "index"))
        def index(*args):
            return subprocess.check_output(["git", "-C", root, *args], env=env, text=True).strip()
        index("read-tree", payload["base_tree"])
        for entry in payload["tree"]:
            assert entry["type"] == "blob"
            if "sha" in entry and entry["sha"] is None:
                index("update-index", "--force-remove", "--", entry["path"])
                continue
            blob = git("hash-object", "-w", "--stdin", data=entry["content"])
            index("update-index", "--add", "--cacheinfo", entry["mode"], blob, entry["path"])
        respond({"sha": index("write-tree")}, 201)
if path == "/git/commits" and method == "POST":
    assert set(payload) == {"tree", "parents", "message"}
    parent, = payload["parents"]
    app_file = root / "signing-app"
    app = app_file.read_text() if app_file.exists() else "41898282+github-actions"
    author = f"{app}[bot]@users.noreply.github.com"
    headers = (f'tree {payload["tree"]}\nparent {parent}\n'
               f'author {app.split("+")[1]}[bot] <{author}> 1700000000 +0000\n'
               'committer GitHub <noreply@github.com> 1700000000 +0000')
    signature = "-----BEGIN PGP SIGNATURE-----\n\nfixture\n-----END PGP SIGNATURE-----\n"
    body = "unexpected message" if fault == "message" else payload["message"]
    signed = headers + "\ngpgsig " + signature.replace("\n", "\n ") + "\n\n" + body
    oid = git("hash-object", "-t", "commit", "--stdin", data=signed)
    commit = {"sha": oid, "author": {"email": author}, "committer": {"email": "noreply@github.com"},
              "verification": {"verified": True, "reason": "valid", "signature": signature,
                               "payload": headers + "\n\n" + body}}
    if fault == "unsigned":
        commit["verification"].update(verified=False, reason="unsigned", signature=None)
    if fault == "author":
        commit["author"]["email"] = "another-bot@example.invalid"
    if fault == "object":
        commit["sha"] = "0" * 40
    (root / ("signature-" + oid)).write_text(json.dumps(commit))
    respond(commit, 201)
if path.startswith("/git/commits/") and method == "GET":
    record = root / ("signature-" + path.split("/")[-1])
    respond(json.loads(record.read_text()) if record.exists() else {}, 200 if record.exists() else 404)
body_file = root / "pull-body"
if path.startswith("/pulls") and method in ("POST", "PATCH") and "body" in payload:
    body_file.write_text(json.dumps(payload["body"]))
if path.startswith("/pulls?") or path == "/pulls" or (path.startswith("/pulls/") and method == "PATCH"):
    managed_body = json.loads(body_file.read_text()) if body_file.exists() else "Managed by bumpthis for main."
    if method == "POST":
        (root / "promotion-open").touch()
    if not (root / "promotion-open").exists():
        respond([])
    if not (root / "pull.json").exists():
        pr = {"number": 17, "title": "chore: release main", "body": managed_body,
              "state": "open", "head": {"ref": "bumpthis/release/main",
              "sha": git("rev-parse", "bumpthis/release/main"), "repo": {"full_name": "org/repo"}},
              "base": {"ref": "main"}}
        respond([pr] if method == "GET" else pr)
    pr = json.loads((root / "pull.json").read_text())
    pr.update(number=18, state="open", merged_at=None, body=managed_body)
    pr["head"]["sha"] = git("rev-parse", "bumpthis/release/main")
    respond([pr] if method == "GET" else pr)
if path in ("/pulls/17", "/pulls/18"):
    pr = json.loads((root / ("pull.json" if path == "/pulls/17" else "promotion.json")).read_text())
    if not gitea:
        pr.pop("merge_commit_sha", None)
    respond(pr)
if path.startswith("/git/ref/tags/"):
    ref = "refs/tags/" + path.removeprefix("/git/ref/tags/")
    if subprocess.run(["git", "-C", root, "show-ref", "--verify", "--quiet", ref]).returncode:
        respond({}, 404)
    respond({"object": {"type": git("cat-file", "-t", ref), "sha": git("rev-parse", ref)}})
if path == "/git/tags" and method == "POST":
    obj = ("object {object}\ntype {type}\ntag {tag}\n"
           "tagger Mock <mock@example.invalid> 1700000000 +0000\n\n{message}\n").format(**payload)
    respond({"sha": git("mktag", data=obj)})
if path.startswith("/git/tags/"):
    obj = git("cat-file", "-p", path.split("/")[-1]).splitlines()
    respond({"object": {"sha": obj[0].split()[1], "type": obj[1].split()[1]}})
if path == "/git/refs" and method == "POST":
    git("update-ref", payload["ref"], payload["sha"], "0" * 40)
    respond({}, 422 if (root / "conflict").exists() else 201)
def lagging(record):
    """Hide a new record from the first read after its creation."""
    marker = root / "read-lag" / record.name
    if not marker.parent.exists() or marker.exists():
        return False
    marker.touch()
    return True


if path.startswith("/releases?"):
    records = [json.loads(p.read_text()) for p in root.glob("release-*") if p.is_file() and not lagging(p)]
    respond(records if path.endswith("page=1") else [])
starter = root / "starter-name"
if path.startswith("/releases/assets/") and method == "DELETE":
    asset_id = int(path.split("/")[-1])
    asset = sorted((root / f"assets-{asset_id // 1000}").iterdir())[asset_id % 1000]
    assert asset.name == starter.read_text() and asset.stat().st_size == 0
    asset.unlink()
    starter.unlink()
    print("\n204", end="")
    sys.exit(0)
if path.startswith("/releases/") and "/assets?" in path:
    release_id = int(path.split("/")[2])
    directory = root / f"assets-{release_id}"
    assets = sorted(directory.iterdir()) if directory.exists() and path.endswith("page=1") else []
    respond([{"id": release_id * 1000 + i, "name": item.name, "size": item.stat().st_size,
              "state": "starter" if starter.exists() and starter.read_text() == item.name else "uploaded"} for i, item in enumerate(assets)])
if path.startswith("/releases/") and path.split("/")[-1].isdigit():
    for record_path in root.glob("release-*"):
        record = json.loads(record_path.read_text())
        if record["id"] == int(path.split("/")[-1]):
            if method == "PATCH":
                record.update(payload)
                record_path.write_text(json.dumps(record))
            respond(record)
    respond({}, 404)
if path.startswith("/releases/tags/"):
    record = root / ("release-" + path.split("/")[-1])
    if (root / "fail-release-lookup").exists():
        respond({}, 500)
    found = record.exists() and not lagging(record)
    if found and (root / "hide-drafts").exists():  # as GitHub does for this endpoint
        found = not json.loads(record.read_text()).get("draft")
    respond(json.loads(record.read_text()) if found else {}, 200 if found else 404)
if path == "/releases" and method == "POST":
    if (root / "interrupt").exists():
        respond({}, 503)
    release_id = len(list(root.glob("release-*"))) + 1
    record = {"id": release_id, "upload_url": f"https://uploads.github.com/repos/org/repo/releases/{release_id}/assets{{?name,label}}", "html_url": f"https://github.com/org/repo/releases/tag/{payload['tag_name']}", **payload}
    (root / ("release-" + payload["tag_name"])).write_text(json.dumps(record))
    if payload["tag_name"] == "v0.1.0" and (root / "overlap-publishers").exists():
        # The second publisher can observe the first record and create the final one.
        deadline = time.monotonic() + 60
        while not (root / "release-lib-v0.1.0").exists():
            if time.monotonic() >= deadline:
                raise TimeoutError("second publisher did not create the final record")
            time.sleep(0.02)
    if (root / "lost-create-response").exists():
        respond({}, 503)
    respond(record, 422 if (root / "conflict").exists() else 201)
respond({}, 500)
