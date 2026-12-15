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
        # the guest changes, or 'deny' for a connection to the deny listener.
        deadline = time.monotonic() + 5
        exact = scenario == 'exact-files'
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
                        w.send(right, {'stage': 'started', 'boundary': 'vm', 'run': run}, deadline)
                        stream = child.enter_context(socket.create_connection(('127.0.0.1', begin['allow_port']), 2))
                        challenge = w.read_bytes(stream, 16, deadline)
                        def failed(sent):
                            # Like peer.c: the frame, then read until the verifier closes.
                            w.send_bytes(stream, sent + w.PEER_FAILED + fail, deadline)
                            stream.shutdown(socket.SHUT_WR)
                            while stream.recv(65536):
                                pass
                        if exact:
                            original = child.enter_context((root / 'b').open('r+b', buffering=0))
                            replies = [challenge, (root / 'a').read_bytes(), original.read()]
                            early = {b'01': 1, b'02': 2, b'99': 2, b'03': 3, b'04': 3, b'05': 3}.get(fail)
                            if early is not None:
                                failed(b''.join(replies[:early]))
                                return
                            w.send_bytes(stream, b''.join(replies), deadline)
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'W')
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
                            elif tamper is not None:
                                (root / tamper).write_bytes(b'x' * 16)
                            w.send_bytes(stream, data, deadline)
                        else:
                            w.send_bytes(stream, challenge + (folder / 'janeiro.csv').read_bytes(), deadline)
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'N')
                            w.send_bytes(stream, (folder / 'fevereiro.csv').read_bytes(), deadline)
                        if omit_write or tamper:
                            return
                        self.assertEqual(w.receive(right, deadline), dict(stage='stop', vm_id=vm, instance=17))
                        stream.close()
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
                 patch.object(os, 'uname', return_value=SimpleNamespace(machine='x86_64')):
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
        self.assertEqual(self.steps, ['unchanged-guard', 'deny-listener', 'leaf-alive'])

    def test_exact_original_object_and_stop(self):
        self.flow('exact-files')
        self.assertEqual(self.steps, ['held-inode-bytes', 'unchanged-replacement', 'unchanged-a', 'unchanged-sibling',
                                      'unchanged-guard', 'deny-listener', 'leaf-alive'])

    def test_echo_without_host_write_is_not_evidence(self):
        with self.assertRaisesRegex(ValueError, 'unexpected witness length|witness bytes changed'):
            self.flow('exact-files', omit_write=True)
        self.assertEqual(self.phases, [71, 72, 78, 79, 80, 81, 73, 74])
        self.assertEqual(self.steps, ['held-inode-bytes'])

    def test_a_peer_failure_frame_names_only_its_fixed_step(self):
        cases = [(code, key) for code, key in w.PEER_STEPS.items()] + [(b'99', 'other')]
        for code, key in cases:
            with self.subTest(code=code):
                with self.assertRaisesRegex(obs.Check, '^peer reported a failed step$'):
                    self.flow('exact-files', fail=code)
                self.assertEqual(self.steps, [key])
                self.assertEqual(self.phases[-1], 73 if key == 'read-a' else 74)

    def test_a_changed_file_or_listener_names_the_verifier_step(self):
        for tamper, key in [('b', 'unchanged-replacement'), ('a', 'unchanged-a'),
                            ('sibling', 'unchanged-sibling'), ('deny', 'deny-listener')]:
            with self.subTest(tamper=tamper):
                with self.assertRaises(obs.Check):
                    self.flow('exact-files', tamper=tamper)
                self.assertEqual(self.steps[-1], key)
                self.assertEqual(self.phases[-1], 74)


class PeerFrame(unittest.TestCase):
    """The reviewed peer.c failure path, built with the host compiler: no VM."""

    def test_the_peer_enum_and_the_verifier_codes_agree(self):
        source = (INFRA / 'peer.c').read_text()
        names = re.search(r'enum \{ NO_STEP, ([A-Z_, ]+) \};', source).group(1).split(', ')
        self.assertEqual([n.lower().replace('_', '-') for n in names], list(w.PEER_STEPS.values()))
        self.assertEqual(list(w.PEER_STEPS), [f'{i:02d}'.encode() for i in range(1, len(names) + 1)])
        body = source[source.index('static void exact('):source.index('int main(')]
        self.assertEqual(re.findall(r'step = ([A-Z_]+);', body), names + ['NO_STEP'])
        # Only the exact lane names steps (after the declaration); the live peer never sends a frame.
        self.assertEqual(re.findall(r'step = ([A-Z_]+);', source), ['NO_STEP'] + names + ['NO_STEP'])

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
