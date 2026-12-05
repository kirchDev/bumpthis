"""Rehearse release selection and image publication with local Git and registry fixtures."""

from itertools import product
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
PUBLISHER = SCRIPTS / "adapter_release.py"


class ReleaseSelection(unittest.TestCase):
    def test_selects_only_the_verified_plugin_and_pins_the_cli_at_its_commit(self):
        for case in ("plugin only", "combined", "cli only", "wrong version", "lightweight",
                     "wrong commit", "missing CLI release", "failed report"):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as tmp:
                repo = Path(tmp)
                env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")

                def git(*args):
                    return subprocess.check_output(["git", "-c", "user.name=CI", "-c",
                        "user.email=ci@example.org", *args], cwd=repo, env=env, text=True).strip()

                git("init", "-q", "--template=")
                (repo / "crates/cli").mkdir(parents=True)
                (repo / "crates/cli/Cargo.toml").write_text('[package]\nname="bumpthis"\nversion="2.3.4"\n')
                git("add", ".")
                git("commit", "-qm", "feat: CLI")
                if case not in ("combined", "missing CLI release"):
                    git("tag", "-am", "cli", "v2.3.4")
                (repo / "woodpecker").mkdir()
                (repo / "woodpecker/pyproject.toml").write_text(
                    '[project]\nname="bumpthis-woodpecker"\nversion="1.2.0"\n')
                git("add", ".")
                git("commit", "-qm", "feat: plugin")
                commit = git("rev-parse", "HEAD")
                tag = "bumpthis-woodpecker-v" + ("1.3.0" if case == "wrong version" else "1.2.0")
                if case == "lightweight":
                    git("tag", tag)
                else:
                    git("tag", "-am", "plugin", tag, "HEAD~" if case == "wrong commit" else commit)
                if case == "combined":
                    git("tag", "-am", "cli", "v2.3.4")
                tags = {"cli only": ["v2.3.4"], "combined": ["v2.3.4", tag]}.get(case, [tag])
                report = {"schemaVersion": 1, "command": "release", "ok": case != "failed report",
                          "data": {"commit": commit, "tags": tags}}
                result = subprocess.run([sys.executable, "-B", PUBLISHER, "select", "woodpecker"], cwd=repo, env=env,
                                        input=json.dumps(report), capture_output=True, text=True)
                if case == "cli only":
                    self.assertEqual((result.returncode, result.stdout.strip()), (0, ""))
                elif case in ("combined", "plugin only"):
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout.splitlines(), [
                        "adapter-version=1.2.0", "cli-tag=v2.3.4",
                        "adapter-tag=bumpthis-woodpecker-v1.2.0", "release-commit=" + commit,
                    ])
                else:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertEqual(result.stdout, "")


class ImagePublication(unittest.TestCase):
    def test_build_and_retry_bind_both_platforms_to_the_release_and_cli_index(self):
        from unittest.mock import patch
        from test_release_image import Registry, index
        import adapter_release as release
        from release_image import content_digest

        version, cli_tag, commit = "1.2.0", "v2.3.4", "a" * 40
        cli = Registry()
        base = cli.store(index("2.3.4"))
        cli.tag(base, "2.3.4")
        states = ("new", "retry", "no arm64", "wrong pin", "wrong source", "wrong base")
        for adapter, state in product(("woodpecker", "bitbucket"), states):
            with self.subTest(adapter=adapter, state=state), tempfile.TemporaryDirectory() as tmp:
                registry = Registry()
                raw = index(version, ("amd64",) if state == "no arm64" else ("amd64", "arm64"))
                digest = registry.store(raw)
                if state != "new":
                    registry.tag(digest, version)
                    registry.writes.clear()

                def docker(args, **kwargs):
                    self.assertEqual(state, "new")
                    self.assertEqual(args[:3], ["docker", "buildx", "build"])
                    self.assertIn("linux/amd64,linux/arm64", args)
                    self.assertIn("CLI_IMAGE_REF=ghcr.io/kirchdev/bumpthis@" + base, args)
                    self.assertIn("CLI_IMAGE_TAG=2.3.4", args)
                    self.assertIn("ADAPTER_VERSION=1.2.0", args)
                    self.assertIn("RELEASE_COMMIT=" + commit, args)
                    self.assertIn("CLI_INDEX_DIGEST=" + base, args)
                    self.assertEqual(args[args.index("--file") + 1], Path(tmp) / adapter / "Dockerfile")
                    self.assertIn(f"type=image,name=ghcr.io/kirchdev/bumpthis-{adapter},"
                                  "push-by-digest=true,push=true,oci-mediatypes=true", args)
                    Path(args[args.index("--metadata-file") + 1]).write_text(
                        json.dumps({"containerimage.digest": digest}))

                checked = []
                def config(args):
                    self.assertEqual(args[:3], ["skopeo", "inspect", "--config"])
                    arch = next(arch for arch in ("amd64", "arm64") if args[3] ==
                                f"docker://ghcr.io/kirchdev/bumpthis-{adapter}@" + content_digest(arch.encode()))
                    checked.append(arch)
                    return json.dumps({"architecture": arch, "os": "linux", "config": {"Labels": {
                        "org.opencontainers.image.version": version,
                        "org.opencontainers.image.revision": "b" * 40 if state == "wrong source" else commit,
                        "io.kirchdev.bumpthis.cli-tag": "v1.0.0" if state == "wrong pin" else cli_tag,
                        "io.kirchdev.bumpthis.cli-index": "sha256:" + "0" * 64 if state == "wrong base" else base,
                    }}})

                with patch("subprocess.run", side_effect=docker), patch("subprocess.check_output", side_effect=config):
                    args = (adapter, version, cli_tag, commit, Path(tmp), cli, registry)
                    if state in ("new", "retry"):
                        self.assertEqual(release.publish_image(*args), digest)
                        self.assertCountEqual(checked, ["amd64", "arm64"])
                    else:
                        with self.assertRaises(ValueError):
                            release.publish_image(*args)
                self.assertEqual(registry.writes, [version] if state == "new" else [])
