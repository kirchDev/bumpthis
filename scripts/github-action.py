"""Install the selected bumpthis release and run it in the caller's checkout."""

import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import shlex
import subprocess
import sys
import tarfile
import tempfile
from urllib.parse import urlsplit
from urllib.request import urlopen

UPSTREAM_ASSETS = "https://github.com/kirchDev/bumpthis/releases/download"


def action_file(name):
    for prefix in ("GITHUB", "FORGEJO", "GITEA"):
        if path := os.environ.get(f"{prefix}_{name}"):
            return path
    raise ValueError(f"runner did not provide an Actions {name} file")


def install():
    system = os.environ.get("RUNNER_OS") or platform.system()
    machine = os.environ.get("RUNNER_ARCH") or platform.machine()
    arch = {"x64": "x86_64", "amd64": "x86_64", "x86_64": "x86_64",
            "arm64": "aarch64", "aarch64": "aarch64"}.get(machine.lower())
    if system.lower() != "linux" or arch is None:
        raise ValueError(f"unsupported runner {system}/{machine}; use Linux X64 or ARM64")

    tag = os.environ["BUMPTHIS_VERSION"]
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?(?:\+[A-Za-z0-9.-]+)?", tag):
        raise ValueError("version must be an exact CLI release tag such as v1.2.3")
    asset = f"bumpthis-{arch}-unknown-linux-musl.tar.gz"
    asset_base = os.environ.get("BUMPTHIS_ASSET_BASE_URL") or UPSTREAM_ASSETS
    url = urlsplit(asset_base)
    if (url.scheme != "https" or not url.hostname or url.username is not None
            or "?" in asset_base or "#" in asset_base):
        raise ValueError("asset-base-url must be an HTTPS directory URL without credentials, query or fragment")
    base = f"{asset_base.rstrip('/')}/{tag}"
    with urlopen(f"{base}/SHA256SUMS") as response:
        sums = response.read().decode("utf-8").splitlines()
    entry = re.compile(rf"([0-9a-fA-F]{{64}}) [ *]{re.escape(asset)}")
    hashes = [match[1].lower() for line in sums if (match := entry.fullmatch(line))]
    if len(hashes) != 1:
        raise ValueError(f"expected one SHA256SUMS entry for {asset}")
    with urlopen(f"{base}/{asset}") as response:
        archive = response.read()
    if hashlib.sha256(archive).hexdigest() != hashes[0]:
        raise ValueError(f"SHA256SUMS mismatch for {asset}")

    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as tar:
        member = tar.getmember("bumpthis")
        if not member.isfile():
            raise ValueError(f"{asset} must contain a regular file named bumpthis")
        directory = Path(tempfile.mkdtemp(prefix="bumpthis-", dir=os.environ["RUNNER_TEMP"]))
        tar.extract(member, directory, filter="data")
    with open(action_file("PATH"), "a", encoding="utf-8") as path:
        print(directory, file=path)
    return directory / "bumpthis"


def main():
    args = shlex.split(os.environ["BUMPTHIS_COMMAND"])
    if not args:
        raise ValueError("command must contain a bumpthis subcommand")
    executable = install()
    if args[0] != "next":
        return subprocess.run([executable, *args]).returncode

    if "--json" not in args:
        args.append("--json")
    result = subprocess.run([executable, *args], stdout=subprocess.PIPE)
    sys.stdout.buffer.write(result.stdout)
    if result.returncode:
        return result.returncode

    report = json.loads(result.stdout)
    if report["schemaVersion"] != 1 or report["command"] != "next" or report["ok"] is not True:
        raise ValueError("expected a successful version 1 next result")
    data = report["data"]
    pending, version, bump = data["pending"], data["nextVersion"], data["bump"]
    if pending is False and version is None and bump == "none":
        version = ""
    elif not (pending is True and isinstance(version, str) and
              re.fullmatch(r"[a-zA-Z0-9.+-]+", version) and bump in ("major", "minor", "patch")):
        raise ValueError("invalid prediction in next result")
    with open(action_file("OUTPUT"), "a", encoding="utf-8") as output:
        print(f"pending={str(pending).lower()}\nnext-version={version}\nbump={bump}", file=output)
    return 0


if __name__ == "__main__":
    try:
        status = main()
        sys.exit(128 - status if status < 0 else status)
    except (OSError, ValueError, KeyError, tarfile.TarError) as error:
        sys.exit(f"bumpthis action: {error}")
