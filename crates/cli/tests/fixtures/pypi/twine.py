"""Store uploads locally and reject duplicates."""
import os
from pathlib import Path
import sys

assert "GITHUB_TOKEN" not in os.environ
assert "upload" in sys.argv and "--non-interactive" in sys.argv
file = Path(sys.argv[-1])
with (Path(os.environ["FAKE_INDEX"]) / file.name).open("xb") as target:
    target.write(file.read_bytes())
