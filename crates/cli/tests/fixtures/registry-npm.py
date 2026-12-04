#!/usr/bin/env python3
"""Offline npm transport. Each immutable registry entry records the packed bytes."""
import base64
import hashlib
import json
import subprocess
import sys
from pathlib import Path

root = Path(__file__).resolve().parent.parent
args = sys.argv[1:]
def integrity(blob):
    return "sha512-" + base64.b64encode(hashlib.sha512(blob).digest()).decode()

if args[0] == "pack":
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    assert revision == json.loads((root / "pull.json").read_text())["merge_commit_sha"]
    data = Path("package.json").read_bytes()
    package = json.loads(data)
    filename = package["name"] + "-" + package["version"] + ".tgz"
    (Path(args[args.index("--pack-destination") + 1]) / filename).write_bytes(data)
    print(json.dumps([{**package, "filename": filename, "integrity": integrity(data)}]))
elif args[0] == "view":
    assert "--registry=https://registry.invalid/" in args
    name, version = args[1].rsplit("@", 1)
    assert version == "0.1.0"
    record = root / ("npm-" + name)
    if not record.exists():
        print('{"error":{"code":"E404"}}')
        sys.exit(1)
    print(record.read_text())
elif args[0] == "publish":
    assert "--registry=https://registry.invalid/" in args
    blob = next(Path(arg) for arg in args if arg.endswith(".tgz")).read_bytes()
    pkg = json.loads(blob)
    name = pkg["name"]
    assert pkg["version"] == "0.1.0"
    if (root / ("fail-" + name)).exists():
        sys.exit(1)
    with (root / ("npm-" + name)).open("x") as record:
        json.dump({**pkg, "dist": {"integrity": integrity(blob)}}, record)
    with (root / "uploads").open("a") as log:
        print(name, file=log)
else:
    sys.exit(2)
