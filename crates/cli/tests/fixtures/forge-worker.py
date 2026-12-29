"""Keep one interpreter for the local forge's sequential curl calls."""
import contextlib
import io
import os
import runpy
import sys
import traceback
from multiprocessing.connection import Listener
from pathlib import Path

script = Path("bin/forge-curl").resolve()
code = compile(sys.argv[1], "release-pr-curl.py", "exec")
notification = script.with_name("notification-curl")
preparing = True
# Local IPC only. recv_bytes never deserializes a Python object.
if os.name != "nt":
    os.umask(0o077)
address = None if os.name == "nt" else str(script.with_suffix(".sock"))
with Listener(address, family="AF_PIPE" if os.name == "nt" else "AF_UNIX") as listener:
    print(listener.address, flush=True)
    while True:
        with listener.accept() as client:
            args = client.recv_bytes().decode().split("\0")
            if preparing and script.is_file():
                code = compile(script.read_bytes(), str(script), "exec")
                preparing = False
            notifying = notification.is_file()
            sys.stdin = io.StringIO(args.pop(), newline=None if notifying else "\n")
            sys.argv = [str(script), *args]
            out = io.StringIO(newline=os.linesep if notifying else "\n")
            status = 0
            with contextlib.redirect_stdout(out):
                try:
                    # notification-curl delegates --url calls to the same forge script.
                    if notifying and "--url" not in args:
                        runpy.run_path(str(notification), run_name="__main__")
                    else:
                        exec(code, {"__name__": "__main__", "__file__": str(script)})
                except SystemExit as error:
                    status = 0 if error.code is None else error.code
                    # The launcher reads one byte, even for signals or Windows exit codes.
                    if not isinstance(status, int) or not 0 <= status <= 255:
                        status = 1
                except Exception:
                    if not preparing and not notifying:
                        raise
                    traceback.print_exc()
                    status = 1
            # A failed curl invocation must not take down the next one.
            client.send_bytes(bytes([status]) + out.getvalue().encode())
