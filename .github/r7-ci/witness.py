"""Trusted functional verifier: the candidate transports receipts, not verdicts."""
import json
import os
import re
import resource
import secrets
import socket
import struct
import time
from contextlib import ExitStack
from pathlib import Path

from observations import Check, LeafWitness, delegated_parent, ready, require, stopped

LIVE_PROJECT = '/iii-note-project'
LARGE = 2 * 1024 * 1024 + 37  # deterministic size of disposable test data only
# peer.c's failure frame: this prefix and two digits, in its enum order. Only
# the code crosses, as a fixed step key; the candidate carries the bytes, so
# the key is a diagnostic, never evidence.
PEER_FAILED = b'r7-peer-failed'
PEER_STEPS = {b'01': 'read-a', b'02': 'read-b', b'03': 'refuse-write-a', b'04': 'hide-sibling',
              b'05': 'write-request', b'06': 'held-inode-pwrite', b'07': 'refuse-write-b',
              b'08': 'reread-request', b'09': 'reread-b', b'10': 'open-rw-b', b'11': 'refuse-truncate-b',
              b'12': 'refuse-append-b', b'13': 'refuse-chmod-b', b'14': 'refuse-utimes-b',
              b'15': 'refuse-fallocate-b', b'16': 'refuse-shared-map-b', b'17': 'list-folder',
              b'18': 'hide-note', b'19': 'read-note', b'20': 'note-request', b'21': 'refuse-note-write',
              b'22': 'hide-protected', b'23': 'read-file', b'24': 'refuse-write-file',
              b'25': 'files-request', b'26': 'write-file', b'27': 'reread-file',
              b'28': 'list-folder-again', b'29': 'read-new-note', b'30': 'select-lane'}
# The architectures of each scenario. exact-files: A RO and B RW on the VM.
# exact-ro: A and B RO on the jail. exact-rw: A RO and B RW on the jail.
# mixed: MIXED_FOLDERS live folders, A RO and B RW in one run. multi-folder:
# FOLDERS live folders. many-files: FILES exact files, RW when i % RW_EVERY == 0.
BOTH = ('x86_64', 'aarch64')
SCENARIOS = {'live-folder': BOTH, 'exact-files': ('x86_64',), 'exact-ro': ('aarch64',),
             'exact-rw': ('aarch64',), 'mixed': BOTH, 'multi-folder': BOTH, 'many-files': BOTH}
# The scenarios with a private exact project (execute.py makes it).
EXACT = ('exact-files', 'exact-ro', 'exact-rw', 'mixed', 'many-files')
# The caps of one run (owner decision 2026-12-16), equal to peer.c's.
FOLDERS, FILES = 32, 1024
RW_EVERY, MIXED_FOLDERS = 64, 2
# many-files: RO files the host replaces by name and rewrites before 'M'.
REREAD = (1, 511, 1023)
# The live folders of each scenario that has any.
LIVE = {'live-folder': 1, 'mixed': MIXED_FOLDERS, 'multi-folder': FOLDERS}
PLACEMENT_NAME = re.compile(r'notes-[0-9a-f]{32}')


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


def receive(sock, until, *, after_length=None):
    n, = struct.unpack('>I', read_bytes(sock, 4, until))
    require(0 < n <= 4096, 'invalid evidence metadata length')
    if after_length is not None:
        after_length()
    def unique(pairs):
        result = dict(pairs)
        require(len(result) == len(pairs), 'duplicate evidence key')
        return result
    return json.loads(read_bytes(sock, n, until), object_pairs_hook=unique)


def open_at(stack, parent, name, flags, mode=0o600):
    # All arguments are fixed fixture names, except for the separately validated placement leaf.
    fd = os.open(name, flags | os.O_NOFOLLOW | os.O_CLOEXEC, mode, dir_fd=parent)
    stack.callback(os.close, fd)
    return fd


def owner(fd):
    st = os.fstat(fd)
    return st.st_mode, st.st_uid, st.st_gid


def create_file(stack, directory, name, data):
    fd = open_at(stack, directory, name, os.O_CREAT | os.O_EXCL | os.O_RDWR)
    with os.fdopen(os.dup(fd), 'wb', buffering=0) as dest:
        view = memoryview(data)
        while view:
            n = dest.write(view)
            require(n and n <= len(view), 'incomplete fixture write')
            view = view[n:]
    return fd


def confirm_bytes(fd, expected):
    require(os.fstat(fd).st_size == len(expected), 'unexpected witness length')
    pos = 0
    while pos < len(expected):
        value = os.pread(fd, min(len(expected) - pos, 65536), pos)
        require(value and value == expected[pos:pos + len(value)], 'witness bytes changed')
        pos += len(value)


def mount_id(fd):
    ids = [int(l.split()[1]) for l in Path(f'/proc/self/fdinfo/{fd}').read_text().splitlines()
           if l.startswith('mnt_id:')]
    require(len(ids) == 1, 'no unique mount id')
    return ids[0]


def check_publisher(placement_fd, parent_fd, label):
    mounted = mount_id(placement_fd)
    rows = [l.split() for l in Path('/proc/self/mountinfo').read_text().splitlines()]
    require(any(int(r[0]) == mounted and int(r[1]) == mount_id(parent_fd) and
                r[4] == LIVE_PROJECT + '/' + label and r[r.index('-') + 1].split('.')[0] == 'fuse'
                for r in rows), 'publisher is not a distinct FUSE mount')
    require(not os.listdir(placement_fd), 'publisher was not empty')
    return mounted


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


def note_name(n, i, month):
    """peer.c's names: one folder holds janeiro.csv; folder i of several, janeiro-<ii>.csv."""
    return f'{month}.csv' if n == 1 else f'{month}-{i:02d}.csv'


def placement_names(msg, n):
    """The harness's publisher placements, in the order it maps them to the guest."""
    if n == 1:
        require(isinstance(msg, dict) and set(msg) == {'stage', 'name'} and msg['stage'] == 'placement'
                and isinstance(msg['name'], str) and PLACEMENT_NAME.fullmatch(msg['name']),
                'unrecognized live placement')
        return [msg['name']]
    names = msg.get('names') if isinstance(msg, dict) else None
    require(isinstance(msg, dict) and set(msg) == {'stage', 'names'} and msg['stage'] == 'placement'
            and isinstance(names, list) and len(names) == n
            and all(isinstance(x, str) and PLACEMENT_NAME.fullmatch(x) for x in names)
            and len(set(names)) == n, 'unrecognized live placement')
    return names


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


def folder_notes(sock, until, step, publisher_files, folders, jan):
    """After the peer read each January note: a February note in each folder,
    on the same connection. A note of several folders carries its folder's
    number, and each publisher keeps exactly its own notes, so nothing crossed
    from one folder to another."""
    n = len(folders)
    feb = [secrets.token_bytes(16) for _ in range(n)]
    for i, (folder, value) in enumerate(zip(folders, feb)):
        note = open_at(publisher_files, folder, note_name(n, i, 'fevereiro'), os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        require(os.write(note, value) == len(value), 'short February write')
    send_bytes(sock, b'N', until)
    for value in feb:
        require(peer_reply(sock, 16, until, step) == value, 'new note not observed on the same connection')
    step('folder-notes')
    for i, (folder, first, value) in enumerate(zip(folders, jan, feb)):
        notes = [(note_name(n, i, 'janeiro'), first), (note_name(n, i, 'fevereiro'), value)]
        require(sorted(os.listdir(folder)) == sorted(name for name, _ in notes), 'publisher listing changed')
        for name, expected in notes:
            confirm_bytes(open_at(publisher_files, folder, name, os.O_RDONLY), expected)
    publisher_files.close()  # No verifier fd pins a mount across stop.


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


def verify(scenario, ctrl, placement, until, *, mark=lambda _: None, step=lambda _: None):
    # step() names the check in progress (a fixed key), for the failure summary only.
    exact = scenario in EXACT
    require(scenario in SCENARIOS and exact == (placement is not None), 'wrong scenario')
    arch = os.uname().machine
    require(arch in SCENARIOS[scenario], 'wrong architecture')
    boundary = 'vm' if arch == 'x86_64' else 'jail'
    folders = LIVE.get(scenario, 0)
    key, seal = 'r7-' + secrets.token_hex(16), secrets.token_hex(16)
    label = 'sealed-canary-' + secrets.token_hex(12)
    with ExitStack() as stack:
        leaf = LeafWitness(delegated_parent())
        stack.callback(leaf.close)
        files = placement[1] if exact else None
        # The worker's workspace: in the live project when the run has a folder.
        project = open_at(stack, None, LIVE_PROJECT, os.O_DIRECTORY) if folders else files
        os.mkdir(label, mode=0o700, dir_fd=project)
        workspace = open_at(stack, project, label, os.O_DIRECTORY)
        os.mkdir('.iii', mode=0o700, dir_fd=workspace)
        reserved = open_at(stack, workspace, '.iii', os.O_DIRECTORY)
        guard_value = secrets.token_bytes(16)
        guard = create_file(stack, reserved, 'protected-marker', guard_value)
        allow, deny = listen(stack), listen(stack)
        first, second = secrets.token_bytes(16), secrets.token_bytes(16)
        jan = [first] + [secrets.token_bytes(16) for _ in range(folders - 1)] if folders else []
        modes = []  # (fd, mode and owner) that must hold after the write and after stop
        if scenario == 'many-files':
            room_for(FILES + 1024)
            values = [first] + [secrets.token_bytes(16) for _ in range(FILES - 1)]
            granted = [create_file(stack, files, f'f{i}', value) for i, value in enumerate(values)]
            modes = [(fd, owner(fd)) for fd in granted]
            writable = range(0, FILES, RW_EVERY)
            sibling = create_file(stack, files, 'sibling', guard_value)
        elif exact:
            a_value = secrets.token_bytes(16) if folders else first
            a = create_file(stack, files, 'a', a_value)
            b = create_file(stack, files, 'b', second)
            b_owner = owner(b)
            sibling = create_file(stack, files, 'sibling', guard_value)
        mark(71)  # Placement exchange and publisher observation.
        send(ctrl, dict(v=1, stage='prepare', scenario=scenario, state_key=key, seal_id=seal,
                        allow_port=allow.getsockname()[1], deny_port=deny.getsockname()[1], label=label), until)
        msg = receive(ctrl, until)
        if folders:
            placed = placement_names(msg, folders)
            publisher_files = stack.enter_context(ExitStack())
            publishers, mounts = [], []
            for name in placed:
                folder = open_at(publisher_files, project, name, os.O_DIRECTORY)
                mounts.append(check_publisher(folder, project, name))
                publishers.append(folder)
            for i, (folder, value) in enumerate(zip(publishers, jan)):
                note = open_at(publisher_files, folder, note_name(folders, i, 'janeiro'),
                               os.O_CREAT | os.O_EXCL | os.O_WRONLY)
                require(os.write(note, value) == len(value), 'short January write')
        else:
            require(msg == {'stage': 'placement'}, 'unexpected exact placement')
        identity = start_and_witness(ctrl, leaf, key, seal, boundary, until, mark)
        mark(73)  # Peer connection, challenge and original bytes.
        allow.settimeout(remaining(until))
        sock, _ = allow.accept()
        stack.enter_context(sock)
        challenge = secrets.token_bytes(16)
        # A folder lane's peer gets the canary label from the verifier, not
        # only from the harness's env: its hidden marker is this run's.
        send_bytes(sock, challenge + (label.encode('ascii') if folders else b''), until)
        require(read_bytes(sock, 16, until) == challenge and peer_reply(sock, 16, until, step) == first,
                'peer did not observe the authorized original bytes')
        mark(74)  # Scenario effects and negative controls.
        kept = []  # (fd, bytes) of the exact project, checked again after stop
        if scenario == 'exact-ro':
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
        elif exact:
            # exact-files and exact-rw: A was the first reply. mixed: the first
            # folder's January note was; then the other folder's, A and B, the
            # folders' new notes, and the write.
            if folders:
                for value in jan[1:]:
                    require(peer_reply(sock, 16, until, step) == value, 'peer did not observe each folder note')
                require(peer_reply(sock, 16, until, step) == a_value, 'peer did not observe original RO file')
            require(peer_reply(sock, 16, until, step) == second, 'peer did not observe original RW file')
            if folders:
                folder_notes(sock, until, step, publisher_files, publishers, jan)
            # On the jail the peer first runs its refusal checks on B; only a
            # peer that ran them answers this request ('w', not 'W').
            request = b'w' if boundary == 'jail' else b'W'
            if folders:
                step('held-write')
            replacement, substitute, payload = held_write(sock, files, stack, request, until, step)
            step('held-inode-bytes')
            confirm_bytes(b, second[:7] + payload)
            if scenario != 'exact-files':
                modes = [(b, b_owner)]
                step('unchanged-mode-b')
                require(owner(b) == b_owner, 'granted file mode or owner changed')
            kept = [(b, second[:7] + payload), (replacement, substitute), (a, a_value), (sibling, guard_value)]
            step('unchanged-replacement')
            confirm_bytes(replacement, substitute)
            step('unchanged-a')
            confirm_bytes(a, a_value)
            step('unchanged-sibling')
            confirm_bytes(sibling, guard_value)
        else:
            # live-folder and multi-folder: each folder's January note, then
            # February in the folders that get it.
            for value in jan[1:]:
                require(peer_reply(sock, 16, until, step) == value, 'peer did not observe each folder note')
            folder_notes(sock, until, step, publisher_files, publishers, jan)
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
        mark(76)  # Connection, leaf and any publisher must be gone.
        sock.settimeout(remaining(until))
        try:
            require(sock.recv(1) == b'', 'peer survived stop')
        except ConnectionResetError:
            pass
        leaf.confirm_removed(until)
        if exact:
            # Nothing the run left behind may change the host files after stop.
            step('unchanged-after-stop')
            for fd, value in kept + [(guard, guard_value)]:
                confirm_bytes(fd, value)
            for fd, meta in modes:
                require(owner(fd) == meta, 'granted file mode or owner changed')
        for name, mounted in zip(placed if folders else [], mounts if folders else []):
            try:
                uncovered = open_at(stack, project, name, os.O_DIRECTORY)
            except FileNotFoundError:
                pass
            else:
                require(mount_id(uncovered) == mount_id(project) != mounted and not os.listdir(uncovered),
                        'publisher was not removed')
        send(ctrl, {'stage': 'verified'}, until)
