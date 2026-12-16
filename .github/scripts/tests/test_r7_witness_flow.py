"""Verifier integration only: disposable files/sockets, no VM, FUSE or real cgroups."""
import hashlib
import importlib.util
import os
from pathlib import Path
import re
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from contextlib import ExitStack
from types import SimpleNamespace
from unittest.mock import Mock, patch

INFRA = Path(__file__).resolve().parents[2] / 'r7-ci'


def load(name):
    spec = importlib.util.spec_from_file_location('r7_flow_' + name, INFRA / (name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


obs = load('observations')
with patch.dict(sys.modules, observations=obs):
    w = load('witness')


JAIL_RW_CHECKS = [b'10', b'11', b'12', b'13', b'14', b'15', b'16']


class InertLeaf:
    def __init__(self, _):
        self.state = 'new'

    def capture(self):
        assert self.state == 'new'
        self.state = 'running'

    def assert_live(self):
        assert self.state == 'running'

    def confirm_removed(self, _):
        assert self.state == 'running'
        self.state = 'stopped'

    def close(self):
        pass


class Flow(unittest.TestCase):
    def flow(self, scenario, omit_write=False, fail=None, tamper=None):
        # fail: a peer.c frame code, sent where that step runs. tamper: a file
        # the guest changes ('guard': the reserved marker; 'after-stop': A,
        # once the stop request arrived), 'deny' for a connection to the deny
        # listener, or on the read-only lane a wrong B read ('first-b',
        # 'copy': the bytes of the first read, 'by-name': the replacement),
        # or 'mode' / 'mode-after-stop': a changed mode of the granted B.
        deadline = time.monotonic() + 5
        exact = scenario in ('exact-files', 'exact-ro', 'exact-rw')
        read_only = scenario == 'exact-ro'
        jail = scenario in ('exact-ro', 'exact-rw')
        boundary, machine = ('jail', 'aarch64') if jail else ('vm', 'x86_64')
        failures = []
        self.phases, self.steps = [], []
        with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
            root = Path(tmp)
            project = os.open(root, os.O_DIRECTORY)
            stack.callback(os.close, project)
            left, right = socket.socketpair()
            stack.enter_context(left)
            def subject():
                try:
                    with right, ExitStack() as child:
                        begin = w.receive(right, deadline)
                        vm = hashlib.sha256(begin['state_key'].encode()).hexdigest()[:32]
                        run = {'vm_id': vm, 'instance': 17, 'seal_id': begin['seal_id']}
                        placement = {'stage': 'placement'}
                        if not exact:
                            name = 'notes-' + 'c' * 32
                            folder = root / name
                            folder.mkdir()
                            placement['name'] = name
                        w.send(right, placement, deadline)
                        self.assertEqual(w.receive(right, deadline), {'stage': 'start'})
                        w.send(right, {'stage': 'started', 'boundary': boundary, 'run': run}, deadline)
                        stream = child.enter_context(socket.create_connection(('127.0.0.1', begin['allow_port']), 2))
                        challenge = w.read_bytes(stream, 16, deadline)
                        if not exact:  # The verifier's canary label follows the challenge.
                            self.assertEqual(w.read_bytes(stream, 38, deadline), begin['label'].encode())
                        guard = root / begin['label'] / '.iii' / 'protected-marker'
                        def change(name):
                            (guard if name == 'guard' else root / name).write_bytes(b'x' * 16)
                        def failed(sent):
                            # Like peer.c: the frame, then read until the verifier closes.
                            w.send_bytes(stream, sent + w.PEER_FAILED + fail, deadline)
                            stream.shutdown(socket.SHUT_WR)
                            while stream.recv(65536):
                                pass
                        if read_only:
                            # Like exact_ro() in peer.c, with the granted B held open.
                            original = child.enter_context((root / 'b').open('rb', buffering=0))
                            replies = [challenge, (root / 'a').read_bytes(), original.read()]
                            if tamper == 'first-b':
                                replies[2] = bytes(16)
                            early = {b'01': 1, b'02': 2, b'99': 2, b'03': 3, b'07': 3, b'04': 3}.get(fail)
                            if early is not None:
                                failed(b''.join(replies[:early]))
                                return
                            w.send_bytes(stream, b''.join(replies), deadline)
                            if tamper == 'first-b':
                                return
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'R')
                            if fail is not None:  # 08 and 09 come after the request, as in peer.c.
                                failed(b'')
                                return
                            original.seek(0)
                            again = original.read()
                            if tamper == 'by-name':
                                again = (root / 'b').read_bytes()  # The name, not the granted object.
                            elif tamper == 'copy':
                                again = replies[2]  # A copy taken at start, not the live object.
                            elif tamper == 'deny':
                                socket.create_connection(('127.0.0.1', begin['deny_port']), 2).close()
                            elif tamper not in (None, 'after-stop'):
                                change(tamper)
                            w.send_bytes(stream, again, deadline)
                        elif exact:
                            original = child.enter_context((root / 'b').open('r+b', buffering=0))
                            replies = [challenge, (root / 'a').read_bytes(), original.read()]
                            # 10 to 16: the jail's checks on B, before the request.
                            early = {b'01': 1, b'02': 2, b'99': 2, b'03': 3, b'04': 3, b'05': 3,
                                     **dict.fromkeys(JAIL_RW_CHECKS, 3)}.get(fail)
                            if early is not None:
                                failed(b''.join(replies[:early]))
                                return
                            w.send_bytes(stream, b''.join(replies), deadline)
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'w' if jail else b'W')
                            n, = struct.unpack('>I', w.read_bytes(stream, 4, deadline))
                            data = w.read_bytes(stream, n, deadline)
                            if fail is not None:
                                failed(b'')
                                return
                            if not omit_write:
                                original.seek(7); original.write(data)
                                original.seek(7); data = original.read()
                            if tamper == 'deny':
                                socket.create_connection(('127.0.0.1', begin['deny_port']), 2).close()
                            elif tamper == 'mode':
                                os.fchmod(original.fileno(), 0o644)  # The peer's chmod; the fixture is 0o600.
                            elif tamper not in (None, 'after-stop', 'mode-after-stop'):
                                change(tamper)
                            w.send_bytes(stream, data, deadline)
                        else:
                            w.send_bytes(stream, challenge + (folder / 'janeiro.csv').read_bytes(), deadline)
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'N')
                            w.send_bytes(stream, (folder / 'fevereiro.csv').read_bytes(), deadline)
                        if omit_write or tamper not in (None, 'after-stop', 'mode-after-stop'):
                            return
                        self.assertEqual(w.receive(right, deadline), dict(stage='stop', vm_id=vm, instance=17))
                        stream.close()
                        if tamper == 'after-stop':
                            change('a')
                        elif tamper == 'mode-after-stop':
                            os.fchmod(original.fileno(), 0o644)
                        if not exact:
                            (folder / 'janeiro.csv').unlink(); (folder / 'fevereiro.csv').unlink(); folder.rmdir()
                        w.send(right, dict(stage='stopped', vm_id=vm, instance=17, state='stopped',
                                           exit_code=0, signal=None), deadline)
                        self.assertEqual(w.receive(right, deadline), {'stage': 'verified'})
                except Exception as e:
                    failures.append(e)
            worker = threading.Thread(target=subject, daemon=True)
            worker.start()
            with patch.object(w, 'LIVE_PROJECT', tmp), patch.object(w, 'LeafWitness', InertLeaf), \
                 patch.object(w, 'delegated_parent', return_value=root), \
                 patch.object(w, 'check_publisher', return_value=123), \
                 patch.object(os, 'uname', return_value=SimpleNamespace(machine=machine)):
                try:
                    w.verify(scenario, left, (tmp, project) if exact else None, deadline, mark=self.phases.append,
                             step=self.steps.append)
                finally:
                    left.close()
                    worker.join(5)
            self.assertEqual(self.phases, [71, 72, 78, 79, 80, 81, 73, 74, 75, 76])
            self.assertFalse(worker.is_alive())
            if failures:
                raise failures[0]

    def test_start_failure_reports_only_the_last_independent_operation(self):
        # No manager, VM or real cgroup. Only the kernel socket and frame codec
        # are real; the expected process capture deliberately fails.
        key, seal = 'test-key', 'test-seal'
        run = {'vm_id': hashlib.sha256(key.encode()).hexdigest()[:32], 'instance': 1, 'seal_id': seal}
        good = {'stage': 'started', 'boundary': 'vm', 'run': run}
        for label, data, expected in [
            ('send on closed socket', None, 72),
            ('absent header', b'', 78), ('partial header', b'\x00', 78),
            ('oversized frame', struct.pack('>I', 4097), 78),
            ('partial body', struct.pack('>I', 4) + b'{', 79),
            ('invalid JSON', struct.pack('>I', 1) + b'{', 79),
            ('wrong boundary', {**good, 'boundary': 'jail'}, 80),
            ('wrong instance', {**good, 'run': {**run, 'instance': 0}}, 80),
            ('kernel witness failed', good, 81),
        ]:
            with self.subTest(label=label), ExitStack() as stack:
                left, right = socket.socketpair()
                stack.enter_context(left); stack.enter_context(right)
                deadline = time.monotonic() + 2
                if data is None:
                    right.close()
                else:
                    if isinstance(data, dict):
                        w.send(right, data, deadline)
                    else:
                        right.sendall(data)
                    right.shutdown(socket.SHUT_WR)
                leaf = Mock()
                leaf.capture.side_effect = ValueError('inert leaf unavailable')
                phases = []
                with self.assertRaises((OSError, ValueError)):
                    w.start_and_witness(left, leaf, key, seal, 'vm', deadline, phases.append)
                self.assertEqual(phases[-1], expected)
                self.assertEqual(leaf.capture.call_count, int(expected == 81))

    def test_private_refusals_are_terminal_and_malformed_reports_stay_private(self):
        execute = load('execute')
        reported = {'stage': 'start-failed'}
        cases = [({**reported, 'code': c}, 89 + c) for c in range(1, 25)]
        for bad in [None, True, False, 0, -1, 25, 72, 90, 255, 1.0, '1', 'private-detail', [], {}]:
            cases.append(({**reported, 'code': bad}, 80))
        cases += [(reported, 80), ({**reported, 'code': 1, 'detail': 'private-detail'}, 80),
                  ({'stage': 'started', 'code': 1}, 80),
                  (b'{"stage":"start-failed","code":1,"code":2}', 79)]
        for message, expected in cases:
            with self.subTest(message=message), ExitStack() as stack:
                left, right = socket.socketpair()
                stack.enter_context(left); stack.enter_context(right)
                until = time.monotonic() + 2
                if isinstance(message, bytes):
                    right.sendall(struct.pack('>I', len(message)) + message)
                else:
                    w.send(right, message, until)
                # A second (valid) receipt cannot turn the first failure into a pass.
                key, seal = 'fixture-key', 'fixture-seal'
                run = {'vm_id': hashlib.sha256(key.encode()).hexdigest()[:32], 'instance': 1, 'seal_id': seal}
                later = {'stage': 'started', 'boundary': 'vm', 'run': run}
                w.send(right, later, until)
                leaf = Mock()
                def exercise(*_, mark, **__):
                    w.start_and_witness(left, leaf, key, seal, 'vm', until, mark)
                with patch.object(execute, 'main', side_effect=exercise):
                    self.assertEqual(execute.exit_status('live-folder', 'fixture'), expected)
                leaf.capture.assert_not_called()
                self.assertEqual(w.receive(left, until), later)
                self.assertEqual(w.receive(right, until), {'stage': 'start'})
                right.setblocking(False)
                with self.assertRaises(BlockingIOError):
                    right.recv(1)  # No verification, retry, stop or other acknowledgement.

    def test_live_same_connection_creation_and_stop(self):
        self.flow('live-folder')
        self.assertEqual(self.steps, ['folder-notes', 'unchanged-guard', 'deny-listener', 'leaf-alive'])

    def test_exact_original_object_and_stop(self):
        self.flow('exact-files')
        self.assertEqual(self.steps, ['held-inode-bytes', 'unchanged-replacement', 'unchanged-a', 'unchanged-sibling',
                                      'unchanged-guard', 'deny-listener', 'leaf-alive', 'unchanged-after-stop'])

    def test_exact_rw_on_the_jail_keeps_the_granted_mode_and_stops(self):
        self.flow('exact-rw')
        self.assertEqual(self.steps, ['held-inode-bytes', 'unchanged-mode-b', 'unchanged-replacement', 'unchanged-a',
                                      'unchanged-sibling', 'unchanged-guard', 'deny-listener', 'leaf-alive',
                                      'unchanged-after-stop'])

    def test_a_changed_mode_of_the_granted_file_is_not_evidence(self):
        for tamper, key, phase in [('mode', 'unchanged-mode-b', 74), ('mode-after-stop', 'unchanged-after-stop', 76)]:
            with self.subTest(tamper=tamper):
                with self.assertRaisesRegex(obs.Check, '^granted file mode or owner changed$'):
                    self.flow('exact-rw', tamper=tamper)
                self.assertEqual(self.steps[-1], key)
                self.assertEqual(self.phases[-1], phase)

    def test_echo_without_host_write_is_not_evidence(self):
        with self.assertRaisesRegex(ValueError, 'unexpected witness length|witness bytes changed'):
            self.flow('exact-files', omit_write=True)
        self.assertEqual(self.phases, [71, 72, 78, 79, 80, 81, 73, 74])
        self.assertEqual(self.steps, ['held-inode-bytes'])

    def test_a_peer_failure_frame_names_only_its_fixed_step(self):
        rw = [b'01', b'02', b'03', b'04', b'05', b'06', b'99']
        ro = [b'01', b'02', b'03', b'07', b'04', b'08', b'09', b'99']
        jail_rw = rw[:4] + JAIL_RW_CHECKS + rw[4:]
        for scenario, codes in [('exact-files', rw), ('exact-ro', ro), ('exact-rw', jail_rw)]:
            for code in codes:
                key = w.PEER_STEPS.get(code, 'other')
                with self.subTest(scenario=scenario, code=code):
                    with self.assertRaisesRegex(obs.Check, '^peer reported a failed step$'):
                        self.flow(scenario, fail=code)
                    self.assertEqual(self.steps, [key])
                    self.assertEqual(self.phases[-1], 73 if key == 'read-a' else 74)

    def test_a_changed_file_or_listener_names_the_verifier_step(self):
        for scenario, held in [('exact-files', 'held-inode-bytes'), ('exact-ro', 'unchanged-held-b'),
                               ('exact-rw', 'held-inode-bytes')]:
            for tamper, key, phase in [('held-b', held, 74), ('b', 'unchanged-replacement', 74),
                                       ('a', 'unchanged-a', 74), ('sibling', 'unchanged-sibling', 74),
                                       ('guard', 'unchanged-guard', 74), ('deny', 'deny-listener', 74),
                                       ('after-stop', 'unchanged-after-stop', 76)]:
                with self.subTest(scenario=scenario, tamper=tamper):
                    with self.assertRaises(obs.Check):
                        self.flow(scenario, tamper=tamper)
                    self.assertEqual(self.steps[-1], key)
                    self.assertEqual(self.phases[-1], phase)

    def test_read_only_files_are_the_granted_objects_and_stop(self):
        self.flow('exact-ro')
        self.assertEqual(self.steps, ['unchanged-held-b', 'unchanged-replacement', 'unchanged-a',
                                      'unchanged-sibling', 'unchanged-guard', 'deny-listener', 'leaf-alive',
                                      'unchanged-after-stop'])

    def test_a_read_only_b_read_by_name_or_from_a_copy_is_not_evidence(self):
        for tamper, message in [('first-b', 'peer did not observe original RO file'),
                                ('by-name', 'peer did not read the granted object again'),
                                ('copy', 'peer did not read the granted object again')]:
            with self.subTest(tamper=tamper):
                with self.assertRaisesRegex(obs.Check, f'^{message}$'):
                    self.flow('exact-ro', tamper=tamper)
                self.assertEqual(self.phases[-1], 74)
                self.assertEqual(self.steps, [])

    def test_each_exact_scenario_gets_a_private_placement_and_no_other_does(self):
        execute = load('execute')
        class Spawned(Exception):
            pass
        spawned = []
        def popen(argv, *, env, pass_fds, **_):
            spawned.append((argv, env, pass_fds))
            raise Spawned
        inherited = dict.fromkeys(('HOME', 'PATH', 'TMPDIR', 'XDG_RUNTIME_DIR', 'SEALED_TEST_ADAPTER',
                                   'SEALED_TEST_PEER'), 'x')
        for scenario, placed in [('exact-files', True), ('exact-ro', True), ('exact-rw', True),
                                 ('mixed', True), ('many-files', True), ('live-folder', False),
                                 ('multi-folder', False), ('exact-wo', None), ('many', None), ('', None)]:
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
                label = os.path.join(tmp, 'r7-label')
                os.mkdir(label, 0o700)
                for p in [patch.dict(sys.modules, witness=w, observations=obs), patch.object(sys, 'path', list(sys.path)),
                          patch.dict(os.environ, inherited), patch.object(os, 'getuid', return_value=1000),
                          patch.object(os, 'getgroups', return_value=[]),
                          patch.object(execute.tempfile, 'mkdtemp', return_value=label),
                          patch.object(os, 'stat', return_value=SimpleNamespace(st_dev=-1)),
                          patch.object(execute.subprocess, 'Popen', side_effect=popen)]:
                    stack.enter_context(p)
                if placed is None:
                    with self.assertRaisesRegex(obs.Check, '^unexpected acceptance identity or scenario$'):
                        execute.main(scenario, 'case', mark=lambda _: None)
                    self.assertEqual(spawned, [])
                    continue
                with self.assertRaises(Spawned):
                    execute.main(scenario, 'case', mark=lambda _: None)
                argv, env, fds = spawned.pop()
                self.assertEqual(argv[:4], ['/infra/harness', '--ignored', '--exact', 'case'])
                self.assertEqual('R7_EXACT_PROJECT_ROOT' in env, placed)
                self.assertEqual(len(fds), 2 if placed else 1)
                if placed:
                    self.assertEqual(env['R7_EXACT_PROJECT_ROOT'], label)
                    self.assertEqual(int(env['R7_EXACT_PROJECT_FD']), fds[1])
                    self.assertEqual(os.fstat(fds[1]).st_ino, os.lstat(label).st_ino)
                    os.close(fds[1])

    def test_each_exact_scenario_runs_on_its_boundary_only(self):
        for scenario, machine, message in [('exact-ro', 'x86_64', 'wrong architecture'),
                                           ('exact-rw', 'x86_64', 'wrong architecture'),
                                           ('exact-files', 'aarch64', 'wrong architecture'),
                                           ('exact-wo', 'x86_64', 'wrong scenario')]:
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
                left, right = socket.socketpair()
                stack.enter_context(left)
                stack.enter_context(right)
                project = os.open(tmp, os.O_DIRECTORY)
                stack.callback(os.close, project)
                phases = []
                with patch.object(os, 'uname', return_value=SimpleNamespace(machine=machine)), \
                     self.assertRaisesRegex(obs.Check, f'^{message}$'):
                    w.verify(scenario, left, (tmp, project), time.monotonic() + 2, mark=phases.append)
                self.assertEqual(phases, [])
                right.setblocking(False)
                with self.assertRaises(BlockingIOError):
                    right.recv(1)  # Nothing was sent.


MIXED_CODES = [b'17', b'18', b'19', b'01', b'02', b'03', b'04', b'20', b'28', b'21', b'22', b'29', b'05', b'06']
MULTI_CODES = [b'17', b'18', b'19', b'20', b'28', b'21', b'22', b'29']
MANY_CODES = [b'23', b'24', b'04', b'25', b'26', b'27']


class NMounts(unittest.TestCase):
    """mixed, multi-folder and many-files: the verifier against a simulated
    harness and peer that follow the contract; no VM, FUSE or mount."""

    def flow(self, scenario, machine, fail=None, tamper=None, placement=None):
        # fail: a peer.c frame code, sent where that step first runs. tamper:
        # see each test. placement: a function that changes the harness's
        # placement frame.
        deadline = time.monotonic() + 30
        n = w.LIVE.get(scenario, 0)
        exact = scenario in w.EXACT
        jail = machine == 'aarch64'
        failures = []
        self.phases, self.steps = [], []
        with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
            live, files = Path(tmp) / 'live', Path(tmp) / 'exact'
            live.mkdir()
            files.mkdir()
            project = os.open(files, os.O_DIRECTORY)
            stack.callback(os.close, project)
            left, right = socket.socketpair()
            stack.enter_context(left)

            class Failed(Exception):
                pass

            def subject():
                try:
                    with right, ExitStack() as child:
                        begin = w.receive(right, deadline)
                        vm = hashlib.sha256(begin['state_key'].encode()).hexdigest()[:32]
                        run = {'vm_id': vm, 'instance': 17, 'seal_id': begin['seal_id']}
                        names = [f'notes-{i + 1:032x}' for i in range(n)]
                        for name in names:
                            (live / name).mkdir()
                        message = {'stage': 'placement'}
                        if n == 1:
                            message['name'] = names[0]
                        elif n:
                            message['names'] = names
                        w.send(right, placement(message) if placement else message, deadline)
                        self.assertEqual(w.receive(right, deadline), {'stage': 'start'})
                        w.send(right, {'stage': 'started', 'boundary': 'jail' if jail else 'vm', 'run': run}, deadline)
                        stream = child.enter_context(socket.create_connection(('127.0.0.1', begin['allow_port']), 2))
                        w.send_bytes(stream, w.read_bytes(stream, 16, deadline), deadline)
                        if n:  # The verifier's canary label follows the challenge.
                            self.assertEqual(w.read_bytes(stream, 38, deadline), begin['label'].encode())

                        def at(code):
                            # Like need() in peer.c: the frame, then read until the verifier closes.
                            if code == fail:
                                w.send_bytes(stream, w.PEER_FAILED + fail, deadline)
                                stream.shutdown(socket.SHUT_WR)
                                while stream.recv(65536):
                                    pass
                                raise Failed

                        def reply(path):
                            w.send_bytes(stream, path.read_bytes(), deadline)

                        def folder(i):  # The guest's /notas or /notas/<i>: placement i.
                            return live / names[i]

                        def before():
                            for i in range(n):
                                at(b'17'); at(b'18'); at(b'19')
                                j = (i + 1) % n if tamper == 'cross' else i
                                reply(folder(j) / w.note_name(n, j, 'janeiro'))

                        def after():
                            at(b'20')
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'N')
                            for i in range(n):
                                at(b'28'); at(b'21')
                            at(b'22')
                            if tamper == 'leak':  # Another folder's note shows up in this publisher.
                                (folder(n - 1) / w.note_name(n, 0, 'fevereiro')).write_bytes(b'x' * 16)
                            for i in range(n):
                                at(b'29')
                                reply(folder(i) / w.note_name(n, i, 'fevereiro'))

                        def write_b(original):
                            at(b'05')
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'w' if jail else b'W')
                            size, = struct.unpack('>I', w.read_bytes(stream, 4, deadline))
                            data = w.read_bytes(stream, size, deadline)
                            at(b'06')
                            original.seek(7); original.write(data)
                            original.seek(7); data = original.read()
                            if tamper == 'mode':
                                os.fchmod(original.fileno(), 0o644)
                            w.send_bytes(stream, data, deadline)

                        if scenario == 'mixed':
                            original = child.enter_context((files / 'b').open('r+b', buffering=0))
                            before()
                            at(b'01'); reply(files / 'a')
                            at(b'02'); reply(files / 'b')
                            at(b'03'); at(b'04')
                            for code in JAIL_RW_CHECKS if jail else []:
                                at(code)
                            after()
                            write_b(original)
                        elif scenario == 'multi-folder':
                            before()
                            after()
                        else:
                            paths = [files / f'f{i}' for i in range(w.FILES)]
                            writable = range(0, w.FILES, w.RW_EVERY)
                            held = [child.enter_context(paths[i].open('r+b', buffering=0)) for i in writable]
                            granted = {i: child.enter_context(paths[i].open('rb', buffering=0)) for i in w.REREAD}
                            for i, path in enumerate(paths):
                                at(b'23')
                                reply(paths[1] if tamper == 'swap' and i == 0 else path)
                            at(b'24'); at(b'04'); at(b'25')
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'M')
                            fresh = w.read_bytes(stream, 16 * len(writable), deadline)
                            for k, (i, original) in enumerate(zip(writable, held)):
                                at(b'26')
                                target = paths[i].open('r+b', buffering=0) if tamper == 'by-name' and k == 3 \
                                    else original
                                target.seek(0); target.write(fresh[16 * k:16 * k + 16])
                                target.seek(0); back = target.read(16)
                                if target is not original:
                                    target.close()
                                w.send_bytes(stream, back, deadline)
                            for i in w.REREAD:
                                at(b'27')
                                if tamper == 'reread-by-name' and i == w.REREAD[-1]:
                                    reply(paths[i])  # The name, not the granted object.
                                else:
                                    granted[i].seek(0)
                                    w.send_bytes(stream, granted[i].read(), deadline)
                            if tamper == 'ro':
                                paths[5].write_bytes(b'x' * 16)
                            elif tamper == 'mode':
                                os.chmod(paths[5], 0o644)
                            elif tamper == 'replacement':
                                paths[w.RW_EVERY * 2].write_bytes(b'x' * 16)
                        if tamper == 'deny':
                            socket.create_connection(('127.0.0.1', begin['deny_port']), 2).close()
                        self.assertEqual(w.receive(right, deadline), dict(stage='stop', vm_id=vm, instance=17))
                        stream.close()
                        if tamper == 'after-stop':
                            (files / ('a' if scenario == 'mixed' else 'f3')).write_bytes(b'x' * 16)
                        for name in names:
                            for note in (live / name).iterdir():
                                note.unlink()
                            (live / name).rmdir()
                        w.send(right, dict(stage='stopped', vm_id=vm, instance=17, state='stopped',
                                           exit_code=0, signal=None), deadline)
                        self.assertEqual(w.receive(right, deadline), {'stage': 'verified'})
                except Failed:
                    pass
                except Exception as e:
                    failures.append(e)
            worker = threading.Thread(target=subject, daemon=True)
            worker.start()
            mounts = iter(range(1000, 2000))
            with patch.object(w, 'LIVE_PROJECT', str(live)), patch.object(w, 'LeafWitness', InertLeaf), \
                 patch.object(w, 'delegated_parent', return_value=Path(tmp)), \
                 patch.object(w, 'check_publisher', side_effect=lambda *_: next(mounts)), \
                 patch.object(os, 'uname', return_value=SimpleNamespace(machine=machine)):
                try:
                    w.verify(scenario, left, (str(files), project) if exact else None, deadline,
                             mark=self.phases.append, step=self.steps.append)
                finally:
                    left.close()
                    worker.join(10)
            self.assertEqual(self.phases, [71, 72, 78, 79, 80, 81, 73, 74, 75, 76])
            self.assertFalse(worker.is_alive())
            if failures:
                raise failures[0]

    def test_each_lane_runs_on_both_boundaries(self):
        expected = {
            'mixed': ['folder-notes', 'held-write', 'held-inode-bytes', 'unchanged-mode-b', 'unchanged-replacement', 'unchanged-a',
                      'unchanged-sibling', 'unchanged-guard', 'deny-listener', 'leaf-alive', 'unchanged-after-stop'],
            'multi-folder': ['folder-notes', 'unchanged-guard', 'deny-listener', 'leaf-alive'],
            'many-files': ['held-inode-bytes', 'unchanged-granted', 'unchanged-replacement', 'unchanged-sibling',
                           'unchanged-guard', 'deny-listener', 'leaf-alive', 'unchanged-after-stop'],
        }
        for scenario, steps in expected.items():
            for machine in ('x86_64', 'aarch64'):
                with self.subTest(scenario=scenario, machine=machine):
                    self.flow(scenario, machine)
                    self.assertEqual(self.steps, steps)

    def test_a_peer_failure_frame_names_only_its_fixed_step(self):
        for scenario, machine, codes in [('mixed', 'x86_64', MIXED_CODES),
                                         ('mixed', 'aarch64', MIXED_CODES[:7] + JAIL_RW_CHECKS + MIXED_CODES[7:]),
                                         ('multi-folder', 'aarch64', MULTI_CODES),
                                         ('many-files', 'x86_64', MANY_CODES)]:
            for code in codes:
                key = w.PEER_STEPS[code]
                with self.subTest(scenario=scenario, machine=machine, code=code):
                    with self.assertRaisesRegex(obs.Check, '^peer reported a failed step$'):
                        self.flow(scenario, machine, fail=code)
                    # In the mixed lane the folder's new note comes before the write.
                    late = scenario == 'mixed' and key in ('write-request', 'held-inode-pwrite')
                    self.assertEqual(self.steps, ['folder-notes', 'held-write', key] if late else [key])
                    first = key in ('list-folder', 'hide-note', 'read-note', 'read-file')
                    self.assertEqual(self.phases[-1], 73 if first else 74)

    def test_a_wrong_view_or_a_changed_host_file_names_the_check(self):
        for scenario, machine, tamper, message, step, phase in [
            ('multi-folder', 'x86_64', 'cross', 'peer did not observe the authorized original bytes', None, 73),
            ('multi-folder', 'aarch64', 'leak', 'publisher listing changed', 'folder-notes', 74),
            ('mixed', 'aarch64', 'leak', 'publisher listing changed', 'folder-notes', 74),
            ('mixed', 'x86_64', 'mode', 'granted file mode or owner changed', 'unchanged-mode-b', 74),
            ('mixed', 'aarch64', 'after-stop', 'witness bytes changed', 'unchanged-after-stop', 76),
            ('mixed', 'x86_64', 'deny', 'unlisted listener received traffic', 'deny-listener', 74),
            ('many-files', 'x86_64', 'swap', 'peer did not observe the authorized original bytes', None, 73),
            ('many-files', 'aarch64', 'by-name', 'witness bytes changed', 'held-inode-bytes', 74),
            ('many-files', 'x86_64', 'reread-by-name', 'peer did not read the granted object again', None, 74),
            ('many-files', 'x86_64', 'ro', 'witness bytes changed', 'unchanged-granted', 74),
            ('many-files', 'aarch64', 'mode', 'granted file mode or owner changed', 'unchanged-granted', 74),
            ('many-files', 'x86_64', 'replacement', 'witness bytes changed', 'unchanged-replacement', 74),
            ('many-files', 'aarch64', 'after-stop', 'witness bytes changed', 'unchanged-after-stop', 76),
        ]:
            with self.subTest(scenario=scenario, machine=machine, tamper=tamper):
                with self.assertRaisesRegex(obs.Check, f'^{message}$'):
                    self.flow(scenario, machine, tamper=tamper)
                self.assertEqual(self.steps[-1] if self.steps else None, step)
                self.assertEqual(self.phases[-1], phase)

    def test_the_multi_folder_placement_names_each_folder_once(self):
        for label, change in [('one name', lambda m: {'stage': 'placement', 'name': m['names'][0]}),
                              ('one short', lambda m: {**m, 'names': m['names'][:-1]}),
                              ('one more', lambda m: {**m, 'names': m['names'] + ['notes-' + 'f' * 32]}),
                              ('twice', lambda m: {**m, 'names': m['names'][:-1] + m['names'][:1]}),
                              ('not a name', lambda m: {**m, 'names': m['names'][:-1] + ['../notes']}),
                              ('not a list', lambda m: {**m, 'names': ','.join(m['names'])}),
                              ('extra key', lambda m: {**m, 'name': m['names'][0]})]:
            with self.subTest(label=label):
                with self.assertRaisesRegex(obs.Check, '^unrecognized live placement$'):
                    self.flow('multi-folder', 'x86_64', placement=change)
                self.assertEqual(self.phases, [71])
        with self.assertRaisesRegex(obs.Check, '^unrecognized live placement$'):
            self.flow('mixed', 'aarch64', placement=lambda m: {'stage': 'placement', 'name': m['names'][0]})

    def test_the_verifier_raises_only_its_own_open_file_limit(self):
        need = w.FILES + 1024
        for limits, expected, message in [((1024, 524288), (need, 524288), None),
                                          ((4096, 524288), None, None),
                                          ((1024, 1100), None, 'open file limit below the file cap')]:
            with self.subTest(limits=limits), patch.object(w.resource, 'getrlimit', return_value=limits), \
                 patch.object(w.resource, 'setrlimit') as setrlimit:
                if message:
                    with self.assertRaisesRegex(obs.Check, f'^{message}$'):
                        w.room_for(need)
                else:
                    w.room_for(need)
                if expected:
                    setrlimit.assert_called_once_with(w.resource.RLIMIT_NOFILE, expected)
                else:
                    setrlimit.assert_not_called()
        # The harness starts before verify(), so it keeps the unit's limit.
        execute = (INFRA / 'execute.py').read_text()
        self.assertLess(execute.index('subprocess.Popen('), execute.index('verify(scenario, observer'))


class LeafWitnessDescriptors(unittest.TestCase):
    """The real LeafWitness while the verifier holds every many-files grant open."""

    def test_exited_fails_closed_on_an_invalid_descriptor(self):
        r, wr = os.pipe()
        os.close(wr)
        os.close(r)
        with self.assertRaises(OSError):
            obs.exited(r)

    def test_the_leaf_witness_works_above_fd_setsize(self):
        import resource
        soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        need = w.FILES + 1024
        if hard != resource.RLIM_INFINITY and hard < need:
            self.skipTest('hard open file limit below the lane')
        held, proc = [], None
        try:
            w.room_for(need)
            held = [os.open(os.devnull, os.O_RDONLY) for _ in range(w.FILES + 16)]
            proc = subprocess.Popen(['sleep', '30'])
            with tempfile.TemporaryDirectory() as tmp:
                parent = Path(tmp)
                leaf = obs.LeafWitness(parent)
                cell = parent / ('iii-sealed-' + 'a' * 32)
                cell.mkdir()
                (cell / 'cgroup.procs').write_text(f'{proc.pid}\n')
                (cell / 'cgroup.events').write_text('populated 1\n')
                try:
                    leaf.capture()
                    self.assertGreater(min(leaf.pids), 1023)  # Above select()'s FD_SETSIZE.
                    leaf.assert_live()
                    proc.kill()
                    proc.wait(5)
                    for f in cell.iterdir():
                        f.unlink()
                    cell.rmdir()
                    leaf.confirm_removed(time.monotonic() + 5)
                finally:
                    leaf.close()
        finally:
            if proc is not None and proc.poll() is None:
                proc.kill()
                proc.wait(5)
            for fd in held:
                os.close(fd)
            resource.setrlimit(resource.RLIMIT_NOFILE, (soft, hard))
        # No select() on a pidfd is left in the verifier.
        self.assertNotIn('select.select(', (INFRA / 'observations.py').read_text())


class PeerFrame(unittest.TestCase):
    """The reviewed peer.c failure path, built with the host compiler: no VM."""

    def test_the_peer_enum_and_the_verifier_codes_agree(self):
        source = (INFRA / 'peer.c').read_text()
        names = re.search(r'enum \{ NO_STEP, ([A-Z_, ]+) \};', source).group(1).split(', ')
        self.assertEqual([n.lower().replace('_', '-') for n in names], list(w.PEER_STEPS.values()))
        self.assertEqual(list(w.PEER_STEPS), [f'{i:02d}'.encode() for i in range(1, len(names) + 1)])
        def steps(start, end):
            return re.findall(r'step = ([A-Z_]+);', source[source.index(start):source.index(end)])
        contract = steps('static void contract_b(', 'static void read_ab(')
        read_ab = steps('static void read_ab(', 'static void write_b(')
        write_b = steps('static void write_b(', 'static void exact(')
        ro = steps('static void exact_ro(', 'static int rw_file(')
        before = steps('static void folders_before(', 'static void folders_after(')
        after = steps('static void folders_after(', 'static void live(')
        label = steps('static void marker_path(', 'static void folders_before(')
        many = steps('static void many(', 'static int count_is(')
        self.assertEqual(contract, names[9:16])
        self.assertEqual(read_ab, names[:4])
        self.assertEqual(write_b, ['WRITE_REQUEST', 'HELD_INODE_PWRITE', 'NO_STEP'])
        self.assertEqual(ro, ['READ_A', 'READ_B', 'REFUSE_WRITE_A', 'REFUSE_WRITE_B', 'HIDE_SIBLING',
                              'REREAD_REQUEST', 'REREAD_B', 'NO_STEP'])
        self.assertEqual(before, ['LIST_FOLDER', 'HIDE_NOTE', 'READ_NOTE', 'NO_STEP'])
        self.assertEqual(after, ['NOTE_REQUEST', 'LIST_FOLDER_AGAIN', 'REFUSE_NOTE_WRITE', 'HIDE_PROTECTED',
                                 'READ_NEW_NOTE', 'NO_STEP'])
        self.assertEqual(label, ['SELECT_LANE', 'NO_STEP'])
        self.assertEqual(many, ['READ_FILE', 'REFUSE_WRITE_FILE', 'HIDE_SIBLING', 'FILES_REQUEST', 'WRITE_FILE',
                                'REREAD_FILE', 'NO_STEP'])
        named = set(contract + read_ab + write_b + ro + before + after + label + many + ['SELECT_LANE']) - {'NO_STEP'}
        self.assertEqual(named, set(names))
        # Every step is set in one of these functions (after the declaration),
        # or in main() before the lane is chosen.
        main = steps('int main(', 'need(n==0); return 0;')
        self.assertEqual(main, ['SELECT_LANE'])
        self.assertEqual(len(re.findall(r'step = ([A-Z_]+);', source)),
                         1 + len(contract + read_ab + write_b + ro + before + after + label + many + main))
        # The jail's RW checks and its 'w' request; the composed lanes.
        self.assertIn('if (jail) contract_b();', source)
        self.assertIn("need(event==(jail ? 'w' : 'W'));", source)
        self.assertIn('static void exact(int sock, int jail) { read_ab(sock, jail); write_b(sock, jail); }', source)
        self.assertIn('folders_before(sock, MIXED_FOLDERS); read_ab(sock, jail);\n'
                      '    folders_after(sock, MIXED_FOLDERS, marker); write_b(sock, jail);', source)
        self.assertIn('folders_before(sock, n); folders_after(sock, n, marker);', source)

    def test_the_peer_selects_each_lane_from_the_harness_env(self):
        source = (INFRA / 'peer.c').read_text()
        main = source[source.index('int main('):]
        # A wrong env is a framed failure, before any lane runs.
        self.assertLess(main.index('peer = sock; step = SELECT_LANE;'), main.index('if(label && !folders'))
        for line in ['if(label && !folders && !files && !many_files) live(sock, label, 1);',
                     'else if(label && folders && !files && !many_files) {need(count_is(folders, FOLDERS)); '
                     'live(sock, label, FOLDERS);}',
                     'else if(label && folders && files && !many_files) {',
                     'need(count_is(folders, MIXED_FOLDERS) && (!strcmp(files,"1") || !strcmp(files,"rw")));',
                     'mixed(sock, label, !strcmp(files,"rw"));',
                     'else if(!label && !folders && !files && many_files) {need(count_is(many_files, FILES)); '
                     'many(sock);}',
                     'else if(!label && !folders && !many_files && files && !strcmp(files,"ro")) exact_ro(sock);',
                     'else if(!label && !folders && !many_files && files && !strcmp(files,"rw")) exact(sock, 1);',
                     'else {need(!label && !folders && !many_files && files && !strcmp(files,"1")); exact(sock, 0);}']:
            self.assertIn(line, main)
        count = source[source.index('static int count_is('):source.index('int main(')]
        self.assertIn('return *s && !*end && errno == 0 && n == want;', count)

    def test_the_peer_and_the_verifier_share_the_caps_and_names(self):
        source = (INFRA / 'peer.c').read_text()
        caps = re.search(r'enum \{ FOLDERS = (\d+), FILES = (\d+), RW_EVERY = (\d+), MIXED_FOLDERS = (\d+), '
                         r'PATH_SIZE = 64 \};', source)
        self.assertEqual(tuple(map(int, caps.groups())), (w.FOLDERS, w.FILES, w.RW_EVERY, w.MIXED_FOLDERS))
        # The owner's caps: 32 folders and 1024 exact files per run; 16 of the files RW.
        self.assertEqual((w.FOLDERS, w.FILES, len(range(0, w.FILES, w.RW_EVERY))), (32, 1024, 16))
        self.assertEqual(w.LIVE, {'live-folder': 1, 'mixed': 2, 'multi-folder': 32})
        # peer.c's names, as the verifier writes them.
        for line in ['snprintf(out, PATH_SIZE, "/notas") : snprintf(out, PATH_SIZE, "/notas/%d", i)',
                     'snprintf(out, PATH_SIZE, "%s.csv", month) : snprintf(out, PATH_SIZE, "%s-%02d.csv", month, i)',
                     ': snprintf(out, PATH_SIZE, "/notas/%d/%s-%02d.csv", i, month, i);',
                     'static int rw_file(int i) { return i % RW_EVERY == 0; }',
                     'int k = snprintf(out, PATH_SIZE, "/data/f%d", i);']:
            self.assertIn(line, source)
        self.assertEqual([w.note_name(1, 0, 'janeiro'), w.note_name(32, 7, 'fevereiro')],
                         ['janeiro.csv', 'fevereiro-07.csv'])
        # The RO files the many-files peer reads again.
        self.assertIn('static const int reread[] = {%s};' % ', '.join(map(str, w.REREAD)), source)
        self.assertTrue(all(i % w.RW_EVERY and 0 <= i < w.FILES for i in w.REREAD))
        # A name plus the folder number fits peer.c's PATH_SIZE.
        self.assertLess(len('/notas/31/fevereiro-31.csv'), 64)

    def test_the_many_files_peer_checks_each_file(self):
        source = (INFRA / 'peer.c').read_text()
        body = source[source.index('static void many('):source.index('static int count_is(')]
        self.assertEqual(re.findall(r'need\((.*?)\);(?:\s|$)', body), [
            "event=='M'",
            'fd >= 0',
            'pwrite(fd, fresh[i / RW_EVERY], sizeof(back), 0) == (ssize_t)sizeof(back)',
            'pread(fd, back, sizeof(back), 0) == (ssize_t)sizeof(back)',
            'close(fd) == 0',
        ])
        self.assertIn('if (rw_file(i)) continue;\n        step = REFUSE_WRITE_FILE; file_path(path, i); '
                      'refused(path, O_WRONLY);', body)
        self.assertIn('for (int i = 0; i < FILES; i += RW_EVERY) {', body)
        self.assertIn('step = REREAD_FILE; file_path(path, reread[k]); file_reply(sock, path);', body)
        self.assertIn('step = HIDE_SIBLING; hidden("/data/sibling");', body)
        after = source[source.index('static void folders_after('):source.index('static void live(')]
        self.assertIn('refused(made, O_CREAT | O_EXCL | O_WRONLY);', after)
        self.assertIn('note_path(path, n, i, "janeiro"); refused(path, O_WRONLY);', after)
        self.assertIn('note_path(path, n, i, "fevereiro"); refused(path, O_WRONLY);', after)
        self.assertIn('step = HIDE_PROTECTED; hidden(marker);', after)
        # The marker's label comes from the verifier; the harness's env must match it.
        label = source[source.index('static void marker_path('):source.index('static void folders_before(')]
        self.assertIn('getbytes(sock, label, sizeof(label) - 1);', label)
        self.assertIn('need(!strncmp(label, prefix, sizeof(prefix)-1) && !strcmp(env, label));', label)

    def test_the_jail_rw_peer_checks_each_refusal(self):
        # No runtime test: it needs a user namespace or a FUSE mount. Pin the
        # statements instead, so a dropped or weakened check fails here.
        source = (INFRA / 'peer.c').read_text()
        body = source[source.index('static void contract_b('):source.index('static void read_ab(')]
        self.assertEqual(re.findall(r'need\((.*?)\);(?:\s|$)', body), [
            'fd >= 0',
            'truncating == -1 && beyond(errno)',
            'truncate("/data/b", 0) == -1 && beyond(errno)',
            'ftruncate(fd, 0) == -1 && beyond(errno)',
            'appending == -1 && beyond(errno)',
            'chmod("/data/b", 0644) == -1 && beyond(errno)',
            'utimensat(AT_FDCWD, "/data/b", epoch, 0) == -1 && beyond(errno)',
            'beyond(posix_fallocate(fd, 4 << 20, 4096))',
            'mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) == MAP_FAILED && beyond(errno)',
            'close(fd) == 0',
        ])
        for opened in ['int fd = open("/data/b", O_RDWR | O_CLOEXEC);',
                       'int truncating = open("/data/b", O_RDWR | O_TRUNC | O_CLOEXEC);',
                       'int appending = open("/data/b", O_WRONLY | O_APPEND | O_CLOEXEC);']:
            self.assertIn(opened, body)
        beyond = source[source.index('static int beyond('):source.index('static void contract_b(')]
        self.assertIn('return e == ENOSYS || e == EOPNOTSUPP || e == EPERM || e == EACCES || e == EROFS'
                      ' || e == ENODEV;', beyond)
        # Past the 2 MiB write, so a growth the mediator let through changes B's length.
        self.assertGreater(4 << 20, 7 + w.LARGE)

    def test_a_failed_step_sends_one_frame_and_reads_until_the_verifier_closes(self):
        with tempfile.TemporaryDirectory() as tmp:
            src, exe = Path(tmp) / 'driver.c', Path(tmp) / 'driver'
            src.write_text('#define main peer_main\n#include "peer.c"\n#undef main\n'
                           'int main(int argc, char **argv) {\n'
                           '    if (argc != 3) return 2;\n'
                           '    peer = atoi(argv[1]); step = atoi(argv[2]);\n'
                           '    need(1); need(0); return 3;\n}\n')
            subprocess.run(['cc', '-std=c11', '-D_POSIX_C_SOURCE=200809L', '-Wall', '-Wextra', '-Werror', '-O2',
                            '-I', str(INFRA), str(src), '-o', str(exe)], check=True, timeout=30)
            for code, key in [(0, None)] + [(int(c), k) for c, k in w.PEER_STEPS.items()]:
                with self.subTest(code=code), ExitStack() as stack:
                    left, right = socket.socketpair()
                    stack.enter_context(left)
                    with right:
                        proc = subprocess.Popen([str(exe), str(right.fileno()), str(code)], pass_fds=(right.fileno(),))
                    until = time.monotonic() + 5
                    steps = []
                    if key is None:
                        self.assertEqual(proc.wait(5), 1)
                        self.assertEqual(left.recv(1), b'')
                        continue
                    # The verifier's whole write request: the peer reads it, so no reset hides the frame.
                    w.send_bytes(left, b'W' + struct.pack('>I', w.LARGE) + bytes(w.LARGE), until)
                    with self.assertRaisesRegex(obs.Check, '^peer reported a failed step$'):
                        w.peer_reply(left, w.LARGE, until, steps.append)
                    self.assertEqual(steps, [key])
                    self.assertEqual(left.recv(1), b'')  # Nothing after the frame.
                    with self.assertRaises(subprocess.TimeoutExpired):
                        proc.wait(0.2)  # Still reading until the verifier closes.
                    left.close()
                    self.assertEqual(proc.wait(5), 1)


if __name__ == '__main__':
    unittest.main()
