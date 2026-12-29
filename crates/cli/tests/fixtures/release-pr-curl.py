"""GitHub pull-request preparation before the release API takes over."""
import json
import os
import subprocess
import sys
from pathlib import Path

root = Path(__file__).resolve().parent.parent
method = sys.argv[sys.argv.index("--request") + 1]
url = sys.argv[sys.argv.index("--url") + 1]
payload = sys.stdin.read().rstrip("\n")
body_file = root / "pull-body"


def store_body():
    with body_file.open("w") as body:
        for line in payload.split("\n"):
            if line.startswith("data-binary = "):
                data = json.loads(json.loads(line.removeprefix("data-binary = ")))
                json.dump(data["body"], body)


def pull(state):
    ref = "bumpthis/release/main"
    try:
        sha = subprocess.check_output(["git", "-C", root, "rev-parse", "refs/heads/" + ref]).decode().strip()
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
    lag = root / "lag-from"
    if lag.is_file() and sha != (old := lag.read_text().rstrip("\n")):
        stale = root / "stale-reads"
        reads = int(stale.read_text())
        if reads > 0:
            sha = old
            stale.write_bytes(f"{reads - 1}\n".encode())
    title = "chore: release main"
    edited = root / "edited-title"
    if edited.is_file():
        title = "Hand-edited release"
        edited.unlink()
    body = body_file.read_text().rstrip("\n") if body_file.is_file() else '"Managed by bumpthis for main."'
    return (f'{{"number":17,"title":"{title}","body":{body},"state":"{state}",'
            f'"head":{{"ref":"{ref}","sha":"{sha}","repo":{{"full_name":"org/repo"}}}},'
            '"base":{"ref":"main"}}')


status = 200
if method == "POST" and url == "https://api.github.com/graphql":
    result = '{"data":{"viewer":{"login":"release-bot"}}}'
elif method == "GET" and url == "https://api.github.com/repos/org/repo":
    result = '{"permissions":{"push":true}}'
elif method == "GET" and "/issues/17/comments?" in url:
    comments = root / "comments.json"
    result = comments.read_bytes().decode() if comments.is_file() else "[]"
elif method == "POST" and url.endswith("/issues/17/comments"):
    with (root / "replies").open("a", newline="\n") as replies:
        # Git for Windows echoes literally. Unix shells differ on escapes.
        if os.name == "nt" or "\\\\" not in payload:
            print(payload, file=replies)
        else:
            subprocess.run(["/bin/sh", "-c", 'echo "$payload"'], env={"payload": payload},
                           stdout=replies, check=True)
    result = "{}"
elif method == "GET" and url.endswith("/issues/17"):
    labels = root / "labels.json"
    result = labels.read_bytes().decode() if labels.is_file() else '{"labels":[]}'
elif method == "GET" and url.endswith("/collaborators/writer/permission"):
    result = '{"permission":"write"}'
elif method == "GET" and url.endswith("/collaborators/unknown/permission"):
    result, status = "{}", 403
elif method == "GET" and url.endswith("/collaborators/reader/permission"):
    result = '{"permission":"read"}'
elif method == "GET" and "/pulls?" in url:
    print("[", end="")
    opened = (root / "creates").is_file() and not (root / "closed").is_file()
    result = (pull("open") if opened else "") + "]"
elif method == "POST" and url.endswith("/pulls"):
    failed = root / "fail-create"
    if failed.exists():
        failed.replace(root / "interrupted")
        result, status = "{}", 503
    else:
        with (root / "creates").open("a", newline="\n") as creates:
            print("create", file=creates)
        store_body()
        result = pull("open")
elif method == "PATCH" and url.endswith("/pulls/17"):
    if "closed" in payload:
        (root / "closed").touch()
        result = pull("closed")
    else:
        store_body()
        result = pull("open")
else:
    sys.exit(1)
print(result, end=f"\n{status}")
