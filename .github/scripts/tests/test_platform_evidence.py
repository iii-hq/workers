"""Inert checks of the trusted verdict. No mounts, host cgroups or candidate code."""
import hashlib
import importlib.util
import os
from pathlib import Path
import socket
import struct
import sys
import tempfile
import time
import unittest
from contextlib import ExitStack
from unittest.mock import patch

INFRA = Path(__file__).resolve().parents[2] / 'platform-ci'


def module(name):
    spec = importlib.util.spec_from_file_location('pt_test_' + name, INFRA / (name + '.py'))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


obs = module('observations')
with patch.dict(sys.modules, observations=obs):
    witness = module('witness')
runner = module('execute')


class TrustedVerdict(unittest.TestCase):
    def test_candidate_transcript_is_not_a_receipt(self):
        name = 'worker_vm::example'
        summary = 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 256 filtered out; finished in 1.5s'
        success = f'running 1 test\ntest {name} ... ok\n{summary}\n'
        self.assertTrue(runner.transcript_ok(success.encode(), name))
        for invalid in ['', success.replace('1 passed', '0 passed'), success.replace('0 ignored', '1 ignored'),
                        success + summary, success + 'test worker_vm::example ... ok', success.replace(name, 'other')]:
            with self.subTest(invalid=invalid):
                self.assertFalse(runner.transcript_ok(invalid.encode(), name))
        with self.assertRaises(ValueError):
            obs.stopped({'result': success}, ('id', 1))

    def test_ready_and_stop_agree_on_generation_and_boundary(self):
        key, seal = 'disposable', 'f' * 32
        vm = hashlib.sha256(key.encode()).hexdigest()[:32]
        reply = dict(stage='started', boundary='vm', run=dict(vm_id=vm, instance=3, seal_id=seal))
        identity = obs.ready(reply, key, seal, 'vm')
        terminal = dict(stage='stopped', state='stopped', vm_id=vm, instance=3, exit_code=0, signal=None)
        obs.stopped(terminal, identity)
        for changes in [dict(instance=4), dict(instance=True), dict(signal=9), dict(exit_code=None), dict(state='running')]:
            with self.assertRaises(ValueError):
                obs.stopped({**terminal, **changes}, identity)
        with self.assertRaises(ValueError):
            obs.ready(reply, key, seal, 'jail')
        with self.assertRaises(ValueError):
            obs.ready(reply, key, 'e' * 32, 'vm')

    def test_descriptor_witness_distinguishes_replacement(self):
        with tempfile.TemporaryDirectory() as temp, ExitStack() as stack:
            root = witness.open_at(stack, None, temp, os.O_DIRECTORY)
            original = witness.create_file(stack, root, 'b', b'original')
            os.rename('b', 'renamed', src_dir_fd=root, dst_dir_fd=root)
            new = witness.create_file(stack, root, 'b', b'replaced')
            os.pwrite(original, b'UPDATED!', 0)
            witness.confirm_bytes(original, b'UPDATED!')
            witness.confirm_bytes(new, b'replaced')
            with self.assertRaises(ValueError):
                witness.confirm_bytes(new, b'UPDATED!')

    def test_leaf_requires_prior_observation_and_final_removal(self):
        with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
            parent = Path(tmp)
            w = obs.LeafWitness(parent)
            stack.callback(w.close)
            with self.assertRaises(ValueError):
                w.confirm_removed(time.monotonic() + 0.01)
            leaf = parent / ('iii-sealed-' + 'a' * 32)
            leaf.mkdir(); (leaf / 'cgroup.events').write_text('populated 1\n'); (leaf / 'cgroup.procs').write_text('123\n')
            r, write = os.pipe()
            with patch.object(os, 'pidfd_open', side_effect=lambda _: os.dup(r)):
                w.capture()
            os.close(r)
            os.close(write)  # simulated process is gone, but leaf still exists
            with self.assertRaises(ValueError):
                w.confirm_removed(time.monotonic() + 0.001)
            (leaf / 'cgroup.events').unlink(); (leaf / 'cgroup.procs').unlink(); leaf.rmdir()
            w.confirm_removed(time.monotonic() + 0.1)

    def test_corrupt_or_incomplete_observations_never_succeed(self):
        for body in [b'{"stage":"started","stage":"verified"}', b'{']:
            left, right = socket.socketpair()
            with left, right, self.assertRaises(ValueError):
                left.sendall(struct.pack('>I', len(body)) + body)
                witness.receive(right, time.monotonic() + 0.1)
        left, right = socket.socketpair()
        with left, right, self.assertRaises(ValueError):
            left.sendall(struct.pack('>I', 8) + b'{}'); left.shutdown(socket.SHUT_WR)
            witness.receive(right, time.monotonic() + 0.1)


if __name__ == '__main__':
    unittest.main()
