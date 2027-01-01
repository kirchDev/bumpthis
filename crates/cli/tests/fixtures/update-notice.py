"""Use the existing forge fixture for TUI requests and intercept the release lookup."""
from contextlib import contextmanager
import os
import subprocess
import sys
import tempfile
import tty
from pathlib import Path


@contextmanager
def terminal():
    master, slave = os.openpty()
    try:
        tty.setraw(slave)
        os.set_blocking(master, False)

        def read():
            try:
                return os.read(master, 16384)
            except BlockingIOError:
                return b""

        yield slave, read
    finally:
        os.close(slave)
        os.close(master)


def run(args, *, piped=False, **overrides):
    # Small previews fit in the two terminal buffers. Keep stdout and stderr separate.
    with terminal() as (out, read_out), terminal() as (err, read_err):
        p = subprocess.run(
            [sys.argv[1], *args], input=b"no\n", timeout=15,
            stdout=subprocess.PIPE if piped else out, stderr=err,
            env={**env, **overrides},
        )
        marker = b"bumpthis 999.0.0 is available"
        stdout = p.stdout if piped else read_out()
        stderr = read_err()
        assert p.returncode == 0, (args, stdout, stderr)
        assert marker not in stdout, stdout
        return marker in stderr


with tempfile.TemporaryDirectory() as home:
    temp = Path(home)
    requests = temp / "requests"
    curl = temp / "curl"
    curl.write_text("""#!/bin/sh
set -eu
case " $* " in
  *" https://api.github.com/repos/kirchDev/bumpthis/releases/latest "*)
    echo request >> "$HOME/requests"
    [ -z "${FAIL_NOTICE:-}" ] || exit 22
    while [ "$1" != --output ]; do shift; done
    echo '{"tag_name":"bumpthis-v999.0.0"}' > "$2"
    printf '200:'
    ;;
  *) exec "$PWD/bin/curl" "$@" ;;
esac
""")
    curl.chmod(0o700)
    env = dict(os.environ, HOME=home, XDG_CACHE_HOME=home, PATH=home + os.pathsep + os.environ["PATH"])
    for key in ["CI", "GITHUB_ACTIONS", "GITLAB_CI", "BUILDKITE", "TF_BUILD", "BUMPTHIS_NO_UPDATE_CHECK"]:
        env.pop(key, None)
    tui = ["tui", "--project", "org/repo", "--target", "main"]
    for cached in [False, True]:
        assert not run(tui, CI="true")
        assert not run(tui, BUMPTHIS_NO_UPDATE_CHECK="1")
        assert not run(tui, piped=True)
        assert not run([*tui, "--quiet"])
        assert not run(["next"])
        assert not run(["next", "--json"])
        assert requests.exists() == cached
        assert run(tui)
        assert requests.read_text() == "request\n"
    assert not run(tui, FAIL_NOTICE="yes", XDG_CACHE_HOME=str(temp / "fresh"))
    assert not run(tui, XDG_CACHE_HOME=str(temp / "fresh"))
    assert requests.read_text() == "request\nrequest\n"
