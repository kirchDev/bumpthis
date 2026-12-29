#!/usr/bin/env python3
"""Offline npm transport. Each immutable registry entry records the packed bytes."""
import base64
import gzip
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent
args = [arg for arg in sys.argv[1:] if not arg.startswith("--prefix=")]
# Only uploads may run with Node's compilers, see avoid_exit_hang.
assert ("--jitless" in os.environ.get("NODE_OPTIONS", "").split()) == (args[0] != "publish"), args
trusted = "--registry=https://registry.npmjs.org/" in args
if (root / "inspect-npm").exists() and args[0] not in ("config", "--version"):
    (root / "unexpected-npm-action").write_text(args[0])
    sys.exit(1)
preview = (root / "preview-source").exists()
workspace = (root / ".npmrc").exists()
npm12 = (root / "npm-12").exists()

def pack(record):
    override = root / "pack-output"
    if override.exists():
        print(override.read_text())
    else:
        print(json.dumps({record["name"]: record} if npm12 else [record]))

def view(record):
    print(json.dumps([record] if npm12 else record))

readback = args[0] == "pack" and args[1].endswith(".tgz")
if readback:
    assert args[2:] == ["--dry-run", "--json", "--ignore-scripts", "--workspaces=false"], args
    assert "GITHUB_TOKEN" not in os.environ and "NODE_AUTH_TOKEN" not in os.environ
elif args[0] == "pack":
    assert args[:-1] == ["pack", ".", "--ignore-scripts", "--workspaces=false", "--json", "--pack-destination"], args

if args[:3] == ["config", "get", "tag"]:
    assert "--workspaces=false" in args and not preview
    assert not (root / "forbid-tag-read").exists()
    if not workspace:
        print("latest")
        sys.exit(0)
    assert (Path.cwd() / ".npmrc").exists()

real_readback = readback and not (root / "pnpm-packs").exists()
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

def integrity(blob):
    return "sha512-" + base64.b64encode(hashlib.sha512(blob).digest()).decode()

def record_path(name, version):
    suffix = "" if version == "0.1.0" else "-" + version
    return root / ("npm-" + name.replace("/", "-") + suffix)

if readback:
    data = Path(args[1]).read_bytes()
    with tarfile.open(args[1]) as packed:
        package = json.load(packed.extractfile("package/package.json"))
    pack({**package, "filename": Path(args[1]).name, "integrity": integrity(data)})
elif args[0] == "pack":
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    verified = [json.loads(p.read_text())["merge_commit_sha"] for p in (root / "pull.json", root / "promotion.json") if p.exists()]
    pending = subprocess.check_output(["git", "-C", root, "for-each-ref", "--format=%(objectname)", "refs/heads/bumpthis/pending/main"], text=True).splitlines()
    assert revision in verified + pending
    data = Path("package.json").read_bytes()
    package = json.loads(data)
    filename = package["name"].lstrip("@").replace("/", "-") + "-" + package["version"] + ".tgz"
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w") as packed:
        entry = tarfile.TarInfo("package/package.json")
        entry.size = len(data)
        packed.addfile(entry, io.BytesIO(data))
    data = gzip.compress(buf.getvalue(), mtime=0)
    (Path(args[args.index("--pack-destination") + 1]) / filename).write_bytes(data)
    pack({**package, "filename": filename, "integrity": integrity(data)})
elif args[0] == "view":
    assert trusted or "--registry=https://registry.invalid/" in args
    name, version = args[1].rsplit("@", 1)
    if version == ">=0.0.0":
        assert args[args.index("--json") - 4:args.index("--json")] == ["name", "version", "deprecated", "dist-tags.latest"]
        if (root / "range-output").exists():
            print((root / "range-output").read_text())
            sys.exit(0)
        metadata = root / "npm-package"
        package = json.loads(metadata.read_text()) if metadata.exists() else {"versions": []}
        records = [{"name": package["name"], "version": v} for v in package["versions"] if "-" not in v]
        if not records:
            print('{"error":{"code":"E404"}}')
            sys.exit(1)
        print(json.dumps(records if npm12 or len(records) > 1 else records[0]))
        sys.exit(0)
    if name.startswith("@example/"):
        assert "--@example:registry=https://registry.invalid/" in args
        assert (Path.cwd() / ".npmrc").exists()
    if version in ("nightly", "snapshot") and (root / ("tag-" + name.replace("/", "-") + "-" + version)).exists():
        view((root / ("tag-" + name.replace("/", "-") + "-" + version)).read_text())
        sys.exit(0)
    record = record_path(name, version)
    if not record.exists():
        print('{"error":{"code":"E404"}}')
        sys.exit(1)
    fields = args[args.index("--json") - 3:args.index("--json")]
    assert fields == ["name", "version", "dist"]
    data = json.loads(record.read_text())
    if isinstance(data, dict):
        data = {field: data[field] for field in fields if field in data}
    view(data)
elif args[0] == "publish":
    assert trusted or "--registry=https://registry.invalid/" in args
    archive = next(Path(arg) for arg in args if arg.endswith(".tgz"))
    blob = archive.read_bytes()
    (root / archive.name).write_bytes(blob)
    with tarfile.open(archive) as packed:
        pkg = json.load(packed.extractfile("package/package.json"))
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
        if (root / "npm-package").exists() or (root / "range-output").exists():
            tags = [arg for arg in args if arg.startswith("--tag=")]
            (root / "publish-tags").write_text(" ".join(tags))
    if (root / ("fail-" + name)).exists():
        sys.exit(1)
    with record_path(name, pkg["version"]).open("x") as record:
        json.dump({**pkg, "dist": {"integrity": integrity(blob)}}, record)
    with (root / "uploads").open("a", newline="\n") as log:
        print(name, file=log)
else:
    sys.exit(2)
