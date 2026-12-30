"""Read-only, base-owned observations for a single isolated qualification run.

Never signal a process or accept a PID, cgroup path or filename from the
candidate. The harness's ready/stop reports and the kernel observations are
both required; neither is a standalone attestation of arbitrary guest code.
"""
import errno
import hashlib
import os
import re
import select
import time
from pathlib import Path

LEAF = re.compile(r'iii-sealed-[0-9a-f]{32}\Z')


class Check(ValueError):
    """A failed base check. Its one argument is a string literal of the base
    (test_platform_stage_diagnostics checks every call), so a failure summary may
    name it; no other exception text ever leaves the verifier."""


def require(value, reason):
    if not value:
        raise Check(reason)


def ready(message, key, seal, boundary):
    require(isinstance(message, dict) and set(message) == {'stage', 'boundary', 'run'} and
            message['stage'] == 'started' and message['boundary'] == boundary,
            'missing expected boundary receipt')
    run = message['run']
    require(isinstance(run, dict) and set(run) == {'vm_id', 'instance', 'seal_id'} and
            run['vm_id'] == hashlib.sha256(key.encode()).hexdigest()[:32] and
            run['seal_id'] == seal and type(run['instance']) is int and
            0 < run['instance'] < 2**64, 'wrong start receipt')
    return run['vm_id'], run['instance']


def stopped(message, identity):
    require(isinstance(message, dict) and
            set(message) == {'stage', 'vm_id', 'instance', 'state', 'exit_code', 'signal'} and
            message['stage'] == 'stopped' and message['state'] == 'stopped' and
            type(message['instance']) is int and
            (message['vm_id'], message['instance']) == identity, 'wrong stop receipt')
    code, sig = message['exit_code'], message['signal']
    require((type(code) is int and 0 <= code <= 255 and sig is None) or
            (type(sig) is int and 0 < sig < 128 and code is None), 'no definite child exit')


def delegated_parent():
    member = Path('/proc/self/cgroup').read_text().splitlines()
    require(member == ['0::/system.slice/pt-accept.service/owner'], 'unexpected cgroup membership')
    return Path('/sys/fs/cgroup/system.slice/pt-accept.service')


def leaves(parent):
    return {p.name for p in parent.iterdir() if p.name.startswith('iii-sealed-')}


def field_at(directory, name):
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=directory)
    with os.fdopen(fd, 'r', encoding='ascii') as stream:
        text = stream.read(65537)
    require(len(text) <= 65536, 'unexpected kernel record')
    return text.splitlines()


def exited(pidfd):
    """A pidfd polls readable once its process has exited. poll(), not
    select(): the verifier may hold more than FD_SETSIZE descriptors. An
    invalid descriptor fails, as select() did."""
    poller = select.poll()
    poller.register(pidfd, select.POLLIN)
    events = poller.poll(0)
    if any(e & select.POLLNVAL for _, e in events):
        raise OSError(errno.EBADF, os.strerror(errno.EBADF))
    return bool(events)


class LeafWitness:
    def __init__(self, parent):
        self.parent = parent
        self.directory = None
        self.pids = []
        self.name = None
        require(not leaves(parent), 'qualification needs an unused delegated parent')

    def capture(self):
        names = leaves(self.parent)
        require(self.directory is None and len(names) == 1, 'expected one new sealed leaf')
        self.name, = names
        require(LEAF.fullmatch(self.name), 'unexpected sealed leaf name')
        self.directory = os.open(self.parent / self.name, os.O_RDONLY | os.O_DIRECTORY |
                                 os.O_NOFOLLOW | os.O_CLOEXEC)
        pids = field_at(self.directory, 'cgroup.procs')
        require(0 < len(pids) <= 512 and all(re.fullmatch(r'[1-9][0-9]*', p) for p in pids),
                'ready leaf has no live processes')
        for pid in pids:
            self.pids.append(os.pidfd_open(int(pid)))
        self.assert_live()

    def assert_live(self):
        require(self.directory is not None and leaves(self.parent) == {self.name},
                'sealed leaf disappeared or changed')
        a, b = os.fstat(self.directory), os.stat(self.parent / self.name, follow_symlinks=False)
        require((a.st_dev, a.st_ino) == (b.st_dev, b.st_ino) and
                'populated 1' in field_at(self.directory, 'cgroup.events'), 'sealed leaf is not live')
        require(any(not exited(pid) for pid in self.pids),
                'all captured processes exited before stop')

    def confirm_removed(self, deadline):
        require(self.directory is not None and self.pids, 'no live observation before stop')
        while time.monotonic() < deadline:
            names = leaves(self.parent)
            require(not (names - {self.name}), 'unexpected replacement leaf')
            if not names and all(exited(pid) for pid in self.pids):
                return
            time.sleep(0.025)
        raise Check('original processes or sealed leaf survived stop')

    def close(self):
        for pid in self.pids:
            os.close(pid)
        self.pids.clear()
        if self.directory is not None:
            os.close(self.directory)
            self.directory = None
