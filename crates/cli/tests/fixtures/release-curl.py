#!/usr/bin/env python3
"""A local forge backed by a temporary Git repository and release records."""
import json
import subprocess
import sys
from pathlib import Path
from urllib.parse import unquote

root = Path(__file__).resolve().parent.parent
if "--url" in sys.argv and sys.argv[sys.argv.index("--url") + 1].startswith("https://crates.io/"):
    assert sys.argv[sys.argv.index("--url") + 1] == "https://crates.io/api/v1/crates/fixture-crate/0.1.0"
    record = root / "crate-record"
    print(record.read_text() if record.exists() else "{}")
    print(200 if record.exists() else 404, end="")
    sys.exit(0)

method = sys.argv[sys.argv.index("--request") + 1]
url = sys.argv[sys.argv.index("--url") + 1]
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

if not path:
    respond({"permissions": {"push": not (root / "read-only").exists()}})
if path.startswith("/pulls?") or path == "/pulls":
    if method == "POST":
        (root / "promotion-open").touch()
    if not (root / "promotion-open").exists():
        respond([])
    pr = json.loads((root / "pull.json").read_text())
    pr.update(number=18, state="open", merged_at=None)
    pr["head"]["sha"] = git("rev-parse", "bumpthis/release/main")
    respond(pr if method == "POST" else [pr])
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
if path.startswith("/releases/tags/"):
    record = root / ("release-" + path.split("/")[-1])
    respond(json.loads(record.read_text()) if record.exists() else {}, 200 if record.exists() else 404)
if path == "/releases" and method == "POST":
    if (root / "interrupt").exists():
        respond({}, 503)
    record = {"id": 1, "html_url": f"https://github.com/org/repo/releases/tag/{payload['tag_name']}", **payload}
    (root / ("release-" + payload["tag_name"])).write_text(json.dumps(record))
    if (root / "lost-create-response").exists():
        respond({}, 503)
    respond(record, 422 if (root / "conflict").exists() else 201)
respond({}, 500)
