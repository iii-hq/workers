"""Copy inert bytes after systemd has removed the entire builder cgroup."""
import os
import pwd
import shutil
import stat
from contextlib import ExitStack

BASE = '/opt/r7-qualification'
uid = pwd.getpwnam('r7build').pw_uid
with ExitStack() as stack:
    directory = os.open(BASE + '/out', os.O_DIRECTORY | os.O_NOFOLLOW)
    stack.callback(os.close, directory)
    volume = os.fstat(directory).st_dev
    seen = set()
    for name in ('adapter', 'harness', 'iii-jail'):
        # O_PATH pins identity without opening a FIFO or invoking device drivers.
        fd = os.open(name, os.O_PATH | os.O_NOFOLLOW, dir_fd=directory)
        stack.callback(os.close, fd)
        s = os.fstat(fd)
        if not (stat.S_ISREG(s.st_mode) and s.st_uid == uid and s.st_dev == volume
                and s.st_nlink == 1 and s.st_ino not in seen and 0 < s.st_size <= 2**31):
            raise ValueError('invalid artifact: ' + name)
        seen.add(s.st_ino)
        dest = '/usr/local/libexec/iii/' if name == 'iii-jail' else '/infra/'
        with open(f'/proc/self/fd/{fd}', 'rb') as src, open(BASE + '/root' + dest + name, 'xb') as dst:
            shutil.copyfileobj(src, dst, 1024 * 1024)
            if dst.tell() != s.st_size:
                raise ValueError('short artifact')
            os.fchmod(dst.fileno(), 0o555)
