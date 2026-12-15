"""Embedded jail view. No path, listener, writer operation or backing directory."""
import errno
import os
import socket
import stat
import struct
import time


class Status(OSError):
    """A complete per-operation error; unlike bad framing it does not retire the lane."""


class Reader:
    # iii-filesystem/live_read/channel.rs, one synchronous operation at a time.
    def __init__(self, peer):
        self.peer = peer

    def exact(self, size):
        buf = bytearray()
        while len(buf) < size:
            left = self.until - time.monotonic()
            if left <= 0:
                raise TimeoutError()
            self.peer.settimeout(left)
            data = self.peer.recv(size - len(buf))
            if not data:
                raise EOFError()
            buf.extend(data)
        return bytes(buf)

    def number(self, n):
        return int.from_bytes(self.exact(n), 'big')

    def name(self):
        name = self.exact(self.number(1))
        if not valid(name):
            raise ValueError('invalid entry')
        return name

    def call(self, request, reply):
        try:
            self.until = time.monotonic() + 5
            self.peer.settimeout(5)
            self.peer.sendall(request)
            status = self.number(1)
            if 1 <= status <= 5:
                raise Status((errno.ENOENT, errno.EACCES, errno.EFBIG, errno.ENOSPC, errno.EIO)[status-1], '')
            if status:
                raise ValueError('unexpected status')
            return reply()
        except Status:
            raise
        except (OSError, ValueError, EOFError):
            # Never retry on a lost boundary or reconnect. The owner watches HUP.
            self.peer.shutdown(socket.SHUT_RDWR)
            raise OSError(errno.EIO, 'filtered read transport lost')

    def entries(self):
        def items():
            count = self.number(2)
            if count > 1024:
                raise ValueError('listing too large')
            return [(self.number(8), self.name()) for _ in range(count)]
        return self.call(b'\x01', items)

    def lookup(self, name):
        if not valid(name):
            raise Status(errno.ENOENT, '')
        return self.call(bytes([2, len(name)]) + name, lambda: (self.number(8), self.number(8)))

    def size(self, ino):
        return self.call(struct.pack('>BQ', 3, ino), lambda: self.number(8))

    def read(self, ino, offset, size):
        size = min(size, 1024 * 1024)
        def data():
            length = self.number(4)
            if length > size:
                raise ValueError('read too large')
            return self.exact(length)
        return self.call(struct.pack('>BQQI', 4, ino, offset, size), data)


def valid(name):
    return 0 < len(name) <= 255 and name.lower() not in (b'.', b'..', b'.iii') and b'/' not in name and b'\0' not in name


def main():
    from importlib.metadata import version
    if os.getuid() != os.geteuid() or os.getuid() == 0 or (version('pyfuse3'), version('trio')) != ('3.4.0', '0.27.0'):
        raise RuntimeError('requires unprivileged system pyfuse3 3.4.0 and trio 0.27.0')
    import pyfuse3 as fuse
    import trio
    reader = Reader(socket.socket(fileno=0))

    def query(method, *args):
        try:
            return method(*args)
        except OSError as e:
            raise fuse.FUSEError(e.errno or errno.EIO) from e

    def attrs(ino, size):
        a = fuse.EntryAttributes()
        a.st_ino = a.generation = ino
        a.st_size = size
        a.st_mode = stat.S_IFDIR | 0o555 if ino == 1 else stat.S_IFREG | 0o444
        a.st_nlink = 2 if ino == 1 else 1
        a.attr_timeout = a.entry_timeout = 0
        return a

    class View(fuse.Operations):
        enable_writeback_cache = False

        async def getattr(self, inode, ctx):
            return attrs(inode, query(reader.size, inode))

        async def lookup(self, parent_inode, name, ctx):
            if parent_inode != 1:
                raise fuse.FUSEError(errno.ENOTDIR)
            return attrs(*query(reader.lookup, name))

        async def opendir(self, inode, ctx):
            if inode != 1:
                raise fuse.FUSEError(errno.ENOTDIR)
            query(reader.size, 1)
            return inode

        async def readdir(self, fh, start_id, token):
            for ino, name in query(reader.entries):
                if ino > start_id and not fuse.readdir_reply(token, name, attrs(ino, query(reader.size, ino)), ino):
                    break

        async def open(self, inode, flags, ctx):
            if flags & (os.O_ACCMODE | os.O_CREAT | os.O_TRUNC | os.O_APPEND):
                raise fuse.FUSEError(errno.EROFS)
            if inode == 1:
                raise fuse.FUSEError(errno.EISDIR)
            query(reader.size, inode)
            info = fuse.FileInfo(fh=inode)
            info.direct_io = True
            info.keep_cache = False
            return info

        async def read(self, fh, off, size):
            return query(reader.read, fh, off, size)

        async def statfs(self, ctx):
            result = fuse.StatvfsData()
            result.f_bsize = result.f_frsize = 4096
            result.f_namemax = 255
            return result

        async def flush(self, fh): pass
        async def release(self, fh): pass
        async def releasedir(self, fh): pass

    if reader.size(1) != 0:
        raise RuntimeError('invalid filtered root')
    # libfuse's pre-mounted device convention. Never invoke a mount utility.
    fuse.init(View(), '/dev/fd/1', {'default_permissions'})
    try:
        trio.run(fuse.main)
    finally:
        fuse.close(unmount=False)


if __name__ == '__main__':
    main()
