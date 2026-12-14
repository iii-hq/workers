#!/usr/bin/env python3
# Copyright Motia LLC and/or licensed to Motia LLC under one or more
# contributor license agreements. Licensed under the Elastic License 2.0.
"""Negative integration test. Only a fresh ordinary directory and connected sockets."""

import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile


def check(executable):
    if not os.path.isabs(executable) or os.getuid() != os.geteuid() or os.getuid() == 0:
        raise ValueError("run as a non-root user with the absolute adapter executable")
    admin, child_in = socket.socketpair()
    delivery, child_out = socket.socketpair()
    with tempfile.TemporaryDirectory() as tmp, admin, delivery, child_in, child_out:
        project = Path(tmp) / "project"
        project.mkdir(mode=0o700)
        project.chmod(0o700)  # Deliberately differs from the mandatory 0711 profile.
        marker = project / "ordinary-note"
        marker.write_bytes(b"not a managed publisher")
        delivery.settimeout(6)
        env = {"HOME": tmp, "XDG_CONFIG_HOME": tmp, "XDG_DATA_HOME": tmp,
               "III_SANDBOX_HOST_ROOTS": str(project), "III_SANDBOX_WORKER_TOKEN": "private-test"}
        with subprocess.Popen([executable, "__folder-host"], env=env, close_fds=True,
                              stdin=child_in, stdout=child_out, stderr=subprocess.PIPE) as issuer:
            child_in.close()
            child_out.close()
            try:
                request = json.dumps({"mode": "private-mounted-manager-v1"}).encode()
                admin.sendall(b"FHR1" + struct.pack("!I", len(request)) + request)
                if delivery.recv(1):
                    raise AssertionError("unverified project received activation or placement")
                if issuer.wait(timeout=6) == 0 or b"live-dir-v1: project mode mismatch" not in issuer.stderr.read(4096):
                    raise AssertionError("expected explicit deployment refusal, not a parser or exec failure")
            finally:
                if issuer.poll() is None:
                    issuer.kill()
                    issuer.wait(timeout=6)
        if list(project.iterdir()) != [marker] or marker.read_bytes() != b"not a managed publisher":
            raise AssertionError("deployment changed the ordinary project")
    print("Real manager and mounted-mode issuer refused the ordinary project before enrollment. No mount or worker started.")


if __name__ == "__main__":
    check(sys.argv[1])
