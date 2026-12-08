"""Local stand-in for the packaging frontend."""
import io
import os
from pathlib import Path
import sys
import tarfile
import tomllib

assert "GITHUB_TOKEN" not in os.environ
dest = Path(sys.argv[sys.argv.index("--outdir") + 1])
project = Path(sys.argv[-1])
document = tomllib.loads((project / "pyproject.toml").read_text())
package = document["project"]
version = package["version"]
if version.startswith("0.1.0.dev"):
    assert package["dependencies"] == ["helper==0.2.0-rc.1"]
if expected := document.get("tool", {}).get("fixture", {}).get("expected"):
    assert package["dependencies"] == expected, package["dependencies"]
name = package["name"]
tags = document.get("tool", {}).get("fixture", {}).get("tags", "py3-none-any")
(dest / f"{name}-{version}-{tags}.whl").write_bytes(b"wheel bytes")
with tarfile.open(dest / f"{name.replace('.', '_')}-{version}.tar.gz", "w:gz") as archive:
    member = tarfile.TarInfo(f"example-{version}/PKG-INFO")
    member.size = 3
    archive.addfile(member, io.BytesIO(b"pkg"))
