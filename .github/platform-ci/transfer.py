"""Copy inert bytes after systemd has removed the entire builder cgroup."""
import hashlib
import os
import pwd
import stat
import sys
from contextlib import ExitStack

BASE = '/opt/pt-qualification'
# The host adapter folder: the product root step runs <adapter folder>/iii-jail.
ADAPTER = BASE + '/adapter/'
IMAGE = BASE + '/root/infra/'
# Destinations per role. The image never gets a launcher: the acceptance unit
# binds the product-installed files at their fixed paths.
PLAN = {
    'reference': {'iii-jail': (ADAPTER,)},
    'candidate': {'adapter': (IMAGE, ADAPTER), 'harness': (IMAGE,), 'iii-jail': (ADAPTER,)},
}
# A door product's build adds both or neither (build.sh): the door beside the
# launcher, whose root step is `<adapter folder>/iii-door install`, and the
# EPOCH of its source, for the controller's signatures.
DOOR = {'iii-door': (ADAPTER,), 'EPOCH': (BASE + '/',)}
# EPOCH is one decimal u32 and LF; the controller reads it whole.
MAX_SIZE = {'EPOCH': 11}


def main(role):
    uid = pwd.getpwnam('ptbuild').pw_uid
    plan = dict(PLAN[role])
    with ExitStack() as stack:
        directory = os.open(BASE + '/out', os.O_DIRECTORY | os.O_NOFOLLOW)
        stack.callback(os.close, directory)
        door = [name for name in DOOR if name in os.listdir(directory)]
        if door not in ([], list(DOOR)):
            raise ValueError('partial door artifacts')
        plan.update({name: DOOR[name] for name in door})
        volume = os.fstat(directory).st_dev
        seen = set()
        for name, destinations in plan.items():
            # O_PATH pins identity without opening a FIFO or invoking device drivers.
            fd = os.open(name, os.O_PATH | os.O_NOFOLLOW, dir_fd=directory)
            stack.callback(os.close, fd)
            s = os.fstat(fd)
            if not (stat.S_ISREG(s.st_mode) and s.st_uid == uid and s.st_dev == volume
                    and s.st_nlink == 1 and s.st_ino not in seen
                    and 0 < s.st_size <= MAX_SIZE.get(name, 2**31)):
                raise ValueError('invalid artifact: ' + name)
            seen.add(s.st_ino)
            for dest in destinations:
                digest = hashlib.sha256()
                with open(f'/proc/self/fd/{fd}', 'rb') as src, open(dest + name, 'xb') as dst:
                    while chunk := src.read(1024 * 1024):
                        digest.update(chunk)
                        dst.write(chunk)
                    if dst.tell() != s.st_size:
                        raise ValueError('short artifact')
                    os.fchmod(dst.fileno(), 0o555)
                # Audit only; the controller compares installed files itself.
                print(f'Platform import {name} -> {dest}: sha256={digest.hexdigest()}')


if __name__ == '__main__':
    if len(sys.argv) != 2 or sys.argv[1] not in PLAN:
        raise SystemExit(2)
    main(sys.argv[1])
