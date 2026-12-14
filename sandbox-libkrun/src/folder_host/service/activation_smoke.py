#!/usr/bin/env python3
# Copyright Motia LLC and/or licensed to Motia LLC under one or more
# contributor license agreements. Licensed under the Elastic License 2.0.
"""Explicit, nonprivileged activation and cancellation smoke test, not admission."""

import array
import json
import os
import socket
import struct
import subprocess
import sys
import tempfile
import uuid


def exact(s, n):
    data = bytearray()
    while len(data) < n:
        chunk = s.recv(n - len(data))
        if not chunk:
            raise EOFError("issuer closed before activation")
        data.extend(chunk)
    return bytes(data)


def check(exe):
    if not os.path.isabs(exe) or os.geteuid() == 0:
        raise ValueError("use an absolute trusted executable as an unprivileged user")
    admin, child_in = socket.socketpair()
    delivery, child_out = socket.socketpair()
    with tempfile.TemporaryDirectory() as scratch, admin, delivery, child_in, child_out:
        with subprocess.Popen([exe, "__folder-host"], stdin=child_in, stdout=child_out,
                              env={}, close_fds=True, stderr=subprocess.PIPE) as child:
            child_in.close()
            child_out.close()
            try:
                delivery.settimeout(5)
                run = json.dumps(dict(vm_id="activation-only", instance=1,
                                      seal_id=uuid.uuid4().hex)).encode()
                admin.sendall(b"FHR1" + struct.pack("!I", len(run)) + run)
                scratch_fd = os.open(scratch, os.O_DIRECTORY | os.O_RDONLY | os.O_CLOEXEC)
                try:
                    socket.send_fds(admin, [b"S"], [scratch_fd])
                finally:
                    os.close(scratch_fd)
                magic, size = struct.unpack("!4sI", exact(delivery, 8))
                if magic != b"FHR1" or not 1 <= size <= 4096:
                    raise ValueError("bad activation frame")
                record = json.loads(exact(delivery, size))
                raw, ancillary, flags, _ = delivery.recvmsg(1, socket.CMSG_SPACE(4), socket.MSG_CMSG_CLOEXEC)
                rights = array.array("i")
                try:
                    for level, kind, data in ancillary:
                        if (level, kind) != (socket.SOL_SOCKET, socket.SCM_RIGHTS):
                            raise ValueError("unexpected ancillary data")
                        rights.frombytes(data)
                    if raw != b"C" or flags & socket.MSG_CTRUNC or len(rights) != 1:
                        raise ValueError("bad activation fd")
                    with socket.socket(fileno=rights.pop()) as control:
                        pid, _, _ = struct.unpack("3i", control.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
                        cookie, = struct.unpack("=Q", control.getsockopt(socket.SOL_SOCKET, getattr(socket, "SO_COOKIE", 57), 8))
                        if pid != child.pid or record != dict(issuer_pid=pid, control_cookie=cookie):
                            raise ValueError("activation provenance mismatch")
                        admin.close()  # Keep control open: manager loss alone must cancel it.
                        if child.wait(timeout=6) == 0:
                            raise RuntimeError("incomplete admission reported success")
                        if b"folder manager lifeline lost" not in child.stderr.read(4096):
                            raise RuntimeError("issuer exited without a supervisor-loss diagnostic")
                finally:
                    for fd in rights:
                        os.close(fd)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait()
    print("Private activation verified; manager loss cancelled admission. No grant issued.")


if __name__ == "__main__":
    check(sys.argv[1])
