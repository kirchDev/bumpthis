"""Calculate from a base checkout or publish its result using PR metadata alone."""

from html import escape
import json
import os
from pathlib import Path
import subprocess
import sys
from urllib.error import HTTPError
from urllib.request import Request, urlopen

MARKER = "<!-- bumpthis:pr-preview -->"
CONTEXT = "bumpthis / PR title"


def api(path, method="GET", data=None):
    url = f"{os.environ['GITHUB_API_URL']}/repos/{os.environ['GITHUB_REPOSITORY']}/{path}"
    request = Request(url, method=method, headers={
        "Authorization": f"Bearer {os.environ['GITHUB_TOKEN']}",
        "Accept": "application/vnd.github+json",
        "Content-Type": "application/json",
    }, data=json.dumps(data).encode() if data is not None else None)
    with urlopen(request, timeout=30) as response:
        return json.load(response)


def current(api, expected):
    live = api(f"pulls/{expected['number']}")
    if (live["state"] == "open" and live["base"]["sha"] == expected["base"]["sha"]
            and live["base"]["ref"] == expected["base"]["ref"]
            and live["head"]["sha"] == expected["head"]["sha"]
            and live["title"] == expected["title"]):
        return live
    return None


def pages(api, path):
    page = 1
    while True:
        rows = api(f"{path}?per_page=100&page={page}")
        yield from rows
        if len(rows) < 100:
            return
        page += 1


def calculate(api, expected):
    live = current(api, expected)
    if live is None:
        return None
    base = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    if base != live["base"]["sha"]:
        raise ValueError("checked-out revision differs from PR base")
    files = list(pages(api, f"pulls/{expected['number']}/files"))
    if not current(api, expected):
        return None
    complete = len(files) == live["changed_files"]
    # An empty path selection still checks the title against the base configuration.
    paths = ({file[key] for file in files for key in ("filename", "previous_filename") if key in file}
             if complete else set())
    result = subprocess.run(
        ["bumpthis", "impact", "--json", "--branch=" + live["base"]["ref"]],
        input=json.dumps({"message": expected["title"], "paths": sorted(paths)}),
        stdout=subprocess.PIPE, text=True,
    )
    document = json.loads(result.stdout)
    if document["command"] != "impact" or document["schemaVersion"] != 1:
        raise ValueError("expected a version 1 impact result")
    if result.returncode or not document["ok"]:
        code = document["error"]["code"]
        if code in ("lint.invalid_message", "lint.unknown_type"):
            return {"state": "failure", "summary":
                    "The title fails Conventional Commit lint. Edit it and the preview will refresh."}
        return {"state": "error", "summary": f"Preview unavailable (<code>{escape(code)}</code>)."}
    if not complete:
        return {"state": "success", "summary":
                "Title passes. Forecast unavailable because GitHub returned an incomplete changed-file list."}
    rows = []
    for row in document["data"]["components"]:
        version = row["afterNextVersion"]
        forecast = (f"next version {version} (title bump: {row['bump']})" if version
                    else "No release pending")
        rows.append(f"- <code>{escape(row['name'])}</code>: {forecast}")
    summary = "\n".join(rows) or "No configured component is affected."
    # Leave room for the assumption and marker inside GitHub's comment limit.
    if len(summary) > 60000:
        summary = summary[:60000].rsplit("\n", 1)[0] + "\n… (additional components omitted)"
    return {"state": "success", "summary": summary}


def write(api, denied, operation, path, method, data):
    try:
        api(path, method, data)
    except HTTPError as error:
        if error.code not in (401, 403) or error.headers.get("X-RateLimit-Remaining") == "0":
            raise
        error.close()
        denied.append(operation)


def publish(api, expected, report):
    denied = []
    if not current(api, expected):
        return "stale"
    number = expected["number"]
    comments = f"issues/{number}/comments"
    owned = next((comment for comment in pages(api, comments)
                  if comment["user"]["type"] == "Bot"
                  and comment["user"]["login"] == "github-actions[bot]"
                  and comment["body"].startswith(MARKER + "\n")), None)
    body = (f"{MARKER}\nAssuming one squash commit with the current PR title on base "
            f"`{expected['base']['sha'][:12]}`, using the PR’s changed paths.\n\n"
            + report["summary"])
    if not current(api, expected):
        return "stale"
    if owned:
        if owned["body"] != body:
            write(api, denied, "comment", f"issues/comments/{owned['id']}", "PATCH", {"body": body})
    else:
        write(api, denied, "comment", comments, "POST", {"body": body})
    if not current(api, expected):
        return "stale"
    descriptions = {"success": "PR title passes bumpthis lint", "failure": "Invalid PR title",
                    "error": "Unable to evaluate the PR preview"}
    write(api, denied, "title status", f"statuses/{expected['head']['sha']}", "POST", {
        "context": CONTEXT, "state": report["state"], "description": descriptions[report["state"]],
    })
    return "missing write permission for " + ", ".join(denied) if denied else "delivered"


def main(mode):
    with open(os.environ["GITHUB_EVENT_PATH"], encoding="utf-8") as event:
        expected = json.load(event)["pull_request"]
    if mode == "calculate":
        report = calculate(api, expected)
        if report is None:
            return "stale"
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
            print("report=" + json.dumps(report), file=output)
        return "calculated"
    if mode == "publish":
        return publish(api, expected, json.loads(os.environ["PREVIEW_REPORT"]))
    raise ValueError("expected calculate or publish")


if __name__ == "__main__":
    outcome = main(sys.argv[1])
    print(f"PR preview: {outcome}")
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a", encoding="utf-8") as summary:
        print(f"PR preview: {outcome}", file=summary)
