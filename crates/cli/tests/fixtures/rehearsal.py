"""Keep one interpreter for the workspace rehearsal's sequential curl calls."""
import contextlib
import io
import os
import sys
from multiprocessing.connection import Listener
from pathlib import Path

script = Path("bin/curl").resolve()
code = compile(script.read_bytes(), str(script), "exec")
# Local IPC only. recv_bytes never deserializes a Python object.
address = None if os.name == "nt" else str(script.with_suffix(".sock"))
with Listener(address, family="AF_PIPE" if os.name == "nt" else "AF_UNIX") as listener:
    print(listener.address, flush=True)
    while True:
        with listener.accept() as client:
            args = client.recv_bytes().decode().split("\0")
            sys.stdin = io.StringIO(args.pop())
            sys.argv = [str(script), *args]
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                try:
                    exec(code, {"__name__": "__main__", "__file__": str(script)})
                except SystemExit as error:
                    if error.code:
                        raise
            client.send_bytes(out.getvalue().encode())
