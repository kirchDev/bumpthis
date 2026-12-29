#!/usr/bin/env python3
"""Offline pnpm stand-in. It packs manifest bytes like registry-npm.py."""
import gzip
import io
import json
import os
import sys
import tarfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent
for name in ("GITHUB_TOKEN", "NODE_AUTH_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_TOKEN"):
    assert name not in os.environ
if sys.argv[1:] == ["--version"]:
    print("12.0.0")
    sys.exit(0)
action, option, destination = sys.argv[1:]
assert (action, option) == ("pack", "--pack-destination")
data = Path("package.json").read_bytes()
package = json.loads(data)
print("> prepack output")
with (root / "pnpm-packs").open("a", newline="\n") as log:
    print(package["name"], file=log)
if (root / ("fail-pack-" + package["name"])).exists():
    print("prepack could not build")
    sys.exit(1)
filename = package["name"].lstrip("@").replace("/", "-") + "-" + package["version"] + ".tgz"
if (root / "packed-tag").exists():
    data = json.dumps({**package, "tag": "latest"}).encode()
elif (root / "changed-tag").exists():
    package["publishConfig"]["tag"] = "latest"
    data = json.dumps(package).encode()
buf = io.BytesIO()
with tarfile.open(fileobj=buf, mode="w") as packed:
    entry = tarfile.TarInfo("package/package.json")
    entry.size = len(data)
    packed.addfile(entry, io.BytesIO(data))
(Path(destination) / filename).write_bytes(gzip.compress(buf.getvalue(), mtime=0))
