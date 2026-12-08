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
if "--url" in sys.argv and sys.argv[sys.argv.index("--url") + 1].startswith("https://crates.io/"):
    assert sys.argv[sys.argv.index("--url") + 1] == "https://crates.io/api/v1/crates/fixture-crate/0.1.0"
    record = root / "crate-record"
    print(record.read_text() if record.exists() else "{}")
    print(200 if record.exists() else 404, end="")
    sys.exit(0)

method = sys.argv[sys.argv.index("--request") + 1]
url = sys.argv[sys.argv.index("--url") + 1]
if "--output" in sys.argv:
    parts = urlsplit(url)
    if method == "POST":
        assert parts.hostname == "uploads.github.com"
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
        assets = sorted((root / ("assets-" + str(asset_id // 1000))).iterdir())
        Path(sys.argv[sys.argv.index("--output") + 1]).write_bytes(assets[asset_id % 1000].read_bytes())
        print("200", end="")
    sys.exit(0)
path = unquote(url.removeprefix("https://api.github.com/repos/org/repo"))
payload = {}
for line in sys.stdin:
    if line.startswith("data-binary = "):
        payload = json.loads(json.loads(line.removeprefix("data-binary = ")))

def git(*args, data=None):
    return subprocess.check_output(["git", "-C", root, *args], input=data, text=True).strip()

def respond(value, status=200):
    print(json.dumps(value))
    print(status, end="")
    sys.exit(0)

if method == "POST":
    with (root / "writes").open("a") as log:
        print(path, file=log)

if (root / "mock-comments").exists():
    if path == "/git/refs" and payload["ref"].startswith("refs/heads/"):
        respond({}, 403)
    if url == "https://api.github.com/graphql":
        if "viewer" in payload["query"]:
            respond({"data": {"viewer": {"login": "release-bot"}}})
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
        respond([{"number": number, "title": "Add feature", "merged_at": "yesterday",
                  "base": {"repo": {"full_name": "org/repo"}}}])
    if path.startswith("/issues/") and "/comments" in path:
        file = root / ("comments-" + path.split("/")[2])
        comments = json.loads(file.read_text()) if file.exists() else []
        if method == "POST":
            if path.startswith("/issues/42/") and (root / "fail-comment").exists():
                respond({}, 503)
            comments.append({"id": len(comments) + 1, "user": {"login": "release-bot"}, **payload})
            file.write_text(json.dumps(comments))
        respond(comments)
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
if path == "/pulls/18":
    respond(json.loads((root / "promotion.json").read_text()))
if path == "/pulls/17":
    respond(json.loads((root / "pull.json").read_text()))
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
    found = record.exists() and not lagging(record)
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
