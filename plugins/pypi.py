"""bumpthis protocol 1 registry plugin for Python 3.11+."""
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from urllib.error import HTTPError
from urllib.parse import quote
from urllib.request import urlopen


def python_version(version):
    base, _, suffix = version.partition("-")
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", base):
        raise ValueError("unsupported public version")
    if not suffix:
        return base
    if match := re.fullmatch(r"(a|alpha|b|beta|c|rc|pre|preview)\.([0-9]+)", suffix.lower()):
        pre = {"alpha": "a", "a": "a", "beta": "b", "b": "b"}.get(match[1], "rc")
        return f"{base}{pre}{match[2]}"
    if match := re.fullmatch(r"snapshot\.g([0-9a-f]{40}|[0-9a-f]{64})", suffix):
        return f"{base}.dev1{int('1' + match[1], 16)}"
    if match := re.fullmatch(r"nightly\.([0-9]{8})\.([1-9][0-9]*)", suffix):
        return f"{base}.dev2{match[1]}{match[2].zfill(8)}"
    raise ValueError("unsupported public version")


def lookup(name, version):
    base = os.environ.get("BUMPTHIS_PYPI_INDEX", "https://pypi.org").rstrip("/")
    url = f"{base}/pypi/{quote(name, safe='')}/{quote(version, safe='')}/json"
    try:
        with urlopen(url, timeout=30) as reply:
            return {f["filename"]: f["digests"]["sha256"] for f in json.load(reply)["urls"]}
    except HTTPError as error:
        if error.code == 404:
            return {}
        raise


def set_version(path, original, converted):
    text = path.read_text(encoding="utf-8")
    document = tomllib.loads(text)
    if document["project"]["version"] not in (original, converted):
        raise ValueError("project version differs from release")

    def replace_token(text, before, after):
        # Accept the edit only where TOML parsing identifies the intended field.
        for match in re.finditer(re.escape(before), text):
            changed = text[:match.start()] + after + text[match.end():]
            try:
                if tomllib.loads(changed) == document:
                    return changed
            except tomllib.TOMLDecodeError:
                continue
        raise ValueError("expected a literal version in project metadata")

    if document["project"]["version"] != converted:
        document["project"]["version"] = converted
        text = replace_token(text, original, converted)
    project = document["project"]
    groups = [project.get("dependencies", []), *project.get("optional-dependencies", {}).values()]
    for group in groups:
        for index, requirement in enumerate(group):
            spec = requirement.partition(";")[0]
            if "@" in spec:
                continue
            preview = r"(?:snapshot\.g(?:[0-9a-f]{40}|[0-9a-f]{64})|nightly\.[0-9]{8}\.[1-9][0-9]*)"
            match = re.search(rf"(?<!=)(?:==|~=)\s*([0-9]+\.[0-9]+\.[0-9]+-{preview})(?=\s*[,)]|\s*$)", spec)
            if match:
                before = match[1]
                after = python_version(before)
                group[index] = requirement[:match.start(1)] + after + requirement[match.end(1):]
                text = replace_token(text, before, after)
    path.write_text(text, encoding="utf-8")


def normalize_sdist(path):
    # Some backends stamp gzip, tar headers and generated metadata at build time.
    normalized = path.with_suffix(".tmp")
    with tarfile.open(path, "r:gz") as src, normalized.open("wb") as raw:
        with gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0) as zipped:
            with tarfile.open(fileobj=zipped, mode="w|") as dst:
                for member in sorted(src.getmembers(), key=lambda item: item.name):
                    member.mtime = member.uid = member.gid = 0
                    member.uname = member.gname = ""
                    for key in ("mtime", "ctime", "atime"):
                        member.pax_headers.pop(key, None)
                    dst.addfile(member, src.extractfile(member) if member.isfile() else None)
    normalized.replace(path)


def build(request, version):
    dest = Path(request["artifacts"])
    with tempfile.TemporaryDirectory() as tmp:
        project = Path(tmp) / "project"
        source = Path(request["project"]).resolve()

        def check_entries(directory, names):
            for name in names:
                if name != ".git" and not (Path(directory) / name).resolve().is_relative_to(source):
                    raise ValueError("link points outside the release source")
            return {".git"}

        shutil.copytree(source, project, ignore=check_entries)
        set_version(project / "pyproject.toml", request["version"], version)
        env = {k: os.environ[k] for k in ("PATH", "SYSTEMROOT", "PYTHONPATH", "TMPDIR", "TEMP", "TMP")
               if k in os.environ}
        env["SOURCE_DATE_EPOCH"] = "315532800"
        subprocess.run([sys.executable, "-B", "-m", "build", "--no-isolation",
                        "--outdir", str(dest), str(project)], check=True,
                       stdout=sys.stderr, env=env)
    wheel, = dest.glob("*.whl")
    sdist, = dest.glob("*.tar.gz")
    name = re.sub(r"[-_.]+", "_", request["name"]).lower()
    tag = r"[A-Za-z0-9_]+(?:\.[A-Za-z0-9_]+)*"
    fields = re.fullmatch(rf"([A-Za-z0-9_.]+)-([^-]+)-(?:[0-9][A-Za-z0-9_.]*-)?{tag}-{tag}-{tag}", wheel.stem)
    if not (fields and re.sub(r"[_.]+", "_", fields[1]).lower() == name and fields[2] == version and
            sdist.name.lower() == f"{name}-{version}.tar.gz"):
        raise ValueError("unexpected distribution identity")
    normalize_sdist(sdist)
    files = {}
    for file in (sdist, wheel):
        with file.open("rb") as stream:
            files[file.name] = hashlib.file_digest(stream, "sha256").hexdigest()
    return files


def main():
    message = json.load(sys.stdin)
    if message["protocol"] != 1:
        raise ValueError("unsupported protocol")
    request = message["input"]
    version = request.get("targetVersion")
    if version is None:
        version = python_version(request["version"])
    match request["action"]:
        case "lookup":
            output = lookup(request["name"], version)
        case "build":
            output = build(request, version)
        case "upload":
            result = subprocess.run([sys.executable, "-B", "-m", "twine", "upload",
                            "--non-interactive", request["file"]], stdout=sys.stderr)
            output = None if result.returncode == 0 else "failed"
        case _:
            raise ValueError("unknown action")
    json.dump({"protocol": 1, "output": output}, sys.stdout)


if __name__ == "__main__":
    main()
