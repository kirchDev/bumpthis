"""Exercise the real plugin and CLI against a local PyPI JSON endpoint."""
import hashlib
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading

PLUGIN = Path(__file__).resolve().parents[5] / "plugins" / "pypi.py"
CLI = sys.argv[1]


def run(root, *args, **kwargs):
    return subprocess.run(args, cwd=root, capture_output=True, text=True, **kwargs)


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp) / "repo"
    root.mkdir()
    index = Path(tmp) / "index"
    index.mkdir()
    modules = Path(__file__).resolve().parent
    looked_up = []
    yanked = set()

    class Index(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            looked_up.append(self.path)
            files = [{"filename": p.name, "digests": {"sha256": hashlib.sha256(p.read_bytes()).hexdigest()}}
                     for p in index.iterdir() if p.name.startswith(f"example-{self.path.split('/')[3]}")]
            reply = {"urls": files}
            if yanked and files:
                for file in files:
                    file["yanked"] = file["filename"] in yanked
                    file["yanked_reason"] = "index message" if file["yanked"] else None
                reply["info"] = {"yanked": all(f["yanked"] for f in files)}
            self.send_response(200 if files else 404)
            self.end_headers()
            self.wfile.write(json.dumps(reply).encode())

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Index)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    shutil.copyfile(PLUGIN, root / "pypi.py")
    pin = hashlib.sha256(PLUGIN.read_bytes()).hexdigest()
    interpreter = json.dumps(sys.executable)
    (root / "bumpthis.toml").write_text(f"""
publish = {{ "." = "plugin:pypi" }}
[plugins.pypi]
kind = "registry"
path = "pypi.py"
sha256 = "{pin}"
interpreter = {interpreter}
env = ["BUMPTHIS_PYPI_INDEX", "PYTHONPATH", "FAKE_INDEX", "SYSTEMROOT", "TMPDIR", "TEMP", "TMP", "TWINE_REPOSITORY_URL"]
""")
    (root / "pyproject.toml").write_text('[project]\nname="example"\nversion="0.0.0"\ndependencies=["helper==0.2.0-rc.1"]\n')
    for args in [("init", "-q"), ("add", "."), ("-c", "user.name=Test", "-c",
                 "user.email=test@example.com", "commit", "-qm", "feat: first package")]:
        run(root, "git", *args, check=True)
    env = dict(os.environ, PYTHONPATH=str(modules), FAKE_INDEX=str(index),
               BUMPTHIS_PYPI_INDEX=f"http://127.0.0.1:{server.server_port}",
               TWINE_REPOSITORY_URL=f"http://127.0.0.1:{server.server_port}/upload",
               GITHUB_TOKEN="must-stay-in-host", PYTHONDONTWRITEBYTECODE="1")
    # The committed, verified copy must run even when the working file changes.
    (root / "pypi.py").write_text("raise SystemExit(99)")
    preview = lambda: run(root, CLI, "publish-preview", "snapshot", env=env)
    first = preview()
    assert first.returncode == 0, first.stderr
    wheel, = index.glob("*.whl")
    sdist, = index.glob("*.tar.gz")
    assert looked_up and all(url.startswith("/pypi/example/0.1.0.dev") for url in looked_up)
    # Twine fixture refuses duplicate uploads. A retry must send just the missing file.
    sdist.unlink()
    assert preview().returncode == 0
    assert sdist.is_file()
    assert preview().returncode == 0
    attempts = index / "attempts"
    uploaded = attempts.read_text()
    # PyPI yanks whole releases. Other indexes can mark just one distribution.
    yanked.update([wheel.name, sdist.name])
    for _ in range(2):
        retry = preview()
        assert retry.returncode == 0, retry.stderr
        assert attempts.read_text() == uploaded
    yanked.remove(sdist.name)
    mixed = preview()
    assert mixed.returncode == 0, mixed.stderr
    assert attempts.read_text() == uploaded
    wheel.write_bytes(b"conflict")
    mixed_conflict = preview()
    assert mixed_conflict.returncode and "checksum conflicts" in mixed_conflict.stderr, mixed_conflict.stderr
    assert attempts.read_text() == uploaded
    sdist.unlink()
    conflict = preview()
    assert conflict.returncode and "checksum conflicts" in conflict.stderr, conflict.stderr
    assert not sdist.exists()
    assert attempts.read_text() == uploaded
    bare = Path(tmp) / "remote"
    run(root, "git", "init", "--bare", str(bare), check=True)
    run(root, "git", "remote", "add", "origin", str(bare), check=True)
    nightly = run(root, CLI, "publish-preview", "nightly", "--date", "2026-03-08", env=env)
    assert nightly.returncode == 0, nightly.stderr
    assert (index / "example-0.1.0.dev22026030800000001.tar.gz").exists()
    for channel, normalized in [("preview", "rc"), ("a", "a"), ("b", "b"), ("pre", "rc"), ("c", "rc")]:
        result = run(root, sys.executable, str(PLUGIN), input=json.dumps({
            "protocol": 1, "input": {"action": "lookup", "name": "example", "version": f"1.2.0-{channel}.1"}
        }), env=env)
        assert result.returncode == 0, result.stderr
        assert looked_up[-1] == f"/pypi/example/1.2.0{normalized}1/json"
    unsupported = run(root, sys.executable, str(PLUGIN), input=json.dumps({
        "protocol": 1, "input": {"action": "lookup", "name": "example", "version": "0.1.0-canary.1"}
    }), env=env)
    assert unsupported.returncode and "unsupported public version" in unsupported.stderr
    server.shutdown()
    server.server_close()
