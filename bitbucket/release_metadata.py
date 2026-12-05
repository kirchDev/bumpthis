"""Render pipe metadata and the consumer pipeline from the verified release commit."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from adapter_release import component_name, select
from release_image import content_digest

IMAGE = b"ghcr.io/kirchdev/bumpthis-bitbucket:"
VERSION = b"@PIPE_VERSION@"
HEADER = b"# Source template. Use the rendered file from the Bitbucket pipe release.\n"


def render(commit, version):
    files = {}
    for path, instruction in [("pipe.yml", b"image: "),
                              ("examples/bitbucket/bitbucket-pipelines.yml", b"- pipe: docker://")]:
        source = subprocess.check_output(["git", "--no-replace-objects", "cat-file", "blob", f"{commit}:{path}"])
        line = instruction + IMAGE + VERSION
        if (not source.startswith(HEADER) or source.count(VERSION) != 1
                or line not in (row.lstrip() for row in source.splitlines())):
            raise ValueError(f"Expected a single versioned pipe image template in {path}")
        image_tag = version.replace("+", "_").encode()
        files[Path(path).name] = source.removeprefix(HEADER).replace(VERSION, image_tag)
    return files


def missing_assets(tag, files):
    release = json.loads(subprocess.check_output(["gh", "api", f"repos/kirchDev/bumpthis/releases/tags/{tag}"]))
    if release["tag_name"] != tag or release["draft"] is not False:
        raise ValueError(f"Expected a published release for {tag}")
    missing = []
    for name, data in files.items():
        matches = [asset for asset in release["assets"] if asset["name"] == name]
        if not matches:
            missing.append(name)
            continue
        digest = content_digest(data)
        if len(matches) != 1 or matches[0]["state"] != "uploaded" or matches[0]["digest"] != digest:
            raise ValueError(f"Existing asset {name} differs from the verified {tag} metadata")
    return missing


def publish_assets(tag, files):
    missing = missing_assets(tag, files)
    if not missing:
        return
    with tempfile.TemporaryDirectory() as tmp:
        paths = []
        for name in missing:
            path = Path(tmp) / name
            path.write_bytes(files[name])
            paths.append(path)
        subprocess.check_output(["gh", "release", "upload", tag, "--repo", "kirchDev/bumpthis", *paths])
    if missing_assets(tag, files):
        raise ValueError(f"Incomplete Bitbucket pipe metadata on {tag}")


def deliver(report):
    selected = select("bitbucket", report)
    if selected is not None:
        version, _, commit = selected
        publish_assets(f"{component_name('bitbucket')}-v{version}", render(commit, version))


if __name__ == "__main__":
    deliver(json.load(sys.stdin))
