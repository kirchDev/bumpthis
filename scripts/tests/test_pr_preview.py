"""PR preview delivery against an in-memory GitHub REST fixture."""

from copy import deepcopy
from pathlib import Path
import runpy
import unittest

PREVIEW = Path(__file__).resolve().parents[1] / "pr-preview.py"
PR = {
    "number": 43, "state": "open", "title": "feat: search", "changed_files": 2,
    "base": {"sha": "a" * 40, "ref": "dev"}, "head": {"sha": "b" * 40},
}
REPORT = {"state": "success", "summary": "api triggers 1.4.0 (minor)"}


class Forge:
    def __init__(self):
        self.pr = deepcopy(PR)
        self.comments = []
        self.statuses = []
        self.writes = []

    def __call__(self, path, method="GET", data=None):
        if method != "GET":
            self.writes.append((method, path))
        if path == "pulls/43":
            return self.pr
        if path.startswith("issues/43/comments?"):
            return self.comments
        if path == "issues/43/comments" and method == "POST":
            self.comments.append({"id": 11, "user": {"login": "github-actions[bot]", "type": "Bot"}, **data})
        elif path == "issues/comments/11" and method == "PATCH":
            self.comments[-1].update(data)
        elif path == "statuses/" + PR["head"]["sha"] and method == "POST":
            self.statuses.append(data)
        else:
            raise AssertionError((method, path))


class PreviewTest(unittest.TestCase):
    def test_title_edits_update_the_owned_comment_and_named_status(self):
        publish = runpy.run_path(str(PREVIEW))["publish"]
        forge = Forge()
        forge.comments.append({"id": 6, "user": {"login": "octocat", "type": "User"},
                               "body": "<!-- bumpthis:pr-preview -->\nmanual"})
        for title, report in [("feat: search", REPORT), ("new title", {
            "state": "failure", "summary": "Invalid pull request title."})]:
            with self.subTest(title=title):
                forge.pr["title"] = title
                self.assertEqual(publish(forge, deepcopy(forge.pr), report), "delivered")
                self.assertEqual(len(forge.comments), 2)
                self.assertIn(report["summary"], forge.comments[1]["body"])
                self.assertIn("squash", forge.comments[1]["body"])
                self.assertEqual(forge.statuses[-1]["context"], "bumpthis / PR title")
                self.assertEqual(forge.statuses[-1]["state"], report["state"])
        self.assertIn(("PATCH", "issues/comments/11"), forge.writes)

    def test_stale_runs_and_permission_outcomes(self):
        from urllib.error import HTTPError

        publish = runpy.run_path(str(PREVIEW))["publish"]
        for field in ("base", "head", "title", "state"):
            with self.subTest(field=field):
                forge = Forge()
                if field in ("base", "head"):
                    forge.pr[field]["sha"] = "c" * 40
                else:
                    forge.pr[field] = "changed"
                self.assertEqual(publish(forge, PR, REPORT), "stale")
                self.assertEqual(forge.writes, [])

        for denied in ("comment", "status", "both"):
            with self.subTest(denied=denied):
                forge = Forge()
                def limited(path, method="GET", data=None):
                    operation = "status" if path.startswith("statuses/") else "comment"
                    if method == "POST" and denied in (operation, "both"):
                        raise HTTPError(path, 403, "Resource not accessible", {}, None)
                    return forge(path, method, data)

                outcome = publish(limited, PR, REPORT)
                self.assertIn("permission", outcome)
                self.assertEqual(bool(forge.statuses), denied == "comment")
                self.assertEqual(bool(forge.comments), denied == "status")

    def test_metadata_change_before_status_skips_its_write(self):
        publish = runpy.run_path(str(PREVIEW))["publish"]
        forge = Forge()
        def move(path, method="GET", data=None):
            result = forge(path, method, data)
            if method == "POST":
                forge.pr["title"] = "fix: updated"
            return result
        self.assertEqual(publish(move, PR, REPORT), "stale")
        self.assertEqual(forge.statuses, [])
