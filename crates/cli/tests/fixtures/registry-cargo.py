#!/usr/bin/env python3
"""Use Cargo to package the scratch crate and capture its publication locally."""
import hashlib
import json
import os
import sys
import tarfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent
args = sys.argv[1:]
assert args[args.index("--registry") + 1] == "crates-io"
if args[0] == "package":
    os.environ["CARGO_NET_OFFLINE"] = "true"
    os.environ["PATH"] = os.environ["PATH"].split(os.pathsep, 1)[1]
    os.execvp("cargo", ["cargo", *args])
assert args[0] == "publish"
if (root / "fixture-identity").exists():
    assert "--no-verify" in args
    assert os.environ["BUMPTHIS_CRATES_IO_TOKEN"] == "temporary"
    assert "CARGO_REGISTRY_TOKEN" not in os.environ
    assert "temporary" not in args
    assert args[args.index("--config") + 1] == 'registry.credential-provider="cargo:token-from-stdout printenv BUMPTHIS_CRATES_IO_TOKEN"'
version = (root / "preview-version").read_text() if (root / "preview-version").exists() else "0.1.0"
archive = Path(args[args.index("--target-dir") + 1]) / f"package/fixture-crate-{version}.crate"
with tarfile.open(archive) as crate:
    vcs = json.load(crate.extractfile(f"fixture-crate-{version}/.cargo_vcs_info.json"))
    if version == "0.1.0":
        assert vcs["git"]["sha1"] == json.loads((root / "pull.json").read_text())["merge_commit_sha"]
    assert crate.extractfile(f"fixture-crate-{version}/src/lib.rs").read() == b"pub const VALUE: u8 = 44;\n"
with (root / "crate-record").open("x") as record:
    json.dump({"version": {"crate":"fixture-crate", "num":version,
                           "checksum": hashlib.sha256(archive.read_bytes()).hexdigest()}}, record)
with (root / "crate-uploads").open("a") as log:
    print(archive.name, file=log)
