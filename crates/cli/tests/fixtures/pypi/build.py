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
package = tomllib.loads((project / "pyproject.toml").read_text())["project"]
version = package["version"]
assert package["dependencies"] == ["helper==0.2.0rc1"]
assert version.startswith("0.1.0.dev")
(dest / f"example-{version}-py3-none-any.whl").write_bytes(b"wheel bytes")
with tarfile.open(dest / f"example-{version}.tar.gz", "w:gz") as archive:
    member = tarfile.TarInfo(f"example-{version}/PKG-INFO")
    member.size = 3
    archive.addfile(member, io.BytesIO(b"pkg"))
