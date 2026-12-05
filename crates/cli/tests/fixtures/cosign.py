#!/usr/bin/env python3
"""Offline mock of the cosign blob CLI with a digest-bound fixture bundle."""
import hashlib
import json
from pathlib import Path
import sys

root = Path(__file__).resolve().parent.parent
args = sys.argv[1:]
bundle = Path(args[args.index("--bundle") + 1])
blob = Path(args[-1])
expected = {"sha256": hashlib.sha256(blob.read_bytes()).hexdigest(),
            "issuer": "https://issuer.invalid", "identity": "fixture@example.invalid"}
if args[0] == "sign-blob":
    bundle.write_text(json.dumps(expected))
elif args[0] == "verify-blob":
    assert not (root / "reject-cert").exists()
    assert args[args.index("--certificate-oidc-issuer") + 1] == expected["issuer"]
    assert args[args.index("--certificate-identity") + 1] == expected["identity"]
    assert json.loads(bundle.read_text()) == expected
else:
    sys.exit(1)
