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
from unittest.mock import patch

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
            self.assertEqual(self.phases, list(range(71, 77)))
            self.assertFalse(worker.is_alive())
            if failures:
                raise failures[0]

    def test_live_same_connection_creation_and_stop(self):
        self.flow('live-folder')

    def test_exact_original_object_and_stop(self):
        self.flow('exact-files')

    def test_echo_without_host_write_is_not_evidence(self):
        with self.assertRaisesRegex(ValueError, 'unexpected witness length|witness bytes changed'):
            self.flow('exact-files', omit_write=True)
        self.assertEqual(self.phases, [71, 72, 73, 74])


if __name__ == '__main__':
    unittest.main()
