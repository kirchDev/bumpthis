"""Exercise the metadata delivered with an independently versioned Bitbucket pipe."""

from contextlib import chdir
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "bitbucket"))
import release_metadata


def yaml_document(contents):
    return json.loads(subprocess.check_output([
        "node", "--input-type=module", "-e",
        "import {parse} from 'yaml'; import {readFileSync} from 'node:fs'; "
        "console.log(JSON.stringify(parse(readFileSync(0, 'utf8'))));",
    ], cwd=ROOT, input=contents))


class ReleaseAssets:
    """Only the GitHub release API boundary is mocked. Git reads the local repository."""

    def __init__(self, tag, *, draft=False):
        self.tag = self.response_tag = tag
        self.draft = draft
        self.files = {}
        self.uploads = []
        self.requests = []
        self.check_output = subprocess.check_output

    def command(self, args, **kwargs):
        if args[0] != "gh":
            return self.check_output(args, **kwargs)
        self.requests.append(args)
        if args == ["gh", "api", f"repos/kirchDev/bumpthis/releases/tags/{self.tag}"]:
            assets = [{"name": name, "state": "uploaded", "digest": "sha256:" + hashlib.sha256(data).hexdigest()}
                      for name, data in self.files.items()]
            return json.dumps({"tag_name": self.response_tag, "draft": self.draft, "assets": assets}).encode()
        if args[:6] != ["gh", "release", "upload", self.tag, "--repo", "kirchDev/bumpthis"]:
            raise AssertionError(f"Unexpected command: {args}")
        for path in args[6:]:
            if path.name in self.files:
                raise AssertionError(f"Attempted to overwrite {path.name}")
            self.files[path.name] = path.read_bytes()
            self.uploads.append(path.name)
        return b""


class BitbucketRelease(unittest.TestCase):
    def test_release_report_drives_metadata_and_direct_consumer_reference(self):
        for version, image_tag in [("0.1.0", "0.1.0"), ("2.1.0-rc.3+build.4", "2.1.0-rc.3_build.4")]:
            with self.subTest(version=version), tempfile.TemporaryDirectory() as tmp, chdir(tmp):
                repo = Path(tmp)
                git_env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")

                def git(*args):
                    return subprocess.check_output(["git", "-c", "user.name=Tester", "-c",
                        "user.email=t@example.invalid", *args], env=git_env, text=True).strip()

                git("init", "-q", "--template=")
                (repo / "crates/cli").mkdir(parents=True)
                (repo / "crates/cli/Cargo.toml").write_text('[package]\nname="bumpthis"\nversion="1.3.2"\n')
                git("add", ".")
                git("commit", "-qm", "feat: CLI")
                git("tag", "-am", "released CLI", "v1.3.2")
                for name in ["pipe.yml", "examples/bitbucket/bitbucket-pipelines.yml"]:
                    (repo / name).parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy(ROOT / name, repo / name)
                (repo / "bitbucket").mkdir()
                (repo / "bitbucket/pyproject.toml").write_text(
                    f'[project]\nname="bumpthis-bitbucket"\nversion="{version}"\n')
                git("add", ".")
                git("commit", "-qm", "feat: pipe")
                commit = git("rev-parse", "HEAD")
                tag = "bumpthis-bitbucket-v" + version
                git("tag", "-am", "released pipe", tag)
                (repo / "pipe.yml").write_text("image: local-dirty-image\n")
                release = ReleaseAssets(tag)
                data = {"commit": commit, "tags": ["bumpthis-woodpecker-v1.2.3"]}
                report = {"schemaVersion": 1, "command": "release", "ok": True, "data": data}
                with patch("subprocess.check_output", side_effect=release.command):
                    release_metadata.deliver(report)
                    self.assertEqual(release.requests, [])
                    data["tags"] = ["bumpthis-bitbucket-v9.9.9"]
                    with self.assertRaises(ValueError):
                        release_metadata.deliver(report)
                    self.assertEqual(release.requests, [])
                    data["tags"] = [tag]
                    release_metadata.deliver(report)
                    release_metadata.deliver(report)
                self.assertCountEqual(release.uploads, ["pipe.yml", "bitbucket-pipelines.yml"])
                image = "ghcr.io/kirchdev/bumpthis-bitbucket:" + image_tag
                self.assertEqual(yaml_document(release.files["pipe.yml"])["image"], image)
                pipeline = yaml_document(release.files["bitbucket-pipelines.yml"])
                call, = pipeline["pipelines"]["default"][0]["step"]["script"]
                self.assertEqual(call["pipe"], "docker://" + image)

    def test_partial_delivery_resumes_and_conflicts_fail_before_upload(self):
        tag = "bumpthis-bitbucket-v1.2.3"
        files = {"pipe.yml": b"metadata", "bitbucket-pipelines.yml": b"consumer"}
        for state in ["partial", "conflict", "wrong tag", "draft"]:
            with self.subTest(state=state):
                release = ReleaseAssets(tag, draft=state == "draft")
                if state in ("partial", "conflict"):
                    release.files["bitbucket-pipelines.yml"] = b"consumer" if state == "partial" else b"other"
                if state == "wrong tag":
                    release.response_tag = "v1.2.3"
                with patch("subprocess.check_output", side_effect=release.command):
                    if state == "partial":
                        release_metadata.publish_assets(tag, files)
                        self.assertEqual(release.uploads, ["pipe.yml"])
                        self.assertEqual(release.files, files)
                    else:
                        with self.assertRaises(ValueError):
                            release_metadata.publish_assets(tag, files)
                        self.assertEqual(release.uploads, [])

    def test_metadata_job_follows_the_two_adapter_image_matrix(self):
        jobs = yaml_document((ROOT / ".github/workflows/release.yml").read_bytes())["jobs"]
        self.assertCountEqual(jobs["adapter-images"]["strategy"]["matrix"]["adapter"], ["bitbucket", "woodpecker"])
        delivery = jobs["bitbucket-metadata"]
        self.assertCountEqual(delivery["needs"], ["release", "adapter-images"])
        self.assertIn("needs.adapter-images.result == 'success'", delivery["if"])
        self.assertEqual(delivery["permissions"], {"contents": "write"})
