#!/usr/bin/env python3
"""Replay each configured service's scratch response and capture its JSON request."""
import json
import runpy
import sys
from pathlib import Path
from urllib.parse import urlsplit

root = Path(__file__).resolve().parent.parent
if "--url" in sys.argv:
    forge = root / "bin/forge-curl"
    runpy.run_path(str(forge), run_name="__main__")
    sys.exit(0)

assert "--retry" not in sys.argv and "--location" not in sys.argv
assert all(".invalid" not in arg and "matrix-fixture" not in arg for arg in sys.argv)
config = dict(line.rstrip().split(" = ", 1) for line in sys.stdin)
url = urlsplit(json.loads(config["url"]))
payload = json.loads(json.loads(config["data-binary"]))
method = sys.argv[sys.argv.index("--request") + 1]
if url.netloc == "matrix.invalid":
    assert method == "PUT" and payload["msgtype"] == "m.text"
    assert payload["m.mentions"] == {}
    assert url.path.startswith("/_matrix/client/v3/rooms/%21room%3Ahost/send/m.room.message/")
    assert url.path.rsplit("/", 1)[1]
    assert json.loads(config["header"]) == "Authorization: Bearer matrix-fixture"
    service = "matrix"
else:
    assert method == "POST" and url.path == "/fixture" and "header" not in config
    service = {"slack.invalid": "slack", "discord.invalid": "discord"}[url.netloc]
    if service == "discord":
        assert "--output" not in sys.argv and "--max-filesize" in sys.argv
        assert payload["allowed_mentions"] == {"parse": []}
        (root / "discord-query").write_text(url.query)
    else:
        assert not url.query
        assert payload["mrkdwn"] is False

with (root / f"{service}-messages").open("a") as log:
    print(json.dumps(payload), file=log)
status = int((root / f"{service}-status").read_text())
if not status:
    sys.exit(28)  # Lost response after the service recorded the message.
assert sys.argv[sys.argv.index("--write-out") + 1] == "\n%{http_code}"
if service == "discord" and (root / "discord-response").exists():
    print((root / "discord-response").read_text(), end="")
print(f"\n{status}", end="")
