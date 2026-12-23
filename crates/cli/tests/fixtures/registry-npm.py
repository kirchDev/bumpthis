#!/usr/bin/env python3
"""Offline npm transport. Each immutable registry entry records the packed bytes."""
import base64
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent
args = [arg for arg in sys.argv[1:] if not arg.startswith("--prefix=")]
trusted = "--registry=https://registry.npmjs.org/" in args
if (root / "inspect-npm").exists() and args[0] not in ("config", "--version"):
    (root / "unexpected-npm-action").write_text(args[0])
    sys.exit(1)
preview = (root / "preview-source").exists()
workspace = (root / ".npmrc").exists()
readback = args[0] == "pack" and args[1].endswith(".tgz")
if readback:
    assert args[2:] == ["--dry-run", "--json", "--ignore-scripts", "--workspaces=false"], args
    assert "GITHUB_TOKEN" not in os.environ and "NODE_AUTH_TOKEN" not in os.environ
elif args[0] == "pack":
    assert args[:-1] == ["pack", ".", "--ignore-scripts", "--workspaces=false", "--json", "--pack-destination"], args

def compressed(blob):
    return blob.startswith(b"\x1f\x8b")

real_readback = readback and compressed(Path(args[1]).read_bytes())
if real_readback or (preview and args[0] == "pack") or ((preview or workspace) and args[0] in ("prefix", "config")):
    if args[0] == "pack" and not readback:
        assert subprocess.check_output(["git", "rev-parse", "HEAD^"], text=True).strip() == (root / "preview-source").read_text()
    os.environ["npm_config_offline"] = "true"
    os.environ["npm_config_cache"] = str(root / "npm-cache")
    os.environ["PATH"] = os.environ["PATH"].split(os.pathsep, 1)[1]
    if os.name == "nt":
        npm = Path(shutil.which("npm.cmd")).parent / "node_modules/npm/bin/npm-cli.js"
        sys.exit(subprocess.call(["node", npm, *args]))
    os.execvp("npm", ["npm", *args])
if args == ["prefix"]:
    print(Path.cwd())
    sys.exit(0)
if args[0] == "config":
    assert args[1:3] == ["get", "registry"]
    print(next((arg.split("=", 1)[1] for arg in args if arg.startswith("--registry=")), "https://registry.npmjs.org/"))
    sys.exit(0)
if args[0] == "--version":
    print("10.0.0" if (root / "old-npm").exists() else "11.5.1")
    sys.exit(0)
if trusted:
    assert "NODE_AUTH_TOKEN" not in os.environ
    assert "GITHUB_TOKEN" not in os.environ
    assert Path(os.environ["NPM_CONFIG_USERCONFIG"]).parent == Path.cwd()
    assert any(Path(arg.removeprefix("--prefix=")) == Path.cwd() for arg in sys.argv if arg.startswith("--prefix="))
    if args[0] == "publish":
        assert os.environ["ACTIONS_ID_TOKEN_REQUEST_TOKEN"] == "fixture-identity"
        if (root / "reject-identity").exists():
            sys.exit(1)
    if args[:2] == ["view", "lib"]:
        if (root / "unreadable-package").exists():
            print('{"error":{"code":"E404"}}')
            sys.exit(1)
        print('"lib"')
        sys.exit(0)
def integrity(blob):
    return "sha512-" + base64.b64encode(hashlib.sha512(blob).digest()).decode()

def record_path(name, version):
    suffix = "" if version == "0.1.0" else "-" + version
    return root / ("npm-" + name.replace("/", "-") + suffix)

if readback:
    data = Path(args[1]).read_bytes()
    print(json.dumps([{**json.loads(data), "filename": Path(args[1]).name, "integrity": integrity(data)}]))
elif args[0] == "pack":
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    verified = [json.loads(p.read_text())["merge_commit_sha"] for p in (root / "pull.json", root / "promotion.json") if p.exists()]
    pending = subprocess.check_output(["git", "-C", root, "for-each-ref", "--format=%(objectname)", "refs/heads/bumpthis/pending/main"], text=True).splitlines()
    assert revision in verified + pending
    data = Path("package.json").read_bytes()
    package = json.loads(data)
    filename = package["name"].lstrip("@").replace("/", "-") + "-" + package["version"] + ".tgz"
    (Path(args[args.index("--pack-destination") + 1]) / filename).write_bytes(data)
    print(json.dumps([{**package, "filename": filename, "integrity": integrity(data)}]))
elif args[0] == "view":
    assert trusted or "--registry=https://registry.invalid/" in args
    name, version = args[1].rsplit("@", 1)
    if name.startswith("@example/"):
        assert "--@example:registry=https://registry.invalid/" in args
        assert (Path.cwd() / ".npmrc").exists()
    if version in ("nightly", "snapshot") and (root / ("tag-" + name.replace("/", "-") + "-" + version)).exists():
        print(json.dumps((root / ("tag-" + name.replace("/", "-") + "-" + version)).read_text()))
        sys.exit(0)
    record = record_path(name, version)
    if not record.exists():
        print('{"error":{"code":"E404"}}')
        sys.exit(1)
    print(record.read_text())
elif args[0] == "publish":
    assert trusted or "--registry=https://registry.invalid/" in args
    archive = next(Path(arg) for arg in args if arg.endswith(".tgz"))
    blob = archive.read_bytes()
    if compressed(blob):
        (root / archive.name).write_bytes(blob)
        with tarfile.open(archive) as packed:
            pkg = json.load(packed.extractfile("package/package.json"))
    else:
        pkg = json.loads(blob)
    name = pkg["name"]
    if name.startswith("@example/"):
        assert "--@example:registry=https://registry.invalid/" in args
        assert (Path.cwd() / ".npmrc").exists()
    if (root / "preview-source").exists():
        channel = pkg["version"].split("-")[1].split(".")[0]
        assert "--tag=" + channel in args
        (root / ("tag-" + name.replace("/", "-") + "-" + channel)).write_text(pkg["version"])
    elif pkg["version"] == "0.1.0-rc.1":
        assert "--tag=rc" in args
    else:
        assert pkg["version"] == "0.1.0" and "--tag=rc" not in args
    if (root / ("fail-" + name)).exists():
        sys.exit(1)
    with record_path(name, pkg["version"]).open("x") as record:
        json.dump({**pkg, "dist": {"integrity": integrity(blob)}}, record)
    with (root / "uploads").open("a", newline="\n") as log:
        print(name, file=log)
else:
    sys.exit(2)
