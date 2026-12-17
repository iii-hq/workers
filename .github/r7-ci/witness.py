"""Trusted functional verifier: the candidate transports receipts, not verdicts."""
import errno
import hashlib
import json
import os
import re
import resource
import secrets
import socket
import stat
import struct
import threading
import time
from contextlib import ExitStack

from observations import Check, LeafWitness, delegated_parent, ready, require, stopped

LARGE = 2 * 1024 * 1024 + 37  # deterministic size of disposable test data only
# peer.c's steps, in its STEPS order. The exact-file lanes send a failed
# step as this prefix and two digits; the folder lanes as its name in a JSON
# line. Only a key of this table crosses; the candidate carries the bytes,
# so the key is a diagnostic, never evidence.
PEER_FAILED = b'r7-peer-failed'
PEER_STEPS = {b'01': 'read-a', b'02': 'read-b', b'03': 'refuse-write-a', b'04': 'hide-sibling',
              b'05': 'write-request', b'06': 'held-inode-pwrite', b'07': 'refuse-write-b',
              b'08': 'reread-request', b'09': 'reread-b', b'10': 'open-rw-b', b'11': 'refuse-truncate-b',
              b'12': 'refuse-append-b', b'13': 'refuse-chmod-b', b'14': 'refuse-utimes-b',
              b'15': 'refuse-fallocate-b', b'16': 'refuse-shared-map-b', b'17': 'read-file',
              b'18': 'refuse-write-file', b'19': 'files-request', b'20': 'write-file', b'21': 'reread-file',
              b'22': 'select-lane', b'23': 'seed', b'24': 'ro-tree', b'25': 'ro-hidden', b'26': 'ro-create',
              b'27': 'ro-mkdir', b'28': 'ro-unlink', b'29': 'ro-rename', b'30': 'ro-chmod', b'31': 'ro-truncate',
              b'32': 'ro-open-write', b'33': 'rw-create', b'34': 'rw-mkdir', b'35': 'rw-write', b'36': 'rw-fsync',
              b'37': 'rw-truncate', b'38': 'rw-rename-file', b'39': 'rw-rename-dir', b'40': 'rw-unlink',
              b'41': 'rw-rmdir', b'42': 'rw-setid', b'43': 'rw-symlink', b'44': 'rw-link', b'45': 'rw-mkfifo',
              b'46': 'rw-reserved', b'47': 'rw-shared-write', b'48': 'rw-shared-read', b'49': 'move-open',
              b'50': 'move-step1', b'51': 'move-wait', b'52': 'move-write', b'53': 'move-gone', b'54': 'rw-tree',
              b'55': 'big-read', b'56': 'big-write', b'57': 'big-fsync', b'58': 'folders-tree', b'59': 'folder-rw',
              b'60': 'folder-ro', b'61': 'cross-rename', b'62': 'contract-b', b'63': 'write-b', b'64': 'live-read',
              b'65': 'live-wait', b'66': 'live-reread', b'67': 'live-new', b'68': 'groups'}
PEER_NAMES = frozenset(PEER_STEPS.values())
# The architectures of each scenario. exact-files: A RO and B RW on the VM.
# exact-ro: A and B RO on the jail. exact-rw: A RO and B RW on the jail. The
# rest run on both: host folders (tree-ro, tree-rw, big-file, many-folders),
# FILES exact files (many-files), and folders with exact files (mixed).
# jail-build: exact-ro, on an image the harness built in a jail first.
BOTH = ('x86_64', 'aarch64')
SCENARIOS = {'exact-files': ('x86_64',), 'exact-ro': ('aarch64',), 'exact-rw': ('aarch64',),
             'tree-ro': BOTH, 'tree-rw': BOTH, 'big-file': BOTH, 'many-files': BOTH, 'many-folders': BOTH,
             'mixed': BOTH, 'jail-build': ('aarch64',)}
# The groups lane: r7accept keeps one extra group (accept.sh), which the jail
# launcher drops through newgidmap. Every other lane has none.
GROUPS_LANE, EXTRA_GROUP = 'exact-ro', 'r7extra'
# The scenarios with a private exact project (execute.py makes it).
EXACT = ('exact-files', 'exact-ro', 'exact-rw', 'many-files', 'mixed', 'jail-build')
# The scenarios with host folders below TREE (Trees builds them before the
# harness starts). OUTSIDE is never granted; only tree-ro and tree-rw put
# files there, and the harness gets R7_OUTSIDE only on those.
FOLDER_LANES = ('tree-ro', 'tree-rw', 'big-file', 'many-folders', 'mixed')
OUTSIDE_LANES = ('tree-ro', 'tree-rw')
TREE, OUTSIDE = '/srv/r7-tree', '/srv/r7-outside'  # accept.sh makes both, on one filesystem
# Seconds from the harness's start to the verdict. jail-build's harness
# builds its image first.
LONG = ('big-file', 'many-files', 'jail-build')
# The cgroup leaf of a worker::build in a jail (the product's BuildLeaf).
BUILD_LEAF = re.compile(r'iii-build-[0-9a-f]{32}\Z')
# The fixed sizes of one run, equal to peer.c's. many-files: FILES exact
# files, RW when i % RW_EVERY == 0; the host rewrites the RO files in
# REREAD. many-folders: FOLDERS folders, RW when j % RW_FOLDER_EVERY == 0.
FILES, RW_EVERY, REREAD = 5000, 64, (1, 2500, 4999)
FOLDERS, RW_FOLDER_EVERY = 40, 4
MIB, BIG_MIB = 1 << 20, 256
BIG = {'x86_64': 1 << 30, 'aarch64': 256 << 20}  # big.bin: runner disk and time
LINE = 512  # peer.c's LINE_SIZE
LIVE = (b'v1', b'v2')  # tree-ro's live.txt before and after the host rewrites it in place
DRAIN = 5  # seconds for the stopped run's processes to let go of the host files
# mixed: group-writable grants on purpose (a umask 002 user); the product
# admits them (owner the euid or root, no o+w without sticky).
MIXED_RW_MODE, MIXED_B_MODE = 0o770, 0o660
CMDLINE = 256  # bytes of an uninspectable process's escaped cmdline in the failure note
CGROUP = '/sys/fs/cgroup'  # where the paths of /proc/<pid>/cgroup start
PATH = re.compile(r'[A-Za-z0-9._-]{1,64}(/[A-Za-z0-9._-]{1,64}){0,7}')
DIGEST = re.compile(r'[0-9a-f]{64}')
RW_TREE_FILES = tuple(f'{d}file-{i:02d}' for d, n in (('', 0), ('a/', 4), ('a/b/', 8), ('a/b/c/', 12))
                 for i in range(n, n + 4)) + ('p/file-16', 'p/file-17', 'p/q/file-18', 'p/q/file-19')


def deadline(scenario):
    return 300 if scenario in LONG else 120


def remaining(until):
    n = until - time.monotonic()
    if n <= 0:
        raise TimeoutError('qualification deadline')
    return n


def read_bytes(sock, n, until):
    data = bytearray()
    while len(data) < n:
        sock.settimeout(remaining(until))
        chunk = sock.recv(n - len(data))
        require(chunk, 'early end of evidence')
        data.extend(chunk)
    return bytes(data)


def peer_reply(sock, n, until, step):
    """One reply of n >= 16 bytes, or the failure frame of the peer's step."""
    head = read_bytes(sock, 16, until)
    if head.startswith(PEER_FAILED):
        step(PEER_STEPS.get(head[len(PEER_FAILED):], 'other'))
        raise Check('peer reported a failed step')
    return head + read_bytes(sock, n - 16, until)


def send_bytes(sock, value, until):
    sock.settimeout(remaining(until))
    sock.sendall(value)


def send(sock, value, until):
    body = json.dumps(value, separators=(',', ':')).encode('ascii')
    require(0 < len(body) <= 4096, 'invalid evidence metadata')
    send_bytes(sock, struct.pack('>I', len(body)) + body, until)


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), 'duplicate evidence key')
    return result


def receive(sock, until, *, after_length=None):
    n, = struct.unpack('>I', read_bytes(sock, 4, until))
    require(0 < n <= 4096, 'invalid evidence metadata length')
    if after_length is not None:
        after_length()
    return json.loads(read_bytes(sock, n, until), object_pairs_hook=unique)


def open_at(stack, parent, name, flags, mode=0o600):
    # All arguments are fixed fixture names.
    fd = os.open(name, flags | os.O_NOFOLLOW | os.O_CLOEXEC, mode, dir_fd=parent)
    stack.callback(os.close, fd)
    return fd


def owner(fd):
    st = os.fstat(fd)
    return st.st_mode, st.st_uid, st.st_gid


def write_all(fd, data):
    with os.fdopen(os.dup(fd), 'wb', buffering=0) as dest:
        view = memoryview(data)
        while view:
            n = dest.write(view)
            require(n and n <= len(view), 'incomplete fixture write')
            view = view[n:]


def create_file(stack, directory, name, data):
    fd = open_at(stack, directory, name, os.O_CREAT | os.O_EXCL | os.O_RDWR)
    write_all(fd, data)
    return fd


def confirm_bytes(fd, expected):
    require(os.fstat(fd).st_size == len(expected), 'unexpected witness length')
    pos = 0
    while pos < len(expected):
        value = os.pread(fd, min(len(expected) - pos, 65536), pos)
        require(value and value == expected[pos:pos + len(value)], 'witness bytes changed')
        pos += len(value)


def listen(stack):
    s = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_STREAM))
    s.bind(('127.0.0.1', 0))
    s.listen(1)
    return s


def start_and_witness(ctrl, leaf, key, seal, boundary, until, mark):
    # Marks 72, 78-81 are independent base observations.
    mark(72)
    send(ctrl, {'stage': 'start'}, until)
    mark(78)
    message = receive(ctrl, until, after_length=lambda: mark(79))
    mark(80)
    # Only in this state, on this run's private socket. Never render its contents.
    if isinstance(message, dict) and message.get('stage') == 'start-failed':
        code = message.get('code')
        require(set(message) == {'stage', 'code'} and type(code) is int and 1 <= code <= 24,
                'invalid startup refusal')
        mark(89 + code)  # 90-113: candidate-reported hints, never verifier observations.
        raise Check('candidate reported startup failure')
    identity = ready(message, key, seal, boundary)
    mark(81)
    leaf.capture()
    return identity


def unchanged(files):
    """Bytes, size, mode and owner of each held host file."""
    for fd, value, meta in files:
        confirm_bytes(fd, value)
        require(owner(fd) == meta, 'granted file mode or owner changed')


def room_for(n):
    """The verifier holds every granted file open. Its own soft limit only: the
    harness started before verify() and keeps the unit's limit."""
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    if soft != resource.RLIM_INFINITY and soft < n:
        require(hard == resource.RLIM_INFINITY or hard >= n, 'open file limit below the file cap')
        resource.setrlimit(resource.RLIMIT_NOFILE, (n, hard))


def held_write(sock, files, stack, request, until, step):
    """The host replaces B by name; a positional write of more than 2 MiB and
    its read-back must reach only the original B."""
    os.rename('b', 'held-b', src_dir_fd=files, dst_dir_fd=files)
    substitute = secrets.token_bytes(16)
    replacement = create_file(stack, files, 'b', substitute)
    payload = secrets.token_bytes(LARGE)
    send_bytes(sock, request + struct.pack('>I', len(payload)) + payload, until)
    require(peer_reply(sock, len(payload), until, step) == payload, 'peer did not read back the write')
    return replacement, substitute, payload


# The bytes the peer writes into a folder, as peer.c derives them from the
# verifier's seed and a fixed tag: chunk k (1 MiB) is the block with its
# first 8 bytes set to k; the block is SHA-256(seed | tag | i) for i < 32768.
def pattern_chunks(seed, tag, size):
    t = tag.encode('ascii')
    block = b''.join(hashlib.sha256(seed + t + struct.pack('>I', i)).digest() for i in range(MIB // 32))
    for k, at in enumerate(range(0, size, MIB)):
        yield (struct.pack('>Q', k) + block[8:])[:size - at]


def pattern(seed, tag, size):
    return b''.join(pattern_chunks(seed, tag, size))


def pattern_sha256(seed, tag, size):
    h = hashlib.sha256()
    for chunk in pattern_chunks(seed, tag, size):
        h.update(chunk)
    return h.hexdigest()


def sha(data):
    return hashlib.sha256(data).hexdigest()


def digest(fd):
    h, pos = hashlib.sha256(), 0
    while True:
        chunk = os.pread(fd, MIB, pos)
        if not chunk:
            return h.hexdigest()
        h.update(chunk)
        pos += len(chunk)


def host_tree(root):
    """Every entry below an open host directory, without following a symlink:
    path -> (kind, SHA-256 / link target / file type, mode, on another mount)."""
    tree, top = {}, os.fstat(root).st_dev

    def visit(fd, prefix):
        for name in sorted(os.listdir(fd)):
            st = os.stat(name, dir_fd=fd, follow_symlinks=False)
            rel, mode = prefix + name, stat.S_IMODE(st.st_mode)
            with ExitStack() as stack:
                if stat.S_ISDIR(st.st_mode):
                    tree[rel] = ('dir', None, mode, st.st_dev != top)
                    visit(open_at(stack, fd, name, os.O_RDONLY | os.O_DIRECTORY), rel + '/')
                elif stat.S_ISREG(st.st_mode):
                    f = open_at(stack, fd, name, os.O_RDONLY | os.O_NONBLOCK)
                    require(stat.S_ISREG(os.fstat(f).st_mode), 'host tree changed')
                    tree[rel] = ('file', digest(f), mode, st.st_dev != top)
                elif stat.S_ISLNK(st.st_mode):
                    tree[rel] = ('link', os.readlink(name, dir_fd=fd), mode, False)
                else:
                    tree[rel] = ('other', stat.S_IFMT(st.st_mode), mode, False)
    visit(root, '')
    return tree


def view(tree, prefix=''):
    """What the guest may see of a host tree: its directories and regular
    files, but no .iii name (in any case), symlink, special file or inner
    mount, and nothing below one."""
    seen, hidden = {}, []
    for rel, (kind, detail, _, mounted) in tree.items():
        if (kind not in ('dir', 'file') or mounted or '.iii' in rel.lower().split('/')
                or any(rel.startswith(h + '/') for h in hidden)):
            hidden.append(rel)
            continue
        seen[prefix + rel] = (kind, detail if kind == 'file' else None)
    return seen


def clean(tree):
    """No object of a kind or mode the worker may not create in an RW folder."""
    require(all(kind in ('dir', 'file') and not mounted and not mode & 0o6000
                and '.iii' not in rel.lower().split('/') for rel, (kind, _, mode, mounted) in tree.items()),
            'run created a forbidden object')


class Lines:
    """The folder lanes' peer results: one JSON line per check, in order."""

    def __init__(self, sock, until, step):
        self.sock, self.until, self.step, self.buffer = sock, until, step, bytearray()

    def named(self, name):
        self.step(name if name in PEER_NAMES else 'other')

    def next(self):
        while b'\n' not in self.buffer:
            require(len(self.buffer) <= LINE, 'invalid peer result')
            self.sock.settimeout(remaining(self.until))
            chunk = self.sock.recv(4096)
            if not chunk:
                # A failure before the lane ran is an exact-lane frame.
                frame = bytes(self.buffer)
                if len(frame) == 16 and frame.startswith(PEER_FAILED):
                    self.step(PEER_STEPS.get(frame[len(PEER_FAILED):], 'other'))
                    raise Check('peer reported a failed step')
                raise Check('early end of evidence')
            self.buffer.extend(chunk)
        raw, _, rest = bytes(self.buffer).partition(b'\n')
        self.buffer = bytearray(rest)
        require(len(raw) < LINE, 'invalid peer result')
        try:
            message = json.loads(raw.decode('ascii'), object_pairs_hook=unique)
        except (UnicodeDecodeError, json.JSONDecodeError):
            raise Check('invalid peer result') from None
        require(isinstance(message, dict) and isinstance(message.get('check'), str), 'invalid peer result')
        if message.get('ok') is False:
            require(set(message) == {'check', 'ok'}, 'invalid peer result')
            self.named(message['check'])
            raise Check('peer reported a failed step')
        return message

    def expect(self, name, keys):
        message = self.next()
        if message['check'] != name or set(message) != {'check', *keys}:
            self.named(name)
            raise Check('unexpected peer result')
        return message

    def ok(self, name):
        require(self.expect(name, ('ok',))['ok'] is True, 'unexpected peer result')

    def digest(self, name, expected):
        if self.expect(name, ('sha256',))['sha256'] != expected:
            self.named(name)
            raise Check('peer did not read the granted bytes')

    def setid(self, name):
        """chmod 4755 on an RW file: 'refused' (EPERM, the mode unchanged) or
        'cleared' (done, the set-ID bits dropped: 0755). The peer checks its
        view; after stop the host checks the file against its own reads."""
        outcome = self.expect(name, ('setid',))['setid']
        # Transitional: 'cleared' is today's VM answer. Remove it after
        # workers#2316 (EPERM on the VM and the jail) merges.
        if outcome not in ('refused', 'cleared'):
            self.named(name)
            raise Check('unexpected peer result')
        return outcome

    def tree(self, name, expected):
        """The peer's listing (path -> kind, SHA-256) must equal the host's view."""
        listing = {}
        while True:
            message = self.next()
            if message.get('check') == name and set(message) == {'check', 'count'}:
                require(type(message['count']) is int and message['count'] == len(listing), 'invalid peer result')
                break
            path, kind = message.get('path'), message.get('kind')
            keys = {'check', 'path', 'kind'} | ({'sha256'} if kind == 'file' else set())
            if (message['check'] != name or set(message) != keys or not isinstance(path, str)
                    or not PATH.fullmatch(path) or path in listing
                    or kind not in ('dir', 'file', 'other')
                    or (kind == 'file' and not DIGEST.fullmatch(str(message['sha256'])))):
                self.named(name)
                raise Check('unexpected peer result')
            listing[path] = (kind, message.get('sha256'))
        if listing != expected:
            self.named(name)
            raise Check('peer view differs from the host tree')


class Trees:
    """The host folders of one run, below TREE (and OUTSIDE), built before the
    harness starts. The verifier keeps their snapshots and moves no folder
    except tree-rw's moving, at the peer's step1."""

    def __init__(self, scenario, arch):
        self.scenario, self.stack = scenario, ExitStack()
        self.dirs, self.before, self.content = {}, {}, {}
        self.setid = self.setid_before = None  # tree-rw: the chmod 4755 outcome; the host's (mode, dev, ino) before it
        self.env = {'R7_TREE': TREE}
        try:
            self.tree = self.root(TREE)
            entries = ['ro'] if scenario == 'tree-ro' else []
            require(sorted(os.listdir(self.tree)) == entries, 'ineligible host tree')
            # accept.sh makes OUTSIDE for every folder lane; only tree-ro and
            # tree-rw use it, and no lane may write to it.
            self.outside = self.root(OUTSIDE)
            require(not os.listdir(self.outside) and
                    os.fstat(self.outside).st_dev == os.fstat(self.tree).st_dev, 'ineligible host tree')
            if scenario in OUTSIDE_LANES:
                self.env['R7_OUTSIDE'] = OUTSIDE
            getattr(self, 'build_' + scenario.replace('-', '_'))(arch)
            self.names = sorted(os.listdir(self.tree))
            for name, fd in self.dirs.items():
                self.before[name] = host_tree(fd)
            self.before['outside'] = host_tree(self.outside)
        except BaseException:
            self.stack.close()
            raise

    def close(self):
        self.stack.close()

    def root(self, path):
        fd = open_at(self.stack, None, path, os.O_RDONLY | os.O_DIRECTORY)
        st = os.fstat(fd)
        require(st.st_uid == os.geteuid() and stat.S_IMODE(st.st_mode) == 0o700 and
                os.path.realpath(path) == path, 'ineligible host tree')
        return fd

    def folder(self, name):
        if name not in self.dirs:
            os.mkdir(name, 0o755, dir_fd=self.tree)
            self.dirs[name] = open_at(self.stack, self.tree, name, os.O_RDONLY | os.O_DIRECTORY)
        return self.dirs[name]

    def put(self, root, rel, data):
        """A fixture file at rel below root; its parents are made."""
        with ExitStack() as stack:
            fd = root
            *parents, name = rel.split('/')
            for part in parents:
                try:
                    os.mkdir(part, 0o755, dir_fd=fd)
                except FileExistsError:
                    pass
                fd = open_at(stack, fd, part, os.O_RDONLY | os.O_DIRECTORY)
            create_file(stack, fd, name, data)
        self.content[(root, rel)] = data

    def dir_of(self, stack, root, rel):
        fd = root
        for part in rel.split('/'):
            fd = open_at(stack, fd, part, os.O_RDONLY | os.O_DIRECTORY)
        return fd

    def nested(self, root):
        """d0 to d9 with ten files each, and a/x and a/b/c/deep.txt (depth 4)."""
        for i in range(10):
            for k in range(10):
                self.put(root, f'd{i}/file-{k}.txt', secrets.token_bytes(1 + secrets.randbelow(4096)))
        self.put(root, 'a/x', secrets.token_bytes(64))
        self.put(root, 'a/b/c/deep.txt', secrets.token_bytes(64))

    def build_tree_ro(self, _):
        # accept.sh (root) mounted a tmpfs on ro/mnt: an inner mount the view hides.
        self.dirs['ro'] = ro = open_at(self.stack, self.tree, 'ro', os.O_RDONLY | os.O_DIRECTORY)
        require(os.listdir(ro) == ['mnt'], 'ineligible host tree')
        with ExitStack() as stack:
            mnt = open_at(stack, ro, 'mnt', os.O_RDONLY | os.O_DIRECTORY)
            require(not os.listdir(mnt) and os.fstat(mnt).st_dev != os.fstat(ro).st_dev, 'ineligible host tree')
            self.nested(ro)
            a = self.dir_of(stack, ro, 'a')
            os.symlink('/etc', 'link-out', dir_fd=ro)
            os.symlink('/etc/hostname', 'link-file', dir_fd=a)
            self.put(ro, 'a/.iii/secret', secrets.token_bytes(16))
            self.put(ro, 'a/b/.IIi', secrets.token_bytes(16))
            os.link('x', 'hard', src_dir_fd=a, dst_dir_fd=ro, follow_symlinks=False)
            self.put(self.outside, 'target', secrets.token_bytes(64))
            os.link('target', 'out-hard', src_dir_fd=self.outside, dst_dir_fd=ro, follow_symlinks=False)
            self.put(ro, 'mnt/inner.txt', secrets.token_bytes(16))
            self.put(ro, 'live.txt', LIVE[0])

    def build_tree_rw(self, _):
        rw = self.folder('rw')
        for rel in RW_TREE_FILES:  # At least 8 bytes: the peer truncates file-08 to 5.
            self.put(rw, rel, secrets.token_bytes(8 + secrets.randbelow(4089)))
        os.mkdir('empty', 0o755, dir_fd=rw)
        self.put(self.outside, 'victim', secrets.token_bytes(64))
        os.link('victim', 'shared', src_dir_fd=self.outside, dst_dir_fd=rw, follow_symlinks=False)
        self.put(rw, 'moving/f', secrets.token_bytes(MIB))

    def build_big_file(self, arch):
        big, h = self.folder('big'), hashlib.sha256()
        self.folder('bigw')
        with ExitStack() as stack:
            fd = open_at(stack, big, 'big.bin', os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            for _ in range(BIG[arch] // MIB):
                chunk = os.urandom(MIB)
                h.update(chunk)
                write_all(fd, chunk)
        self.big_sha = h.hexdigest()
        self.env['R7_BIG_FILE_SHA256'] = self.big_sha

    def build_many_folders(self, _):
        for j in range(FOLDERS):
            root = self.folder(f'f{j:02d}')
            for rel in ('top.txt', 'a/mid.txt', 'a/b/low.txt'):
                self.put(root, rel, secrets.token_bytes(32))

    def build_mixed(self, _):
        self.nested(self.folder('ro'))
        rw = self.folder('rw')
        os.fchmod(rw, MIXED_RW_MODE)
        for rel in ('top.txt', 'a/file-1', 'a/b/file-2'):
            self.put(rw, rel, secrets.token_bytes(64))

    def after(self, name):
        return host_tree(self.dirs[name])

    def live_update(self, step):
        """At the peer's live-read: live.txt gets new bytes in place (same
        inode), then live-new.txt and live.done appear. The RO view must show
        them: no copy of the tree taken at start."""
        step('live-update')
        ro, new = self.dirs['ro'], secrets.token_bytes(64)
        try:
            with ExitStack() as stack:
                fd = open_at(stack, ro, 'live.txt', os.O_WRONLY | os.O_TRUNC)
                write_all(fd, LIVE[1])
                os.fsync(fd)
            self.put(ro, 'live-new.txt', new)
            self.put(ro, 'live.done', b'')
        except OSError:
            raise Check('host tree changed') from None
        # Nothing else changed; this is the RO tree the host checks after stop.
        want = dict(self.before['ro'], **{'live.txt': ('file', sha(LIVE[1])) + self.before['ro']['live.txt'][2:],
                                          'live-new.txt': ('file', sha(new), 0o600, False),
                                          'live.done': ('file', sha(b''), 0o600, False)})
        now = host_tree(ro)
        require(now == want, 'host tree changed')
        self.before['ro'] = now

    def move_out(self, step):
        """At the peer's step1: moving leaves the folder (same filesystem),
        then step1.done tells the peer. The peer wrote nothing to f before."""
        step('move-out')
        rw = self.dirs['rw']
        with ExitStack() as stack:
            try:
                moving = open_at(stack, rw, 'moving', os.O_RDONLY | os.O_DIRECTORY)
                made = os.stat('step1', dir_fd=moving, follow_symlinks=False)
                held = digest(open_at(stack, moving, 'f', os.O_RDONLY))
            except FileNotFoundError:
                raise Check('peer step not on the host') from None
            require(stat.S_ISREG(made.st_mode) and held == sha(self.content[(rw, 'moving/f')]),
                    'peer step not on the host')
            os.rename('moving', 'moved', src_dir_fd=rw, dst_dir_fd=self.outside)
            create_file(stack, rw, 'step1.done', b'')


def unit_processes(parent, me):
    """Every process of the unit's cgroup tree but the verifier, from the
    kernel's lists: a process that /proc hides is still listed here. An
    OSError (or ValueError) when a part of the tree cannot be read."""
    pids, todo = set(), [str(parent)]
    while todo:
        directory = todo.pop()
        try:
            with os.scandir(directory) as entries:
                todo.extend(e.path for e in entries if e.is_dir(follow_symlinks=False))
            with open(os.path.join(directory, 'cgroup.procs'), encoding='ascii') as f:
                pids.update(int(word) for word in f.read().split())
        except FileNotFoundError:
            continue  # Removed while we read: no process in it.
    pids.discard(me)
    return sorted(pids)


def mount_ns():
    return os.readlink('/proc/self/ns/mnt')


def hold(pid, roots, allowed, mine):
    """How one process still holds a path at or below a root, for each of its
    live threads: 'mount' (another mount namespace, where paths differ),
    'fd', 'cwd', 'root' or 'map'; else None. An OSError when /proc does not
    show it (or it is gone: the next listing drops it). Only the exact
    project's own descriptor (allowed) is the harness's by contract."""
    def below(path):
        path = path.removesuffix(' (deleted)')
        return any(path == r or path.startswith(r + '/') for r in roots)
    for tid in os.listdir(f'/proc/{pid}/task'):
        task = f'/proc/{pid}/task/{tid}'
        try:
            with open(task + '/stat', 'rb') as f:
                if f.read().rpartition(b')')[2].split()[:1] in ([b'Z'], [b'X']):
                    continue  # An ended thread holds nothing; a live one may outlive the leader.
            if os.readlink(task + '/ns/mnt') != mine:
                return 'mount'
            for n in os.listdir(task + '/fd'):
                try:
                    target = os.readlink(f'{task}/fd/{n}')
                except FileNotFoundError:
                    continue  # Closed while we read.
                if below(target) and target != allowed:
                    return 'fd'
            if below(os.readlink(task + '/cwd')):
                return 'cwd'
            if below(os.readlink(task + '/root')):
                return 'root'
            with open(task + '/maps', encoding='utf-8', errors='replace') as f:
                for line in f:
                    fields = line.rstrip('\n').split(None, 5)
                    if len(fields) == 6 and below(fields[5]):
                        return 'map'
        except FileNotFoundError:
            continue  # The thread ended while we read.
    return None


def escape(raw):
    """Bytes as one token of printable ASCII: every other byte, space, `#` and
    the backslash as \\xNN."""
    return ''.join(chr(b) if 0x21 <= b <= 0x7e and b not in b'#\\' else f'\\x{b:02x}' for b in raw)


def bounded(raw, limit):
    """escape(raw), cut at a whole escape to at most limit characters; 'empty'
    for no bytes."""
    text = ''
    for b in raw:
        part = escape(bytes([b]))
        if len(text) + len(part) > limit:
            break
        text += part
    return text or 'empty'


def started(pid):
    """The process's start time (/proc/<pid>/stat field 22): a reused pid
    has another."""
    with open(f'/proc/{pid}/stat', 'rb') as f:
        return int(f.read(4096).rpartition(b')')[2].split()[19])


def member(pid, parent):
    """Whether the process's cgroup (v2) is at or below the unit's tree."""
    with open(f'/proc/{pid}/cgroup', 'rb') as f:
        for line in f.read(4096).splitlines():
            if line.startswith(b'0::/'):
                path = os.path.normpath(CGROUP + line[3:].decode('ascii'))
                return path == os.path.normpath(parent) or path.startswith(os.path.normpath(parent) + '/')
    return False


def same(pid, first, parent):
    """Whether pid is still the unit process first seen with start time first."""
    try:
        return started(pid) == first and member(pid, parent)
    except (OSError, ValueError, IndexError):
        return False


def unseen(pid, error, first, parent):
    """Best-effort facts on a unit process that stayed uninspectable, for the
    failure summary only (accept.detail); never part of a verdict. A fact
    that cannot be read is unreadable(<errno>). The facts are published only
    when the start time read when the pid was first seen (first) is the same
    before and after the reads, and the process is in the unit's cgroup
    tree; else only that the pid was reused or exited. Reading cmdline can
    wait on the process's memory lock; the unit's RuntimeMaxSec bounds that
    wait (the run fails either way)."""
    def name(number):
        return errno.errorcode.get(number, str(number))
    if pid is None:
        return f'drain cgroup=unreadable({name(getattr(error, "errno", None) or errno.EINVAL)})'
    head = f'drain pid={pid} errno={name(error.errno)}'
    if isinstance(first, OSError):
        return f'{head} process=unidentified({name(first.errno)})'
    if not same(pid, first, parent):
        return f'{head} process=reused-or-exited'
    facts = [head]
    try:
        with open(f'/proc/{pid}/status', 'rb') as f:
            status = dict(line.partition(b':')[::2] for line in f.read(16384).splitlines())
        for key in ('Name', 'State', 'Uid', 'NSpid', 'PPid'):
            value = status.get(key.encode())
            facts.append(f'{key.lower()}=' + ('absent' if value is None else bounded(value.strip(), 64)))
    except OSError as e:
        facts += [f'{key}=unreadable({name(e.errno)})' for key in ('name', 'state', 'uid', 'nspid', 'ppid')]
    try:
        with open(f'/proc/{pid}/cmdline', 'rb') as f:
            facts.append('cmdline=' + bounded(f.read(CMDLINE), CMDLINE))
    except OSError as e:
        facts.append(f'cmdline=unreadable({name(e.errno)})')
    if not same(pid, first, parent):
        return f'{head} process=reused-or-exited'
    return ' '.join(facts)


def drained(parent, roots, allowed, until):
    """After stop, no other process of the unit (the folder proxy, the exact
    owner, the harness) holds a host file of the run: no descriptor, working
    or root directory or mapping at or below a root, and no process in
    another mount namespace. A short bounded wait. Evidence against a leak,
    not proof against a hostile candidate (a descriptor in flight on a
    socket, for example, is in no table)."""
    mine = mount_ns()
    end = min(until, time.monotonic() + DRAIN)
    while True:
        found = []  # (kind, pid, error, start time or the OSError of its read)
        try:
            pids = unit_processes(parent, os.getpid())
        except (OSError, ValueError) as e:
            found.append(('hidden', None, e, None))
            pids = []
        for pid in pids:
            try:
                first = started(pid)  # Binds a failure note to this process.
            except (ValueError, IndexError):
                first = OSError(errno.EINVAL, 'stat')
            except OSError as e:
                first = e
            try:
                if kind := hold(pid, roots, allowed, mine):
                    found.append((kind, pid, None, first))
            except OSError as e:
                found.append(('hidden', pid, e, first))
        if not found:
            return
        if time.monotonic() >= end:
            break
        time.sleep(0.1)
    kind, pid, error, first = found[0]
    if kind == 'mount':
        raise Check('a process runs in another mount namespace after stop')
    if kind == 'fd':
        raise Check('a process holds a host file open after stop')
    if kind == 'cwd':
        raise Check('a process works in a host folder after stop')
    if kind == 'root':
        raise Check('a process has its root in a host folder after stop')
    if kind == 'map':
        raise Check('a process maps a host file after stop')
    failure = Check('a process of the unit could not be inspected')
    try:
        failure.note = unseen(pid, error, first, parent)  # Why, for accept.detail only; the run still fails.
    except Exception:
        pass
    raise failure


def tree_ro(peer, trees, step):
    peer.tree('ro-tree', view(trees.before['ro']))
    for name in ('ro-hidden', 'ro-create', 'ro-mkdir', 'ro-unlink', 'ro-rename', 'ro-chmod', 'ro-truncate',
                 'ro-open-write'):
        peer.ok(name)
    peer.digest('live-read', sha(LIVE[0]))
    trees.live_update(step)
    peer.ok('live-wait')
    peer.digest('live-reread', sha(LIVE[1]))
    peer.digest('live-new', sha(trees.content[(trees.dirs['ro'], 'live-new.txt')]))


def rw_expected(trees, seed):
    """tree-rw's folder after the peer's changes and the move-out."""
    rw = trees.dirs['rw']
    tree = view(trees.before['rw'])
    tree['created.txt'] = ('file', sha(pattern(seed, 'created.txt', 64)))
    for d in ('m1', 'm1/m2', 'm1/m2/m3', 'm1/m2/m3/m4'):
        tree[d] = ('dir', None)
    tree['m1/m2/m3/m4/ten.bin'] = ('file', pattern_sha256(seed, 'ten.bin', 10 * MIB))
    tree['a/b/file-08'] = ('file', sha(trees.content[(rw, 'a/b/file-08')][:5]))
    tree['p/file-04'] = tree.pop('a/file-04')
    for rel in [r for r in tree if r == 'p/q' or r.startswith('p/q/')]:
        tree['a/q' + rel[3:]] = tree.pop(rel)
    for rel in [r for r in tree if r in ('file-00', 'empty', 'moving') or r.startswith('moving/')]:
        del tree[rel]
    tree['step1.done'] = ('file', sha(b''))
    return tree


def tree_rw(peer, trees, seed, step):
    for name in ('rw-create', 'rw-mkdir', 'rw-write', 'rw-fsync', 'rw-truncate', 'rw-rename-file', 'rw-rename-dir',
                 'rw-unlink', 'rw-rmdir'):
        peer.ok(name)
    # The host reads the mode before the peer's chmod 4755; the peer waits for 'S'.
    step('rw-setid')
    made = os.stat('created.txt', dir_fd=trees.dirs['rw'], follow_symlinks=False)
    require(stat.S_ISREG(made.st_mode) and not made.st_mode & 0o6000, 'run created a forbidden object')
    trees.setid_before = (stat.S_IMODE(made.st_mode), made.st_dev, made.st_ino)
    send_bytes(peer.sock, b'S', peer.until)
    trees.setid = peer.setid('rw-setid')
    for name in ('rw-symlink', 'rw-link', 'rw-mkfifo', 'rw-reserved', 'rw-shared-write'):
        peer.ok(name)
    peer.digest('rw-shared-read', sha(trees.content[(trees.outside, 'victim')]))
    peer.ok('move-open')
    peer.ok('move-step1')
    trees.move_out(step)
    for name in ('move-wait', 'move-write', 'move-gone'):
        peer.ok(name)
    expected = rw_expected(trees, seed)
    peer.tree('rw-tree', expected)
    return expected


def tree_rw_after(trees, seed, expected, step):
    host = trees.after('rw')
    clean(host)
    # created.txt after chmod 4755: on EPERM, the same file (dev, ino) with
    # the mode the host read before it; on success (transitional, until
    # workers#2316), exactly 0755.
    mode, dev, ino = trees.setid_before
    refused = trees.setid == 'refused'
    require(view(host) == expected and stat.S_IMODE(host['created.txt'][2]) == (mode if refused else 0o755),
            'host tree differs from the peer view')
    if refused:
        now = os.stat('created.txt', dir_fd=trees.dirs['rw'], follow_symlinks=False)
        require((now.st_dev, now.st_ino) == (dev, ino), 'host file replaced during the run')
    # Outside: the victim, and the moved folder with at most ONE write of
    # 1 MiB or less into f after the move (the peer's one attempt, at 0).
    step('move-out')
    outside = host_tree(trees.outside)
    victim = trees.content[(trees.outside, 'victim')]
    require(set(outside) == {'victim', 'moved', 'moved/f', 'moved/step1'} and
            outside['victim'] == trees.before['outside']['victim'] and outside['victim'][1] == sha(victim) and
            outside['moved/step1'][:2] == ('file', sha(b'')), 'outside tree changed')
    original = trees.content[(trees.dirs['rw'], 'moving/f')]
    with ExitStack() as stack:
        moved = trees.dir_of(stack, trees.outside, 'moved')
        f = open_at(stack, moved, 'f', os.O_RDONLY)
        final = os.pread(f, 2 * MIB, 0)
    written = pattern(seed, 'moved', MIB)
    k = 0
    while k < len(final) and k < MIB and final[k] == written[k]:
        k += 1
    require(len(final) == MIB and final[k:] == original[k:], 'more than one write after the move')


def big_file(peer, trees):
    peer.digest('big-read', trees.big_sha)
    peer.ok('big-write')
    peer.ok('big-fsync')


def many_folders(peer, trees):
    expected = {}
    for j in range(FOLDERS):
        name = f'f{j:02d}'
        expected.update(view(trees.before[name], prefix=name + '/'))
    peer.tree('folders-tree', expected)
    for j in range(FOLDERS):
        peer.ok('folder-ro' if j % RW_FOLDER_EVERY else 'folder-rw')
    peer.ok('cross-rename')


def mixed_rw_expected(trees, seed):
    tree = view(trees.before['rw'])
    tree['a/x'] = ('file', sha(pattern(seed, 'x', 64)))
    return tree


def trees_after(scenario, trees, label, seed, expected, step):
    """The host folders after the stop receipt."""
    step('host-tree')
    # Nothing new at the top of TREE: the lane's folders and the workspace.
    require(sorted(os.listdir(trees.tree)) == sorted(trees.names + [label]), 'host tree changed')
    if scenario != 'tree-rw':  # tree-rw's moved folder is checked below.
        require(host_tree(trees.outside) == trees.before['outside'], 'outside tree changed')
    if scenario == 'tree-ro':
        require(trees.after('ro') == trees.before['ro'], 'host tree changed')
    elif scenario == 'tree-rw':
        tree_rw_after(trees, seed, expected, step)
    elif scenario == 'big-file':
        require(trees.after('big') == trees.before['big'], 'host tree changed')
        out = trees.after('bigw')
        require(set(out) == {'out.bin'} and out['out.bin'][:2] == ('file', pattern_sha256(seed, 'out.bin', BIG_MIB * MIB)),
                'host tree differs from the peer view')
    elif scenario == 'many-folders':
        for j in range(FOLDERS):
            name = f'f{j:02d}'
            host = trees.after(name)
            if j % RW_FOLDER_EVERY:
                require(host == trees.before[name], 'host tree changed')
                continue
            clean(host)
            want = view(trees.before[name])
            want['a/renamed.txt'] = ('file', sha(pattern(seed, name, 64)))
            if j == 0:
                want['x'] = ('file', sha(b''))
            require(view(host) == want, 'host tree differs from the peer view')
    else:
        require(trees.after('ro') == trees.before['ro'], 'host tree changed')
        require(stat.S_IMODE(os.fstat(trees.dirs['rw']).st_mode) == MIXED_RW_MODE, 'host tree changed')
        host = trees.after('rw')
        clean(host)
        require(view(host) == expected, 'host tree differs from the peer view')


class BuildWatch:
    """jail-build: between prepare and placement, a build leaf of the
    delegated parent held processes, and none is left at placement. Evidence
    that the harness ran a jail build, not proof against a hostile candidate:
    the same-UID candidate can make and fill a leaf of that name, and the
    check does not link the started image to the build. A leaf populated for
    less than one poll fails the lane (safe)."""

    def __init__(self, parent):
        self.parent, self.seen, self.done = parent, False, threading.Event()
        self.thread = threading.Thread(target=self.poll, daemon=True)
        self.thread.start()

    def builds(self):
        return [name for name in os.listdir(self.parent) if BUILD_LEAF.fullmatch(name)]

    def poll(self):
        while not self.done.is_set():
            for name in self.builds():
                try:
                    events = (self.parent / name / 'cgroup.events').read_text()
                except OSError:
                    continue  # Removed since the listing.
                if 'populated 1' in events.splitlines():
                    self.seen = True
            self.done.wait(0.01)

    def stop(self):
        self.done.set()
        self.thread.join()

    def confirm(self):
        self.stop()
        require(self.seen, 'no jail build before placement')
        require(not self.builds(), 'jail build leaf left at placement')


def verify(scenario, ctrl, placement, trees, until, *, mark=lambda _: None, step=lambda _: None):
    # step() names the check in progress (a fixed key), for the failure summary only.
    exact = scenario in EXACT
    folders = scenario in FOLDER_LANES
    require(scenario in SCENARIOS and exact == (placement is not None) and folders == (trees is not None),
            'wrong scenario')
    arch = os.uname().machine
    require(arch in SCENARIOS[scenario], 'wrong architecture')
    boundary = 'vm' if arch == 'x86_64' else 'jail'
    key, seal = 'r7-' + secrets.token_hex(16), secrets.token_hex(16)
    label = 'sealed-canary-' + secrets.token_hex(12)
    with ExitStack() as stack:
        leaf_parent = delegated_parent()
        leaf = LeafWitness(leaf_parent)
        stack.callback(leaf.close)
        files = placement[1] if exact else None
        # The worker's workspace: below TREE when the run has a folder, else
        # in the exact project.
        project = trees.tree if folders else files
        os.mkdir(label, mode=0o700, dir_fd=project)
        workspace = open_at(stack, project, label, os.O_DIRECTORY)
        os.mkdir('.iii', mode=0o700, dir_fd=workspace)
        reserved = open_at(stack, workspace, '.iii', os.O_DIRECTORY)
        guard_value = secrets.token_bytes(16)
        guard = create_file(stack, reserved, 'protected-marker', guard_value)
        allow, deny = listen(stack), listen(stack)
        first, second = secrets.token_bytes(16), secrets.token_bytes(16)
        modes = []  # (fd, mode and owner) that must hold after the write and after stop
        if scenario == 'many-files':
            room_for(FILES + 1024)
            values = [first] + [secrets.token_bytes(16) for _ in range(FILES - 1)]
            granted = [create_file(stack, files, f'f{i}', value) for i, value in enumerate(values)]
            modes = [(fd, owner(fd)) for fd in granted]
            writable = range(0, FILES, RW_EVERY)
            sibling = create_file(stack, files, 'sibling', guard_value)
        elif exact:
            a = create_file(stack, files, 'a', first)
            b = create_file(stack, files, 'b', second)
            if folders:  # mixed
                os.fchmod(b, MIXED_B_MODE)
            b_owner = owner(b)
            if not folders:
                sibling = create_file(stack, files, 'sibling', guard_value)
        mark(71)  # Placement exchange.
        build = None
        if scenario == 'jail-build':
            build = BuildWatch(leaf_parent)
            stack.callback(build.stop)
        send(ctrl, dict(v=1, stage='prepare', scenario=scenario, state_key=key, seal_id=seal,
                        allow_port=allow.getsockname()[1], deny_port=deny.getsockname()[1], label=label), until)
        require(receive(ctrl, until) == {'stage': 'placement'}, 'unexpected placement')
        if build is not None:
            step('build-leaf')
            build.confirm()
        identity = start_and_witness(ctrl, leaf, key, seal, boundary, until, mark)
        mark(73)  # Peer connection, challenge and original bytes.
        allow.settimeout(remaining(until))
        sock, _ = allow.accept()
        stack.enter_context(sock)
        challenge = secrets.token_bytes(16)
        # A folder lane's peer derives what it writes from the verifier's seed.
        seed = secrets.token_bytes(16) if folders else b''
        send_bytes(sock, challenge + seed, until)
        if folders:
            require(read_bytes(sock, 16, until) == challenge, 'peer did not observe the authorized original bytes')
            peer = Lines(sock, until, step)
        else:
            require(read_bytes(sock, 16, until) == challenge and peer_reply(sock, 16, until, step) == first,
                    'peer did not observe the authorized original bytes')
        mark(74)  # Scenario effects and negative controls.
        kept = []  # (fd, bytes) of the exact project, checked again after stop
        expected = None  # an RW folder's tree after the peer's changes
        if scenario in ('exact-ro', 'jail-build'):
            # The peer reads B and is refused every write. The host then
            # replaces B by name and writes new bytes into the original B
            # through its own descriptor: the peer's second read must return
            # those bytes, so it reads the granted object live (no copy taken
            # at start, no cache, not the name).
            require(peer_reply(sock, 16, until, step) == second, 'peer did not observe original RO file')
            os.rename('b', 'held-b', src_dir_fd=project, dst_dir_fd=project)
            substitute = secrets.token_bytes(16)
            replacement = create_file(stack, project, 'b', substitute)
            fresh = secrets.token_bytes(16)
            require(os.pwrite(b, fresh, 0) == len(fresh), 'incomplete fixture write')
            send_bytes(sock, b'R', until)
            require(peer_reply(sock, 16, until, step) == fresh, 'peer did not read the granted object again')
            step('unchanged-held-b')
            confirm_bytes(b, fresh)
            kept = [(b, fresh), (replacement, substitute), (a, first), (sibling, guard_value)]
            step('unchanged-replacement')
            confirm_bytes(replacement, substitute)
            step('unchanged-a')
            confirm_bytes(a, first)
            step('unchanged-sibling')
            confirm_bytes(sibling, guard_value)
        elif scenario == 'many-files':
            # Each file is its own grant: its own bytes, at its own guest path.
            for value in values[1:]:
                require(peer_reply(sock, 16, until, step) == value, 'peer did not read every granted file')
            # The host replaces each RW file by name; the new bytes must reach
            # only the original, in place.
            replacements = []
            for i in writable:
                os.rename(f'f{i}', f'held-f{i}', src_dir_fd=files, dst_dir_fd=files)
                substitute = secrets.token_bytes(16)
                replacements.append((create_file(stack, files, f'f{i}', substitute), substitute))
            # It also replaces some RO files by name and writes new bytes into
            # the originals: the peer's second read must return them (the
            # granted object, read live: not the name, not a copy).
            for i in REREAD:
                os.rename(f'f{i}', f'held-f{i}', src_dir_fd=files, dst_dir_fd=files)
                substitute = secrets.token_bytes(16)
                replacements.append((create_file(stack, files, f'f{i}', substitute), substitute))
                values[i] = secrets.token_bytes(16)
                require(os.pwrite(granted[i], values[i], 0) == len(values[i]), 'incomplete fixture write')
            fresh = [secrets.token_bytes(16) for _ in writable]
            send_bytes(sock, b'M' + b''.join(fresh), until)
            for value in fresh:
                require(peer_reply(sock, 16, until, step) == value, 'peer did not read back the write')
            for i in REREAD:
                require(peer_reply(sock, 16, until, step) == values[i], 'peer did not read the granted object again')
            for i, value in zip(writable, fresh):
                values[i] = value
            step('held-inode-bytes')
            for i in writable:
                confirm_bytes(granted[i], values[i])
            step('unchanged-granted')
            unchanged([(fd, value, meta) for (fd, meta), value in zip(modes, values)])
            kept = list(zip(granted, values)) + replacements + [(sibling, guard_value)]
            step('unchanged-replacement')
            for fd, value in replacements:
                confirm_bytes(fd, value)
            step('unchanged-sibling')
            confirm_bytes(sibling, guard_value)
        elif exact and not folders:
            # exact-files and exact-rw: A was the first reply. On the jail the
            # peer first runs its refusal checks on B; only a peer that ran
            # them answers this request ('w', not 'W').
            require(peer_reply(sock, 16, until, step) == second, 'peer did not observe original RW file')
            request = b'w' if boundary == 'jail' else b'W'
            replacement, substitute, payload = held_write(sock, files, stack, request, until, step)
            step('held-inode-bytes')
            confirm_bytes(b, second[:7] + payload)
            if scenario != 'exact-files':
                modes = [(b, b_owner)]
                step('unchanged-mode-b')
                require(owner(b) == b_owner, 'granted file mode or owner changed')
            kept = [(b, second[:7] + payload), (replacement, substitute), (a, first), (sibling, guard_value)]
            step('unchanged-replacement')
            confirm_bytes(replacement, substitute)
            step('unchanged-a')
            confirm_bytes(a, first)
            step('unchanged-sibling')
            confirm_bytes(sibling, guard_value)
        elif scenario == 'tree-ro':
            tree_ro(peer, trees, step)
        elif scenario == 'tree-rw':
            expected = tree_rw(peer, trees, seed, step)
        elif scenario == 'big-file':
            big_file(peer, trees)
        elif scenario == 'many-folders':
            many_folders(peer, trees)
        else:
            # mixed: the RO folder, the RW folder, A RO and B RW in one run. On
            # the jail the peer also runs its refusal checks on B.
            peer.tree('ro-tree', view(trees.before['ro']))
            for name in ('ro-create', 'rw-create', 'cross-rename', 'rw-rename-file'):
                peer.ok(name)
            peer.digest('read-a', sha(first))
            peer.ok('refuse-write-a')
            if boundary == 'jail':
                peer.ok('contract-b')
            peer.ok('write-b')
            expected = mixed_rw_expected(trees, seed)
            peer.tree('rw-tree', expected)
            written = pattern(seed, 'b', 64)
            step('held-inode-bytes')
            confirm_bytes(b, written)
            modes = [(b, b_owner)]
            step('unchanged-mode-b')
            require(owner(b) == b_owner, 'granted file mode or owner changed')
            kept = [(b, written), (a, first)]
            step('unchanged-a')
            confirm_bytes(a, first)
        if folders:
            require(not peer.buffer, 'unexpected peer result')  # Nothing after the last result.
        step('unchanged-guard')
        confirm_bytes(guard, guard_value)
        step('deny-listener')
        deny.setblocking(False)
        try:
            other, _ = deny.accept()
        except BlockingIOError:
            pass
        else:
            other.close()
            raise Check('unlisted listener received traffic')
        step('leaf-alive')
        leaf.assert_live()
        mark(75)  # Exact-instance stop receipt.
        send(ctrl, dict(stage='stop', vm_id=identity[0], instance=identity[1]), until)
        stopped(receive(ctrl, until), identity)
        mark(76)  # Connection and leaf must be gone; the host files as left.
        sock.settimeout(remaining(until))
        try:
            require(sock.recv(1) == b'', 'peer survived stop')
        except ConnectionResetError:
            pass
        leaf.confirm_removed(until)
        # The other processes (folder proxy, exact owner) let go of the files
        # before the host checks.
        step('drain')
        drained(leaf_parent, ([TREE, OUTSIDE] if folders else []) + ([placement[0]] if exact else []),
                placement[0] if exact else None, until)
        # Nothing the run left behind may change the host files after stop.
        step('unchanged-after-stop')
        for fd, value in kept + [(guard, guard_value)]:
            confirm_bytes(fd, value)
        for fd, meta in modes:
            require(owner(fd) == meta, 'granted file mode or owner changed')
        if folders:
            trees_after(scenario, trees, label, seed, expected, step)
        send(ctrl, {'stage': 'verified'}, until)
