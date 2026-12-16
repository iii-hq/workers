"""Trusted functional verifier: the candidate transports receipts, not verdicts."""
import json
import os
import re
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
              b'15': 'refuse-fallocate-b', b'16': 'refuse-shared-map-b'}
# exact-files: A RO and B RW on the VM. exact-ro: A and B RO on the jail.
# exact-rw: A RO and B RW on the jail.
EXACT = {'exact-files': 'x86_64', 'exact-ro': 'aarch64', 'exact-rw': 'aarch64'}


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


def verify(scenario, ctrl, placement, until, *, mark=lambda _: None, step=lambda _: None):
    # step() names the check in progress (a fixed key), for the failure summary only.
    exact = scenario in EXACT
    require((exact or scenario == 'live-folder') and exact == (placement is not None), 'wrong scenario')
    arch = os.uname().machine
    require(arch in ('x86_64', 'aarch64') and (not exact or arch == EXACT[scenario]), 'wrong architecture')
    boundary = 'vm' if arch == 'x86_64' else 'jail'
    key, seal = 'r7-' + secrets.token_hex(16), secrets.token_hex(16)
    label = 'sealed-canary-' + secrets.token_hex(12)
    with ExitStack() as stack:
        leaf = LeafWitness(delegated_parent())
        stack.callback(leaf.close)
        project = placement[1] if exact else open_at(stack, None, LIVE_PROJECT, os.O_DIRECTORY)
        os.mkdir(label, mode=0o700, dir_fd=project)
        workspace = open_at(stack, project, label, os.O_DIRECTORY)
        os.mkdir('.iii', mode=0o700, dir_fd=workspace)
        reserved = open_at(stack, workspace, '.iii', os.O_DIRECTORY)
        guard_value = secrets.token_bytes(16)
        guard = create_file(stack, reserved, 'protected-marker', guard_value)
        allow, deny = listen(stack), listen(stack)
        first, second = secrets.token_bytes(16), secrets.token_bytes(16)
        if exact:
            a = create_file(stack, project, 'a', first)
            b = create_file(stack, project, 'b', second)
            b_owner = owner(b)
            sibling = create_file(stack, project, 'sibling', guard_value)
        mark(71)  # Placement exchange and publisher observation.
        send(ctrl, dict(v=1, stage='prepare', scenario=scenario, state_key=key, seal_id=seal,
                        allow_port=allow.getsockname()[1], deny_port=deny.getsockname()[1], label=label), until)
        msg = receive(ctrl, until)
        if exact:
            require(msg == {'stage': 'placement'}, 'unexpected exact placement')
        else:
            require(isinstance(msg, dict) and set(msg) == {'stage', 'name'} and msg['stage'] == 'placement'
                    and isinstance(msg['name'], str) and re.fullmatch(r'notes-[0-9a-f]{32}', msg['name']),
                    'unrecognized live placement')
            name = msg['name']
            publisher_files = stack.enter_context(ExitStack())
            folder = open_at(publisher_files, project, name, os.O_DIRECTORY)
            mounted = check_publisher(folder, project, name)
            note = open_at(publisher_files, folder, 'janeiro.csv', os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            require(os.write(note, first) == len(first), 'short January write')
        identity = start_and_witness(ctrl, leaf, key, seal, boundary, until, mark)
        mark(73)  # Peer connection, challenge and original bytes.
        allow.settimeout(remaining(until))
        sock, _ = allow.accept()
        stack.enter_context(sock)
        challenge = secrets.token_bytes(16)
        send_bytes(sock, challenge, until)
        require(read_bytes(sock, 16, until) == challenge and peer_reply(sock, 16, until, step) == first,
                'peer did not observe the authorized original bytes')
        mark(74)  # Scenario effects and negative controls.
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
        elif exact:
            require(peer_reply(sock, 16, until, step) == second, 'peer did not observe original RW file')
            os.rename('b', 'held-b', src_dir_fd=project, dst_dir_fd=project)
            substitute = secrets.token_bytes(16)
            replacement = create_file(stack, project, 'b', substitute)
            payload = secrets.token_bytes(LARGE)
            # On the jail the peer first runs its refusal checks on B; only a
            # peer that ran them answers this request ('w', not 'W').
            request = b'w' if scenario == 'exact-rw' else b'W'
            send_bytes(sock, request + struct.pack('>I', len(payload)) + payload, until)
            require(peer_reply(sock, len(payload), until, step) == payload, 'peer did not read back the write')
            step('held-inode-bytes')
            confirm_bytes(b, second[:7] + payload)
            if scenario == 'exact-rw':
                step('unchanged-mode-b')
                require(owner(b) == b_owner, 'granted file mode or owner changed')
            kept = [(b, second[:7] + payload), (replacement, substitute), (a, first), (sibling, guard_value)]
            step('unchanged-replacement')
            confirm_bytes(replacement, substitute)
            step('unchanged-a')
            confirm_bytes(a, first)
            step('unchanged-sibling')
            confirm_bytes(sibling, guard_value)
        else:
            note = open_at(publisher_files, folder, 'fevereiro.csv', os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            require(os.write(note, second) == len(second), 'short February write')
            send_bytes(sock, b'N', until)
            require(read_bytes(sock, 16, until) == second, 'new note not observed on the same connection')
            require(sorted(os.listdir(folder)) == ['fevereiro.csv', 'janeiro.csv'], 'publisher listing changed')
            confirm_bytes(open_at(publisher_files, folder, 'janeiro.csv', os.O_RDONLY), first)
            confirm_bytes(open_at(publisher_files, folder, 'fevereiro.csv', os.O_RDONLY), second)
            publisher_files.close()  # No verifier fd pins this mount across stop.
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
            if scenario == 'exact-rw':
                require(owner(b) == b_owner, 'granted file mode or owner changed')
        else:
            try:
                uncovered = open_at(stack, project, name, os.O_DIRECTORY)
            except FileNotFoundError:
                pass
            else:
                require(mount_id(uncovered) == mount_id(project) != mounted and not os.listdir(uncovered),
                        'publisher was not removed')
        send(ctrl, {'stage': 'verified'}, until)
