# Copyright Motia LLC and/or licensed to Motia LLC under one or more
# contributor license agreements. Licensed under the Elastic License 2.0.
"""Embedded explicit publisher. No backing filenames, SSH, listener or mount discovery."""
import errno
import json
import os
import select
import socket
import stat
import struct
from importlib.metadata import version

# A deployment dependency, not something installed by the adapter. Use the
# reviewed libfuse3 binding for kernel requests; this file has no FUSE decoder.
if os.getuid() != os.geteuid() or os.geteuid() == 0:
    raise RuntimeError("the iii publisher must run as an unprivileged user")
if (version("pyfuse3"), version("trio")) != ("3.4.0", "0.27.0"):
    raise RuntimeError("the iii publisher requires pyfuse3 3.4.0 and trio 0.27.0")
import pyfuse3 as fuse
import trio

peer = socket.socket(fileno=0)
peer.settimeout(5)

def exact(n):
    result = bytearray()
    while len(result) < n:
        chunk = peer.recv(n - len(result))
        if not chunk:
            raise EOFError("iii store closed")
        result.extend(chunk)
    return result

def call(op, **fields):
    # No await inside a frame exchange: callbacks on this Trio thread never
    # interleave requests. Lost framing is terminal, not a retry on a new peer.
    try:
        b = json.dumps(dict(op=op, **fields), separators=(",", ":")).encode()
        peer.sendall(struct.pack(">I", len(b)) + b)
        n, = struct.unpack(">I", exact(4))
        if not 0 < n <= (2 * 1024 * 1024 + 512):
            raise ValueError("bad writer reply length")
        answer = json.loads(exact(n))
    except (OSError, EOFError, ValueError):
        fuse.terminate()
        raise fuse.FUSEError(errno.EIO)
    if "errno" in answer:
        raise fuse.FUSEError(answer["errno"])
    return answer["ok"]

def attrs(node, size):
    a = fuse.EntryAttributes()
    root = node == fuse.ROOT_INODE
    a.st_ino, a.generation, a.st_size = node, 1, size
    a.st_mode = (stat.S_IFDIR | 0o770) if root else (stat.S_IFREG | 0o660)
    a.st_nlink = 2 if root else 1
    a.st_uid, a.st_gid = os.geteuid(), os.getegid()
    a.attr_timeout = a.entry_timeout = 0
    return a

def file_info(node):
    info = fuse.FileInfo(fh=node)
    info.direct_io = True
    info.keep_cache = False
    return info

class Notes(fuse.Operations):
    enable_writeback_cache = False

    async def getattr(self, inode, ctx):
        return attrs(inode, call("Size", node=inode))

    async def lookup(self, parent_inode, name, ctx):
        if parent_inode != fuse.ROOT_INODE:
            raise fuse.FUSEError(errno.ENOTDIR)
        return attrs(*call("Lookup", name=name.hex()))

    async def opendir(self, inode, ctx):
        if inode != fuse.ROOT_INODE:
            raise fuse.FUSEError(errno.ENOTDIR)
        return inode

    async def readdir(self, fh, start_id, token):
        for node, name in call("List"):
            if node > start_id and not fuse.readdir_reply(token, bytes.fromhex(name), attrs(node, call("Size", node=node)), node):
                break

    async def create(self, parent_inode, name, mode, flags, ctx):
        if parent_inode != fuse.ROOT_INODE or stat.S_IFMT(mode) not in (0, stat.S_IFREG):
            raise fuse.FUSEError(errno.EACCES)
        node = call("Create", name=name.hex())
        return file_info(node), attrs(node, 0)

    async def open(self, inode, flags, ctx):
        if inode == fuse.ROOT_INODE:
            raise fuse.FUSEError(errno.EISDIR)
        call("Size", node=inode)
        if flags & os.O_TRUNC:
            call("Truncate", node=inode, size=0)
        return file_info(inode)

    async def read(self, fh, off, size):
        return bytes.fromhex(call("Read", node=fh, offset=off, count=min(size, 1024 * 1024)))

    async def write(self, fh, off, buf):
        if len(buf) > 1024 * 1024:
            raise fuse.FUSEError(errno.EFBIG)
        call("Write", node=fh, offset=off, bytes=buf.hex())
        return len(buf)

    async def setattr(self, inode, attr, fields, fh, ctx):
        if (not fields.update_size or fields.update_mode or fields.update_uid or fields.update_gid or fields.update_atime or fields.update_mtime):
            raise fuse.FUSEError(errno.EOPNOTSUPP)
        call("Truncate", node=inode, size=attr.st_size)
        return attrs(inode, attr.st_size)

    # Writes have already synced the store image before their replies.
    async def fsync(self, fh, datasync):
        call("Sync")
    async def flush(self, fh):
        call("Sync")
    async def release(self, fh): pass
    async def releasedir(self, fh): pass

async def monitor():
    # HUP/ERR is independent of receiving another filesystem request.
    poll = select.poll()
    poll.register(peer, select.POLLHUP | select.POLLERR)
    while not poll.poll(0):
        await trio.sleep(0.5)
    fuse.terminate()

async def run():
    async with trio.open_nursery() as nursery:
        nursery.start_soon(monitor)
        try:
            await fuse.main()
        finally:
            nursery.cancel_scope.cancel()

# libfuse3's pre-mounted /dev/fd/N form. No helper-selected placement.
fuse.init(Notes(), "/dev/fd/1", {"default_permissions"})
try:
    peer.sendall(b"P")
    trio.run(run)
finally:
    fuse.close(unmount=False)