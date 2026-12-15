"""Verifier integration only: disposable files/sockets, no VM, FUSE or real cgroups."""
import hashlib
import importlib.util
import os
from pathlib import Path
import socket
import struct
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
    def flow(self, scenario, omit_write=False):
        deadline = time.monotonic() + 5
        exact = scenario == 'exact-files'
        failures = []
        self.phases = []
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
                        if exact:
                            original = child.enter_context((root / 'b').open('r+b', buffering=0))
                            w.send_bytes(stream, challenge + (root / 'a').read_bytes() + original.read(), deadline)
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'W')
                            n, = struct.unpack('>I', w.read_bytes(stream, 4, deadline))
                            data = w.read_bytes(stream, n, deadline)
                            if not omit_write:
                                original.seek(7); original.write(data)
                                original.seek(7); data = original.read()
                            w.send_bytes(stream, data, deadline)
                        else:
                            w.send_bytes(stream, challenge + (folder / 'janeiro.csv').read_bytes(), deadline)
                            self.assertEqual(w.read_bytes(stream, 1, deadline), b'N')
                            w.send_bytes(stream, (folder / 'fevereiro.csv').read_bytes(), deadline)
                        if omit_write:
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
                    w.verify(scenario, left, (tmp, project) if exact else None, deadline, mark=self.phases.append)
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

    def test_exact_original_object_and_stop(self):
        self.flow('exact-files')

    def test_echo_without_host_write_is_not_evidence(self):
        with self.assertRaisesRegex(ValueError, 'unexpected witness length|witness bytes changed'):
            self.flow('exact-files', omit_write=True)
        self.assertEqual(self.phases, [71, 72, 78, 79, 80, 81, 73, 74])


if __name__ == '__main__':
    unittest.main()
