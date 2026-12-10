"""Exercise the PyPI build protocol with a local packaging frontend."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

FIXTURES = Path(__file__).resolve().parent
PLUGIN = FIXTURES.parents[4] / "plugins" / "pypi.py"


class BuildTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.project = Path(tmp.name) / "project"
        self.artifacts = Path(tmp.name) / "artifacts"
        self.project.mkdir()
        self.artifacts.mkdir()

    def build(self, name="example", version="1.0.0", metadata="", target_version=None):
        (self.project / "pyproject.toml").write_text(
            f'[project]\nname="{name}"\nversion="{target_version or version}"\n' + metadata)
        message = {"protocol": 1, "input": {"action": "build", "name": name, "version": version,
                   "project": str(self.project), "artifacts": str(self.artifacts)}}
        if target_version is not None:
            message["input"]["targetVersion"] = target_version
        return subprocess.run([sys.executable, "-B", str(PLUGIN)], input=json.dumps(message),
                              env=dict(os.environ, PYTHONPATH=str(FIXTURES)), capture_output=True, text=True)

    def test_build_uses_the_hosts_rendered_candidate(self):
        result = self.build(version="1.0.0-canary.2", target_version="1.0.0rc2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((self.artifacts / "example-1.0.0rc2.tar.gz").exists())

    def test_external_link_is_rejected_before_packaging(self):
        outside = self.project.parent / "outside"
        outside.write_text("machine-local bytes")
        try:
            (self.project / "link").symlink_to(outside)
        except OSError as error:
            if os.name == "nt" and error.winerror == 1314:
                self.skipTest("symlink privilege unavailable")
            raise
        result = self.build()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("outside", result.stderr)
        self.assertEqual(list(self.artifacts.iterdir()), [])

    def test_wheel_identity_and_tags(self):
        for name, tags, valid in [("zope.interface", "1-py2.py3-none-any", True),
                                  ("example", "broken", False)]:
            with self.subTest(name=name, tags=tags):
                for file in self.artifacts.iterdir():
                    file.unlink()
                result = self.build(name=name, metadata=f'[tool.fixture]\ntags="{tags}"')
                self.assertEqual(result.returncode == 0, valid, result.stderr)

    def test_build_preserves_python_requirements_and_translates_nightly(self):
        requirements = ["helper===1.2.3-rc.1", "helper==1.2.3-rc.1.post1",
                        "helper==1.2.3-rc.1", "internal~=1.2.3-nightly.20260308.2"]
        expected = [*requirements[:3], "internal~=1.2.3.dev22026030800000002"]
        result = self.build(metadata=f"dependencies={json.dumps(requirements)}\n"
                                     f"[tool.fixture]\nexpected={json.dumps(expected)}")
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
