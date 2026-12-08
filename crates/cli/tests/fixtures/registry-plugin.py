import hashlib
import json
import os
from pathlib import Path
import sys

repo = Path(os.environ["PATH"].split(os.pathsep)[0]).parent
assert repo not in Path(__file__).resolve().parents
assert "GITHUB_TOKEN" not in os.environ
message = json.load(sys.stdin)
assert message["protocol"] == 1
request = message["input"]
action = request["action"]
name = request["name"]
stored = repo / (name + ".artifact")
digest = hashlib.sha256(b"package").hexdigest()
with (repo / "registry-calls").open("a") as log:
    print(action, name, file=log)
if action == "lookup":
    output = {"package": digest} if stored.exists() else {}
elif action == "build":
    (Path(request["artifacts"]) / "package").write_bytes(b"package")
    output = {"package": digest}
    if (repo / "stale-manifest").exists():
        (Path(request["artifacts"]) / "second").write_bytes(b"other content")
        output["second"] = digest
elif action == "upload":
    stored.write_bytes(Path(request["file"]).read_bytes())
    mode = repo / "upload-mode"
    output = None
    if mode.exists():
        match mode.read_text():
            case "unknown":
                print('{"protocol":99,"output":null}')
                sys.exit(0)
            case "malformed":
                print("{}")
                sys.exit(0)
            case "crash":
                sys.exit(1)
            case "reported":
                output = "failed"
else:
    raise ValueError(action)
json.dump({"protocol": 1, "output": output}, sys.stdout)
