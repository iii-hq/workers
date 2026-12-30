"""Verifier integration only: disposable files/sockets, no VM, FUSE, mount or real cgroups."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from contextlib import ExitStack, contextmanager
from types import SimpleNamespace
from unittest.mock import Mock, patch

INFRA = Path(__file__).resolve().parents[2] / 'platform-ci'


def load(name):
    spec = importlib.util.spec_from_file_location('pt_flow_' + name, INFRA / (name + '.py'))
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
    def flow(self, scenario, omit_write=False, fail=None, tamper=None, build='done'):
        # fail: a peer.c frame code, sent where that step runs. tamper: a file
        # the guest changes ('guard': the reserved marker; 'after-stop': A,
        # once the stop request arrived), 'deny' for a connection to the deny
        # listener, or on the read-only lane a wrong B read ('first-b',
        # 'copy': the bytes of the first read, 'by-name': the replacement),
        # or 'mode' / 'mode-after-stop': a changed mode of the granted B.
        # build (jail-build): 'done' a build leaf held processes and went
        # away before placement, 'none' no build leaf, 'left' one stays,
        # 'empty' a leaf that never held processes, 'misnamed' populated
        # leaves of other names, 'refused' no placement after prepare.
        deadline = time.monotonic() + 5
        read_only = scenario in ('exact-ro', 'jail-build')
        jail = scenario in ('exact-ro', 'exact-rw', 'jail-build')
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
                        if scenario == 'jail-build' and build not in ('none', 'refused'):
                            # Like the product's BuildLeaf: a populated leaf, then gone.
                            names = ['iii-build-' + 'A' * 32, 'iii-build-' + 'a' * 31] if build == 'misnamed' \
                                else ['iii-build-' + 'a' * 32]
                            for name in names:
                                (root / name).mkdir()
                                (root / name / 'cgroup.events').write_text(
                                    f'populated {0 if build == "empty" else 1}\nfrozen 0\n')
                            time.sleep(0.1)
                            if build != 'left':
                                for name in names:
                                    (root / name / 'cgroup.events').unlink()
                                    (root / name).rmdir()
                        w.send(right, {'stage': 'refused' if build == 'refused' else 'placement'}, deadline)
                        self.assertEqual(w.receive(right, deadline), {'stage': 'start'})
                        w.send(right, {'stage': 'started', 'boundary': boundary, 'run': run}, deadline)
                        stream = child.enter_context(socket.create_connection(('127.0.0.1', begin['allow_port']), 2))
                        challenge = w.read_bytes(stream, 16, deadline)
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
                        else:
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
                        if omit_write or tamper not in (None, 'after-stop', 'mode-after-stop'):
                            return
                        self.assertEqual(w.receive(right, deadline), dict(stage='stop', vm_id=vm, instance=17))
                        stream.close()
                        if tamper == 'after-stop':
                            change('a')
                        elif tamper == 'mode-after-stop':
                            os.fchmod(original.fileno(), 0o644)
                        w.send(right, dict(stage='stopped', vm_id=vm, instance=17, state='stopped',
                                           exit_code=0, signal=None), deadline)
                        self.assertEqual(w.receive(right, deadline), {'stage': 'verified'})
                except Exception as e:
                    failures.append(e)
            worker = threading.Thread(target=subject, daemon=True)
            worker.start()
            with patch.object(w, 'LeafWitness', InertLeaf), \
                 patch.object(w, 'delegated_parent', return_value=root), \
                 patch.object(os, 'uname', return_value=SimpleNamespace(machine=machine)):
                try:
                    w.verify(scenario, left, (tmp, project), None, deadline, mark=self.phases.append,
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
                    self.assertEqual(execute.exit_status('tree-ro', 'fixture'), expected)
                leaf.capture.assert_not_called()
                self.assertEqual(w.receive(left, until), later)
                self.assertEqual(w.receive(right, until), {'stage': 'start'})
                right.setblocking(False)
                with self.assertRaises(BlockingIOError):
                    right.recv(1)  # No verification, retry, stop or other acknowledgement.

    def test_exact_original_object_and_stop(self):
        self.flow('exact-files')
        self.assertEqual(self.steps, ['held-inode-bytes', 'unchanged-replacement', 'unchanged-a', 'unchanged-sibling',
                                      'unchanged-guard', 'deny-listener', 'leaf-alive', 'drain', 'unchanged-after-stop'])

    def test_exact_rw_on_the_jail_keeps_the_granted_mode_and_stops(self):
        self.flow('exact-rw')
        self.assertEqual(self.steps, ['held-inode-bytes', 'unchanged-mode-b', 'unchanged-replacement', 'unchanged-a',
                                      'unchanged-sibling', 'unchanged-guard', 'deny-listener', 'leaf-alive',
                                      'drain', 'unchanged-after-stop'])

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
                                      'drain', 'unchanged-after-stop'])

    def test_the_jail_build_lane_is_the_read_only_flow(self):
        # The harness builds the image in a jail before placement; the
        # verifier sees the exact-ro run.
        self.flow('jail-build')
        self.assertEqual(self.steps, ['build-leaf', 'unchanged-held-b', 'unchanged-replacement', 'unchanged-a',
                                      'unchanged-sibling', 'unchanged-guard', 'deny-listener', 'leaf-alive',
                                      'drain', 'unchanged-after-stop'])

    def test_the_jail_build_lane_needs_a_build_leaf_gone_before_placement(self):
        for build, message in [('none', 'no jail build before placement'),
                               ('empty', 'no jail build before placement'),
                               ('misnamed', 'no jail build before placement'),
                               ('left', 'jail build leaf left at placement')]:
            with self.subTest(build=build):
                with self.assertRaisesRegex(obs.Check, f'^{message}$'):
                    self.flow('jail-build', build=build)
                self.assertEqual(self.phases[-1], 71)
                self.assertEqual(self.steps, ['build-leaf'])

    def test_a_failure_before_placement_stops_the_build_watch(self):
        watches = []
        class Recorded(w.BuildWatch):
            def __init__(self, parent):
                super().__init__(parent)
                watches.append(self)
        with patch.object(w, 'BuildWatch', Recorded):
            with self.assertRaisesRegex(obs.Check, '^unexpected placement$'):
                self.flow('jail-build', build='refused')
        self.assertEqual(len(watches), 1)
        self.assertFalse(watches[0].thread.is_alive())

    def test_a_read_only_b_read_by_name_or_from_a_copy_is_not_evidence(self):
        for tamper, message in [('first-b', 'peer did not observe original RO file'),
                                ('by-name', 'peer did not read the granted object again'),
                                ('copy', 'peer did not read the granted object again')]:
            for scenario in ('exact-ro', 'jail-build'):
                with self.subTest(tamper=tamper, scenario=scenario):
                    with self.assertRaisesRegex(obs.Check, f'^{message}$'):
                        self.flow(scenario, tamper=tamper)
                    self.assertEqual(self.phases[-1], 74)
                    self.assertEqual(self.steps, ['build-leaf'] if scenario == 'jail-build' else [])

    def test_each_scenario_gets_its_placement_and_host_folders_before_the_harness(self):
        execute = load('execute')
        class Spawned(Exception):
            pass
        spawned, built = [], []
        def popen(argv, *, env, pass_fds, **_):
            # execute.main closes the project descriptor when it returns.
            spawned.append((argv, env, pass_fds, [os.fstat(fd).st_ino for fd in pass_fds[1:]]))
            raise Spawned
        class Folders:
            # Stands in for witness.Trees: /srv/pt-tree exists only in the unit.
            def __init__(self, scenario, arch):
                self.env = {'PT_TREE': '/srv/pt-tree'}
                if scenario in w.OUTSIDE_LANES:
                    self.env['PT_OUTSIDE'] = '/srv/pt-outside'
                if scenario == 'big-file':
                    self.env['PT_BIG_FILE_SHA256'] = 'a' * 64
                self.closed = False
                built.append(self)
            def close(self):
                self.closed = True
        inherited = dict.fromkeys(('HOME', 'PATH', 'TMPDIR', 'XDG_RUNTIME_DIR', 'SEALED_TEST_ADAPTER',
                                   'SEALED_TEST_PEER'), 'x')
        extra = {'ptextra': SimpleNamespace(gr_gid=27999)}
        for scenario, placed, folders in [('exact-files', True, False), ('exact-ro', True, False),
                                          ('exact-rw', True, False), ('many-files', True, False),
                                          ('jail-build', True, False),
                                          ('mixed', True, True), ('tree-ro', False, True), ('tree-rw', False, True),
                                          ('big-file', False, True), ('many-folders', False, True),
                                          ('live-folder', None, None), ('multi-folder', None, None),
                                          ('exact-wo', None, None), ('many', None, None), ('', None, None)]:
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
                label = os.path.join(tmp, 'pt-label')
                os.mkdir(label, 0o700)
                for p in [patch.dict(sys.modules, witness=w, observations=obs), patch.object(sys, 'path', list(sys.path)),
                          patch.dict(os.environ, inherited), patch.object(os, 'getuid', return_value=1000),
                          # The groups lane keeps its one extra group (accept.sh).
                          patch.object(os, 'getgroups', return_value=[27999] if scenario == 'exact-ro' else []),
                          patch.object(execute.grp, 'getgrnam', side_effect=extra.__getitem__),
                          patch.object(w, 'Trees', Folders),
                          patch.object(execute.tempfile, 'mkdtemp', return_value=label),
                          patch.object(os, 'stat', return_value=SimpleNamespace(st_dev=-1)),
                          patch.object(execute.subprocess, 'Popen', side_effect=popen)]:
                    stack.enter_context(p)
                built.clear()
                if placed is None:
                    with self.assertRaisesRegex(obs.Check, '^unexpected acceptance identity or scenario$'):
                        execute.main(scenario, 'case', mark=lambda _: None)
                    self.assertEqual((spawned, built), ([], []))
                    continue
                with self.assertRaises(Spawned):
                    execute.main(scenario, 'case', mark=lambda _: None)
                argv, env, fds, inodes = spawned.pop()
                self.assertEqual(argv[:4], ['/infra/harness', '--ignored', '--exact', 'case'])
                self.assertEqual('PT_EXACT_PROJECT_ROOT' in env, placed)
                self.assertEqual(len(fds), 2 if placed else 1)
                # The folders exist before the harness, and are closed after it.
                self.assertEqual(len(built), int(folders))
                self.assertEqual(env.get('PT_TREE'), '/srv/pt-tree' if folders else None)
                self.assertEqual('PT_OUTSIDE' in env, scenario in ('tree-ro', 'tree-rw'))
                self.assertEqual('PT_BIG_FILE_SHA256' in env, scenario == 'big-file')
                self.assertTrue(all(f.closed for f in built))
                if placed:
                    self.assertEqual(env['PT_EXACT_PROJECT_ROOT'], label)
                    self.assertEqual(int(env['PT_EXACT_PROJECT_FD']), fds[1])
                    self.assertEqual(inodes, [os.lstat(label).st_ino])

    def test_only_the_groups_lane_runs_with_its_one_extra_group(self):
        execute = load('execute')
        class Passed(Exception):
            pass
        self.assertEqual((w.GROUPS_LANE, w.EXTRA_GROUP), ('exact-ro', 'ptextra'))
        extra = {'ptextra': SimpleNamespace(gr_gid=27999)}
        for scenario, groups, names, ok in [('exact-ro', [27999], extra, True),
                                            ('exact-ro', [], extra, False),
                                            ('exact-ro', [27999, 28000], extra, False),
                                            ('exact-ro', [28000], extra, False),
                                            # A missing ptextra matches no list, an empty one included.
                                            ('exact-ro', [27999], {}, False),
                                            ('exact-ro', [], {}, False),
                                            ('exact-rw', [27999], extra, False),
                                            ('tree-ro', [27999], extra, False),
                                            ('jail-build', [27999], extra, False),
                                            ('exact-rw', [], extra, True),
                                            ('jail-build', [], {}, True)]:
            with self.subTest(scenario=scenario, groups=groups, names=sorted(names)), ExitStack() as stack:
                # The whole environment the verifier reads: only the identity can fail it.
                inherited = dict.fromkeys(('HOME', 'PATH', 'TMPDIR', 'XDG_RUNTIME_DIR', 'SEALED_TEST_ADAPTER',
                                           'SEALED_TEST_PEER'), 'x')
                for p in [patch.dict(sys.modules, witness=w, observations=obs), patch.object(sys, 'path', list(sys.path)),
                          patch.dict(os.environ, inherited),
                          patch.object(os, 'getuid', return_value=1000),
                          patch.object(os, 'getgroups', return_value=groups),
                          patch.object(execute.grp, 'getgrnam', side_effect=names.__getitem__),
                          # Past the identity check, the exact project comes next.
                          patch.object(execute.tempfile, 'mkdtemp', side_effect=Passed)]:
                    stack.enter_context(p)
                self.assertEqual(execute.lane_groups(scenario, w.GROUPS_LANE, w.EXTRA_GROUP) == groups, ok)
                if ok:
                    with self.assertRaises(Passed):
                        execute.main(scenario, 'case', mark=lambda _: None)
                else:
                    with self.assertRaisesRegex(obs.Check, '^unexpected acceptance identity or scenario$'):
                        execute.main(scenario, 'case', mark=lambda _: None)

    def test_each_exact_scenario_runs_on_its_boundary_only(self):
        for scenario, machine, message, trees in [('exact-ro', 'x86_64', 'wrong architecture', None),
                                                  ('jail-build', 'x86_64', 'wrong architecture', None),
                                                  ('exact-rw', 'x86_64', 'wrong architecture', None),
                                                  ('exact-files', 'aarch64', 'wrong architecture', None),
                                                  ('exact-wo', 'x86_64', 'wrong scenario', None),
                                                  ('live-folder', 'x86_64', 'wrong scenario', None),
                                                  # Host folders only with a folder lane, and always there.
                                                  ('exact-files', 'x86_64', 'wrong scenario', object()),
                                                  ('mixed', 'x86_64', 'wrong scenario', None)]:
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
                left, right = socket.socketpair()
                stack.enter_context(left)
                stack.enter_context(right)
                project = os.open(tmp, os.O_DIRECTORY)
                stack.callback(os.close, project)
                phases = []
                with patch.object(os, 'uname', return_value=SimpleNamespace(machine=machine)), \
                     self.assertRaisesRegex(obs.Check, f'^{message}$'):
                    w.verify(scenario, left, (tmp, project), trees, time.monotonic() + 2, mark=phases.append)
                self.assertEqual(phases, [])
                right.setblocking(False)
                with self.assertRaises(BlockingIOError):
                    right.recv(1)  # Nothing was sent.


MANY_CODES = [b'17', b'18', b'04', b'19', b'20', b'21']
# The peer's result lines of each folder lane, in peer.c's order; on
# many-folders, folder-rw and folder-ro are once per folder.
LANE_CHECKS = {
    'tree-ro': ['ro-tree', 'ro-hidden', 'ro-create', 'ro-mkdir', 'ro-unlink', 'ro-rename', 'ro-chmod', 'ro-truncate',
                'ro-open-write', 'live-read', 'live-wait', 'live-reread', 'live-new'],
    'tree-rw': ['rw-create', 'rw-mkdir', 'rw-write', 'rw-fsync', 'rw-truncate', 'rw-rename-file', 'rw-rename-dir',
                'rw-unlink', 'rw-rmdir', 'rw-setid', 'rw-symlink', 'rw-link', 'rw-mkfifo', 'rw-reserved',
                'rw-shared-write', 'rw-shared-read', 'move-open', 'move-step1', 'move-wait', 'move-write', 'move-gone',
                'rw-tree'],
    'big-file': ['big-read', 'big-write', 'big-fsync'],
    'many-folders': ['folders-tree', 'folder-rw', 'folder-ro', 'cross-rename'],
    'mixed': ['ro-tree', 'ro-create', 'rw-create', 'cross-rename', 'rw-rename-file', 'read-a', 'refuse-write-a',
              'contract-b', 'write-b', 'rw-tree'],
}


class Mounted:
    """os for witness.py, with another device for one directory: a stand-in
    for accept.sh's tmpfs on ro/mnt, which a test cannot mount."""

    def __init__(self, inode):
        self.inode = inode

    def __getattr__(self, name):
        return getattr(os, name)

    def shift(self, st):
        if st.st_ino != self.inode:
            return st
        values = list(st[:10])
        values[2] += 1
        return os.stat_result(values)

    def stat(self, *args, **kwargs):
        return self.shift(os.stat(*args, **kwargs))

    def fstat(self, fd):
        return self.shift(os.fstat(fd))


class Failed(Exception):
    pass


def sha(data):
    return hashlib.sha256(data).hexdigest()


class Guest:
    """A peer and a product that follow the contract: each check runs on the
    host folders (the guest's /data/<x> is <tree>/<x>, /data/a and /data/b
    the exact project's) and sends peer.c's result line. tamper: see each
    test."""

    def __init__(self, stream, host, seed, until, fail, tamper, jail):
        self.stream, self.host, self.seed, self.until = stream, host, seed, until
        self.fail, self.tamper, self.jail = fail, tamper, jail
        self.mount = host.tree / 'ro' / 'mnt'

    def drain(self):
        # Like need() in peer.c: read until the verifier closes.
        try:
            self.stream.shutdown(socket.SHUT_WR)
            while self.stream.recv(65536):
                pass
        except OSError:
            pass
        raise Failed

    def send(self, raw):
        w.send_bytes(self.stream, raw, self.until)

    def line(self, **message):
        self.send(json.dumps(message, separators=(',', ':')).encode('ascii') + b'\n')

    def at(self, name):
        if name == self.fail:
            self.line(check=name, ok=False)
            self.drain()

    def code(self, code):
        if code == self.fail:
            self.send(w.PEER_FAILED + code)
            self.drain()

    def done(self, name):
        self.line(check=name, ok=True)

    def ok(self, name):
        self.at(name)
        self.done(name)

    def digest(self, name, path):
        self.at(name)
        self.line(check=name, sha256=sha(path.read_bytes()))

    def walk(self, top, prefix):
        """What the product shows: directories and regular files, without a
        .iii name (any case) or an inner mount."""
        out = []

        def visit(path, rel):
            for name in sorted(os.listdir(path)):
                p, r = path / name, rel + name
                st = os.lstat(p)
                if name.lower() == '.iii' or p == self.mount:
                    continue
                if stat.S_ISDIR(st.st_mode):
                    out.append((r, 'dir', None))
                    visit(p, r + '/')
                elif stat.S_ISREG(st.st_mode):
                    out.append((r, 'file', sha(p.read_bytes())))
        visit(top, prefix + '/' if prefix else '')
        return out

    def listing(self, name, roots, extra=(), drop=0):
        self.at(name)
        entries = [e for top, prefix in roots for e in self.walk(top, prefix)]
        entries = entries[drop:] + list(extra)
        for path, kind, digest in entries:
            self.line(**{'check': name, 'path': path, 'kind': kind, **({'sha256': digest} if digest else {})})
        self.line(check=name, count=len(entries) + (self.tamper == 'count'))

    def lane(self, scenario, stack):
        if scenario != 'many-files':
            self.at('seed')  # lines_start() in peer.c
        getattr(self, scenario.replace('-', '_'))(stack)

    def tree_ro(self, _):
        ro, t = self.host.tree / 'ro', self.tamper
        if t in ('long', 'not-json'):
            self.send(b'{' + b'x' * 600 if t == 'long' else b'{"check":"ro-tree",}\n')
            self.drain()
        self.listing('ro-tree', [(ro, '')], extra=[('link-out', 'other', None)] if t == 'leak' else (),
                     drop=int(t == 'stale'))
        if t == 'extra-key':
            self.line(check='ro-hidden', ok=True, errno=2)
            self.drain()
        for name in LANE_CHECKS['tree-ro'][1 + (t == 'order'):-4]:
            self.ok(name)
        if t == 'ro-early':
            (ro / 'a/x').write_bytes(b'x' * 64)
        self.digest('live-read', ro / 'live.txt')
        self.at('live-wait')
        end = time.monotonic() + 10
        while not (ro / 'live.done').exists():
            assert time.monotonic() < end, 'no live.done'
            time.sleep(0.01)
        self.done('live-wait')
        if t == 'stale-read':  # A copy taken at start.
            self.at('live-reread')
            self.line(check='live-reread', sha256=sha(w.LIVE[0]))
        else:
            self.digest('live-reread', ro / 'live.txt')
        self.at('live-new')
        assert 'live-new.txt' in os.listdir(ro)
        last = json.dumps({'check': 'live-new', 'sha256': sha((ro / 'live-new.txt').read_bytes())},
                          separators=(',', ':')).encode() + b'\n'
        # One write: the verifier reads both lines in one chunk.
        self.send(last + (last if t == 'extra-line' else b''))

    def tree_rw(self, stack):
        rw, seed, t = self.host.tree / 'rw', self.seed, self.tamper
        self.at('rw-create')
        (rw / 'created.txt').write_bytes(w.pattern(seed, 'created.txt', 64))
        self.done('rw-create')
        self.at('rw-mkdir')
        (rw / 'm1/m2/m3/m4').mkdir(parents=True)
        self.done('rw-mkdir')
        self.at('rw-write')
        (rw / 'm1/m2/m3/m4/ten.bin').write_bytes(w.pattern(seed, 'ten.bin', 10 * w.MIB))
        self.done('rw-write')
        self.ok('rw-fsync')
        self.at('rw-truncate')
        os.truncate(rw / 'a/b/file-08', 5)
        self.done('rw-truncate')
        self.at('rw-rename-file')
        os.rename(rw / 'a/file-04', rw / 'p/file-04')
        self.done('rw-rename-file')
        self.at('rw-rename-dir')
        os.rename(rw / 'p/q', rw / 'a/q')
        self.done('rw-rename-dir')
        self.at('rw-unlink')
        os.unlink(rw / 'file-00')
        self.done('rw-unlink')
        self.at('rw-rmdir')
        os.rmdir(rw / 'empty')
        created = rw / 'created.txt'
        if t == 'setid-early':
            os.chmod(created, 0o2755)  # Before the host's read.
        self.done('rw-rmdir')
        assert w.read_bytes(self.stream, 1, self.until) == b'S'  # The host has read the mode.
        self.at('rw-setid')
        if t in ('setid-refused', 'setid-refused-changed', 'setid-replaced'):
            if t == 'setid-refused-changed':
                os.chmod(created, 0o755)  # The mode the transitional success gives.
            if t == 'setid-replaced':
                # Another file in its place, with the same bytes and mode.
                copy = rw / 'copy.tmp'
                copy.write_bytes(created.read_bytes())
                os.chmod(copy, stat.S_IMODE(created.stat().st_mode))
                os.rename(copy, created)
            self.line(check='rw-setid', setid='refused')  # EPERM: the mode stays.
        else:
            # Transitional (until workers#2316): done, and the product drops the set-ID bits.
            os.chmod(created, {'setid': 0o4755, 'setid-cleared-mode': 0o700}.get(t, 0o755))
            self.line(check='rw-setid', setid={'setid-other': 'kept'}.get(t, 'cleared'))
        for name in ('rw-symlink', 'rw-link', 'rw-mkfifo', 'rw-reserved', 'rw-shared-write'):
            self.ok(name)
        self.digest('rw-shared-read', rw / 'shared')
        self.at('move-open')
        held = stack.enter_context((rw / 'moving/f').open('r+b', buffering=0))
        self.done('move-open')
        self.at('move-step1')
        if t != 'no-step1':
            (rw / 'moving/step1').write_bytes(b'')
        self.done('move-step1')
        if t == 'no-step1':
            self.drain()
        self.at('move-wait')
        end = time.monotonic() + 10
        while not (rw / 'step1.done').exists():
            assert time.monotonic() < end, 'no step1.done'
            time.sleep(0.01)
        self.done('move-wait')
        self.at('move-write')
        # The product refuses the held descriptor (ESTALE or EIO); the host
        # allows at most one write of the pattern at 0, or a part of it.
        if t in ('one-write', 'part-write', 'two-writes'):
            held.seek(0)
            held.write(w.pattern(seed, 'moved', w.MIB if t != 'part-write' else 4096))
        if t == 'two-writes':
            held.seek(w.MIB - 16)
            held.write(b'x' * 16)
        self.done('move-write')
        self.at('move-gone')
        assert not (rw / 'moving').exists()
        self.done('move-gone')
        self.listing('rw-tree', [(rw, '')])

    def big_file(self, _):
        big, bigw = self.host.tree / 'big', self.host.tree / 'bigw'
        if self.tamper == 'wrong-digest':
            self.at('big-read')
            self.line(check='big-read', sha256='0' * 64)
        else:
            self.digest('big-read', big / 'big.bin')
        self.at('big-write')
        data = w.pattern(self.seed, 'out.bin', w.BIG_MIB * w.MIB)
        (bigw / 'out.bin').write_bytes(data[:-1] if self.tamper == 'short-write' else data)
        self.done('big-write')
        self.ok('big-fsync')

    def many_folders(self, _):
        tree = self.host.tree
        roots = [(tree / f'f{j:02d}', f'f{j:02d}') for j in range(w.FOLDERS)]
        if self.tamper == 'swap':
            roots[1] = (tree / 'f02', 'f01')
        self.listing('folders-tree', roots)
        for j in range(w.FOLDERS):
            name = f'f{j:02d}'
            if j % w.RW_FOLDER_EVERY:
                self.ok('folder-ro')
                continue
            self.at('folder-rw')
            (tree / name / 'new.txt').write_bytes(w.pattern(self.seed, name, 64))
            os.rename(tree / name / 'new.txt', tree / name / 'a/renamed.txt')
            self.done('folder-rw')
        self.at('cross-rename')
        (tree / 'f00/x').write_bytes(b'')
        self.done('cross-rename')

    def mixed(self, stack):
        ro, rw, files = self.host.tree / 'ro', self.host.tree / 'rw', self.host.files
        b = stack.enter_context((files / 'b').open('r+b', buffering=0))
        assert stat.S_IMODE(os.fstat(b.fileno()).st_mode) == w.MIXED_B_MODE == 0o660  # Group-writable grant.
        self.listing('ro-tree', [(ro, '')])
        self.ok('ro-create')
        self.at('rw-create')
        (rw / 'x').write_bytes(w.pattern(self.seed, 'x', 64))
        self.done('rw-create')
        self.ok('cross-rename')
        self.at('rw-rename-file')
        os.rename(rw / 'x', rw / 'a/x')
        self.done('rw-rename-file')
        self.digest('read-a', files / 'a')
        self.ok('refuse-write-a')
        if self.jail:
            self.ok('contract-b')
        self.at('write-b')
        b.seek(0)
        b.write(b'x' * 64 if self.tamper == 'write-b' else w.pattern(self.seed, 'b', 64))
        if self.tamper == 'mode':
            os.fchmod(b.fileno(), 0o644)
        elif self.tamper == 'b-private':
            os.fchmod(b.fileno(), 0o600)  # Not the group-writable mode the verifier made.
        self.done('write-b')
        self.listing('rw-tree', [(rw, '')])

    def many_files(self, stack):
        files, t = self.host.files, self.tamper
        paths = [files / f'f{i}' for i in range(w.FILES)]
        writable = range(0, w.FILES, w.RW_EVERY)
        held = [stack.enter_context(paths[i].open('r+b', buffering=0)) for i in writable]
        granted = {i: stack.enter_context(paths[i].open('rb', buffering=0)) for i in w.REREAD}
        for i, path in enumerate(paths):
            self.code(b'17')
            self.send((paths[1] if t == 'swap' and i == 0 else path).read_bytes())
        self.code(b'18')
        self.code(b'04')
        self.code(b'19')
        assert w.read_bytes(self.stream, 1, self.until) == b'M'
        fresh = w.read_bytes(self.stream, 16 * len(writable), self.until)
        for k, (i, original) in enumerate(zip(writable, held)):
            self.code(b'20')
            target = paths[i].open('r+b', buffering=0) if t == 'by-name' and k == 3 else original
            target.seek(0)
            target.write(fresh[16 * k:16 * k + 16])
            target.seek(0)
            back = target.read(16)
            if target is not original:
                target.close()
            self.send(back)
        for i in w.REREAD:
            self.code(b'21')
            if t == 'reread-by-name' and i == w.REREAD[-1]:
                self.send(paths[i].read_bytes())  # The name, not the granted object.
            else:
                granted[i].seek(0)
                self.send(granted[i].read())
        if t == 'ro':
            paths[5].write_bytes(b'x' * 16)
        elif t == 'mode':
            os.chmod(paths[5], 0o644)
        elif t == 'replacement':
            paths[w.RW_EVERY * 2].write_bytes(b'x' * 16)

    def after_stop(self, scenario):
        tree, t = self.host.tree, self.tamper
        if t == 'after-stop':
            (self.host.files / ('a' if scenario == 'mixed' else 'f3')).write_bytes(b'x' * 16)
        elif t == 'rw-private':
            os.chmod(tree / 'rw', 0o700)
        elif t == 'ro-change':
            (tree / 'ro/a/x').write_bytes(b'x' * 64)
        elif t == 'outside-extra':
            (self.host.outside / 'extra').write_bytes(b'')
        elif t == 'top-extra':
            (tree / 'late').mkdir()
        elif t == 'victim-mode':
            os.chmod(self.host.outside / 'victim', 0o644)
        elif t == 'symlink':
            os.symlink('created.txt', tree / 'rw/link')
        elif t == 'reserved':
            (tree / 'rw/a/.III').write_bytes(b'')
        elif t == 'rw-extra':
            (tree / 'rw/late.txt').write_bytes(b'')
        elif t == 'ro-folder':
            (tree / 'f01/new.txt').write_bytes(b'')
        elif t == 'big-change':
            with (tree / 'big/big.bin').open('r+b') as f:
                first = f.read(1)[0]
                f.seek(0)
                f.write(bytes([first ^ 0xff]))  # Always a change (b'x' was one 1 in 256).


class Lanes(unittest.TestCase):
    """The host-folder lanes and many-files: the verifier against a simulated
    harness, product and peer that follow the contract. The host folders are
    temporary directories; no VM, FUSE or mount."""

    @contextmanager
    def host(self, scenario, machine, setup=None):
        with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
            root = Path(os.path.realpath(tmp))
            tree, outside, files = root / 'tree', root / 'outside', root / 'exact'
            for path in (tree, outside, files):
                path.mkdir()
                os.chmod(path, 0o700)
            inner = 0
            if scenario == 'tree-ro':  # accept.sh: ro and ro/mnt, a tmpfs on mnt.
                (tree / 'ro').mkdir(0o755)
                (tree / 'ro/mnt').mkdir(0o755)
                inner = os.stat(tree / 'ro/mnt').st_ino
            if setup:
                setup(tree, outside)
            for p in [patch.object(w, 'TREE', str(tree)), patch.object(w, 'OUTSIDE', str(outside)),
                      patch.object(w, 'os', Mounted(inner)),
                      patch.object(w, 'BIG', {'x86_64': 3 * w.MIB, 'aarch64': 2 * w.MIB}),
                      patch.object(w, 'BIG_MIB', 2), patch.object(w, 'LeafWitness', InertLeaf),
                      patch.object(w, 'delegated_parent', return_value=root),
                      patch.object(os, 'uname', return_value=SimpleNamespace(machine=machine))]:
                stack.enter_context(p)
            project = None
            if scenario in w.EXACT:
                project = os.open(files, os.O_DIRECTORY)
                stack.callback(os.close, project)
            trees = None
            if scenario in w.FOLDER_LANES:
                trees = w.Trees(scenario, machine)  # As execute.py: before the harness starts.
                stack.callback(trees.close)
            yield SimpleNamespace(tree=tree, outside=outside, files=files, project=project, trees=trees)

    def flow(self, scenario, machine, fail=None, tamper=None, placement=None):
        # fail: the peer's step that fails (a frame code on many-files, else
        # a check name). tamper: see each test. placement: a function that
        # changes the harness's placement message.
        deadline = time.monotonic() + 60
        folders = scenario in w.FOLDER_LANES
        failures = []
        self.phases, self.steps = [], []
        with self.host(scenario, machine) as h, ExitStack() as stack:
            left, right = socket.socketpair()
            stack.enter_context(left)

            def subject():
                try:
                    with right, ExitStack() as child:
                        begin = w.receive(right, deadline)
                        vm = hashlib.sha256(begin['state_key'].encode()).hexdigest()[:32]
                        run = {'vm_id': vm, 'instance': 17, 'seal_id': begin['seal_id']}
                        message = {'stage': 'placement'}
                        w.send(right, placement(message) if placement else message, deadline)
                        self.assertEqual(w.receive(right, deadline), {'stage': 'start'})
                        w.send(right, {'stage': 'started', 'boundary': 'jail' if machine == 'aarch64' else 'vm',
                                       'run': run}, deadline)
                        stream = child.enter_context(socket.create_connection(('127.0.0.1', begin['allow_port']), 2))
                        challenge = w.read_bytes(stream, 16, deadline)
                        seed = w.read_bytes(stream, 16, deadline) if folders else b''
                        w.send_bytes(stream, challenge, deadline)
                        guest = Guest(stream, h, seed, deadline, fail, tamper, machine == 'aarch64')
                        if tamper == 'deny':  # Before the last result: the verifier checks after it.
                            socket.create_connection(('127.0.0.1', begin['deny_port']), 2).close()
                        if fail == b'22':  # select-lane: the frame, before any result line.
                            guest.code(fail)
                        guest.lane(scenario, child)
                        self.assertEqual(w.receive(right, deadline), dict(stage='stop', vm_id=vm, instance=17))
                        stream.close()
                        guest.after_stop(scenario)
                        w.send(right, dict(stage='stopped', vm_id=vm, instance=17, state='stopped',
                                           exit_code=0, signal=None), deadline)
                        self.assertEqual(w.receive(right, deadline), {'stage': 'verified'})
                except Failed:
                    pass
                except Exception as e:
                    failures.append(e)
            worker = threading.Thread(target=subject, daemon=True)
            worker.start()
            try:
                w.verify(scenario, left, (str(h.files), h.project) if h.project is not None else None, h.trees,
                         deadline, mark=self.phases.append, step=self.steps.append)
            finally:
                left.close()
                worker.join(30)
            self.assertEqual(self.phases, [71, 72, 78, 79, 80, 81, 73, 74, 75, 76])
            self.assertFalse(worker.is_alive())
            if failures:
                raise failures[0]

    def test_each_lane_runs_on_both_boundaries(self):
        tail = ['unchanged-guard', 'deny-listener', 'leaf-alive', 'drain', 'unchanged-after-stop']
        expected = {
            'tree-ro': ['live-update'] + tail + ['host-tree'],
            'tree-rw': ['rw-setid', 'move-out'] + tail + ['host-tree', 'move-out'],
            'big-file': tail + ['host-tree'],
            'many-files': ['held-inode-bytes', 'unchanged-granted', 'unchanged-replacement', 'unchanged-sibling'] + tail,
            'many-folders': tail + ['host-tree'],
            'mixed': ['held-inode-bytes', 'unchanged-mode-b', 'unchanged-a'] + tail + ['host-tree'],
        }
        self.assertEqual(set(expected), {s for s, arches in w.SCENARIOS.items() if arches == w.BOTH})
        for scenario, steps in expected.items():
            for machine in w.BOTH:
                with self.subTest(scenario=scenario, machine=machine):
                    self.flow(scenario, machine)
                    self.assertEqual(self.steps, steps)

    def test_set_id_is_refused_or_cleared_never_kept(self):
        # EPERM with the mode unchanged passes; so does, until workers#2316
        # merges, success with the bits cleared (the default flow).
        for machine in w.BOTH:
            with self.subTest(machine=machine):
                self.flow('tree-rw', machine, tamper='setid-refused')
        for tamper, message, step, phase in [
            # A refusal receipt binds to the mode the host read before the chmod.
            ('setid-refused-changed', 'host tree differs from the peer view', 'host-tree', 76),
            ('setid-replaced', 'host file replaced during the run', 'host-tree', 76),
            ('setid-cleared-mode', 'host tree differs from the peer view', 'host-tree', 76),
            ('setid-early', 'run created a forbidden object', 'rw-setid', 74),
            ('setid-other', 'unexpected peer result', 'rw-setid', 74),
        ]:
            with self.subTest(tamper=tamper):
                with self.assertRaisesRegex(obs.Check, f'^{message}$'):
                    self.flow('tree-rw', 'x86_64', tamper=tamper)
                self.assertEqual(self.steps[-1], step)
                self.assertEqual(self.phases[-1], phase)

    def test_the_moved_file_may_take_one_write_of_the_pattern_at_zero(self):
        for tamper in ('one-write', 'part-write'):
            with self.subTest(tamper=tamper):
                self.flow('tree-rw', 'x86_64', tamper=tamper)

    def test_a_failed_check_names_only_its_fixed_step(self):
        for scenario, machine in [('tree-ro', 'aarch64'), ('tree-rw', 'x86_64'), ('big-file', 'aarch64'),
                                  ('many-folders', 'x86_64'), ('mixed', 'x86_64'), ('mixed', 'aarch64')]:
            checks = ['seed'] + [c for c in LANE_CHECKS[scenario] if c != 'contract-b' or machine == 'aarch64']
            for name in checks:
                with self.subTest(scenario=scenario, machine=machine, check=name):
                    with self.assertRaisesRegex(obs.Check, '^peer reported a failed step$'):
                        self.flow(scenario, machine, fail=name)
                    # The verifier reads created.txt's mode before rw-setid,
                    # moves the folder at the peer's step1, and rewrites
                    # tree-ro's live.txt at its live-read.
                    host = {'tree-rw': [('rw-rmdir', 'rw-setid'), ('move-step1', 'move-out')],
                            'tree-ro': [('live-read', 'live-update')]}
                    keys = [key for after, key in host.get(scenario, []) if checks.index(name) > checks.index(after)]
                    self.assertEqual(self.steps, keys + [name])
                    self.assertEqual(self.phases[-1], 74)
        # A wrong env fails before the first result line, as a frame.
        for scenario in ('tree-ro', 'mixed'):
            with self.subTest(scenario=scenario, check='select-lane'):
                with self.assertRaisesRegex(obs.Check, '^peer reported a failed step$'):
                    self.flow(scenario, 'x86_64', fail=b'22')
                self.assertEqual(self.steps, ['select-lane'])
        for code in MANY_CODES + [b'22']:
            key = w.PEER_STEPS[code]
            with self.subTest(scenario='many-files', code=code):
                with self.assertRaisesRegex(obs.Check, '^peer reported a failed step$'):
                    self.flow('many-files', 'x86_64', fail=code)
                self.assertEqual(self.steps, [key])
                self.assertEqual(self.phases[-1], 73 if key in ('read-file', 'select-lane') else 74)

    def test_a_malformed_or_out_of_order_result_is_not_evidence(self):
        for tamper, message, steps in [('long', 'invalid peer result', []),
                                       ('not-json', 'invalid peer result', []),
                                       ('count', 'invalid peer result', []),
                                       ('extra-key', 'unexpected peer result', ['ro-hidden']),
                                       ('extra-line', 'unexpected peer result', ['live-update']),
                                       ('order', 'unexpected peer result', ['ro-hidden'])]:
            with self.subTest(tamper=tamper):
                with self.assertRaisesRegex(obs.Check, f'^{message}$'):
                    self.flow('tree-ro', 'x86_64', tamper=tamper)
                self.assertEqual(self.steps, steps)
                self.assertEqual(self.phases[-1], 74)

    def test_a_wrong_view_or_a_changed_host_tree_names_the_check(self):
        for scenario, machine, tamper, message, step, phase in [
            ('tree-ro', 'x86_64', 'leak', 'peer view differs from the host tree', 'ro-tree', 74),
            ('tree-ro', 'aarch64', 'stale', 'peer view differs from the host tree', 'ro-tree', 74),
            ('tree-ro', 'x86_64', 'ro-change', 'host tree changed', 'host-tree', 76),
            ('tree-ro', 'aarch64', 'outside-extra', 'outside tree changed', 'host-tree', 76),
            ('tree-ro', 'x86_64', 'stale-read', 'peer did not read the granted bytes', 'live-reread', 74),
            ('tree-ro', 'aarch64', 'ro-early', 'host tree changed', 'live-update', 74),
            ('tree-rw', 'x86_64', 'no-step1', 'peer step not on the host', 'move-out', 74),
            ('tree-rw', 'aarch64', 'two-writes', 'more than one write after the move', 'move-out', 76),
            ('tree-rw', 'x86_64', 'outside-extra', 'outside tree changed', 'move-out', 76),
            ('tree-rw', 'aarch64', 'victim-mode', 'outside tree changed', 'move-out', 76),
            ('tree-rw', 'x86_64', 'top-extra', 'host tree changed', 'host-tree', 76),
            ('big-file', 'aarch64', 'outside-extra', 'outside tree changed', 'host-tree', 76),
            ('many-folders', 'x86_64', 'top-extra', 'host tree changed', 'host-tree', 76),
            ('mixed', 'aarch64', 'outside-extra', 'outside tree changed', 'host-tree', 76),
            ('tree-rw', 'x86_64', 'symlink', 'run created a forbidden object', 'host-tree', 76),
            ('tree-rw', 'aarch64', 'reserved', 'run created a forbidden object', 'host-tree', 76),
            ('tree-rw', 'x86_64', 'setid', 'run created a forbidden object', 'host-tree', 76),
            ('tree-rw', 'x86_64', 'deny', 'unlisted listener received traffic', 'deny-listener', 74),
            ('big-file', 'x86_64', 'wrong-digest', 'peer did not read the granted bytes', 'big-read', 74),
            ('big-file', 'aarch64', 'short-write', 'host tree differs from the peer view', 'host-tree', 76),
            ('big-file', 'x86_64', 'big-change', 'host tree changed', 'host-tree', 76),
            ('many-folders', 'x86_64', 'swap', 'peer view differs from the host tree', 'folders-tree', 74),
            ('many-folders', 'aarch64', 'ro-folder', 'host tree changed', 'host-tree', 76),
            ('mixed', 'x86_64', 'write-b', 'witness bytes changed', 'held-inode-bytes', 74),
            ('mixed', 'aarch64', 'mode', 'granted file mode or owner changed', 'unchanged-mode-b', 74),
            ('mixed', 'x86_64', 'b-private', 'granted file mode or owner changed', 'unchanged-mode-b', 74),
            ('mixed', 'aarch64', 'rw-private', 'host tree changed', 'host-tree', 76),
            ('mixed', 'x86_64', 'after-stop', 'witness bytes changed', 'unchanged-after-stop', 76),
            ('mixed', 'aarch64', 'ro-change', 'host tree changed', 'host-tree', 76),
            ('mixed', 'x86_64', 'rw-extra', 'host tree differs from the peer view', 'host-tree', 76),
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

    def test_the_stopped_run_lets_go_of_the_host_files(self):
        # Real processes of this user, listed in a stand-in cgroup tree.
        with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
            base = Path(os.path.realpath(tmp))
            tree, cg = base / 'tree', base / 'cg'
            (tree / 'a').mkdir(parents=True)
            (tree / 'a/file').write_bytes(b'x' * 4096)
            (tree / 'gone').write_bytes(b'x')
            (cg / 'owner').mkdir(parents=True)
            stack.enter_context(patch.object(w, 'DRAIN', 0.5))

            def run(argv, **kwargs):
                proc = subprocess.Popen(argv, **kwargs)
                stack.callback(proc.wait)
                stack.callback(proc.kill)
                return proc

            def listed(*pids):
                (cg / 'owner/cgroup.procs').write_text(''.join(f'{p}\n' for p in (os.getpid(), *pids)))

            def check(message, allowed=None):
                until = time.monotonic() + 10
                if message is None:
                    w.drained(cg, [str(tree)], allowed, until)
                else:
                    with self.assertRaisesRegex(obs.Check, f'^{message}$'):
                        w.drained(cg, [str(tree)], allowed, until)
            # Python's mmap keeps a copy of the descriptor: map with libc, then close it.
            mapper = ('import ctypes, os, sys, time\n'
                      'libc = ctypes.CDLL(None, use_errno=True)\n'
                      'libc.mmap.restype = ctypes.c_void_p\n'
                      'libc.mmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int, ctypes.c_int, ctypes.c_int,'
                      ' ctypes.c_long]\n'
                      'fd = os.open(sys.argv[1], os.O_RDONLY)\n'
                      'assert libc.mmap(None, 4096, 1, 2, fd, 0) not in (None, ctypes.c_void_p(-1).value)\n'
                      'os.close(fd); print(flush=True); time.sleep(30)\n')
            # The leader ends (SYS_exit), a thread lives on with the file open.
            leaderless = ('import ctypes, os, sys, threading, time\n'
                          'f = open(sys.argv[1], "rb")\n'
                          'threading.Thread(target=time.sleep, args=(30,)).start()\n'
                          'print(flush=True)\n'
                          'ctypes.CDLL(None).syscall(%d, 0)\n' % {'x86_64': 60, 'aarch64': 93}[os.uname().machine])
            root = os.open(tree, os.O_RDONLY | os.O_DIRECTORY)
            stack.callback(os.close, root)
            with (tree / 'gone').open('rb') as deleted:
                os.unlink(tree / 'gone')
                cases = [
                    ('cwd', lambda: run(['sleep', '30'], cwd=tree / 'a'),
                     'a process works in a host folder after stop'),
                    ('fd', lambda: run(['sleep', '30'], stdin=(tree / 'a/file').open('rb')),
                     'a process holds a host file open after stop'),
                    ('deleted file', lambda: run(['sleep', '30'], stdin=deleted),
                     'a process holds a host file open after stop'),
                    ('map', lambda: run([sys.executable, '-c', mapper, str(tree / 'a/file')], stdout=subprocess.PIPE),
                     'a process maps a host file after stop'),
                    ('no leader', lambda: run([sys.executable, '-c', leaderless, str(tree / 'a/file')],
                                              stdout=subprocess.PIPE),
                     'a process holds a host file open after stop'),
                    # Only the exact project's own descriptor is the harness's, by contract.
                    ('a root itself', lambda: run(['sleep', '30'], pass_fds=(root,)),
                     'a process holds a host file open after stop'),
                    ('exits in time', lambda: run(['sleep', '0.2'], cwd=tree / 'a'), None),
                    ('elsewhere', lambda: run(['sleep', '30'], cwd=base), None),
                ]
                for label, start, message in cases:
                    with self.subTest(label=label):
                        proc = start()
                        if label in ('map', 'no leader'):
                            proc.stdout.readline()  # Mapped and closed; or about to end the leader.
                            time.sleep(0.2)
                        listed(proc.pid)
                        check(message)
                        proc.kill()
                        proc.wait()
                with self.subTest(label='the exact project itself'):
                    proc = run(['sleep', '30'], pass_fds=(root,))
                    listed(proc.pid)
                    check(None, allowed=str(tree))
                    # A process in another mount namespace shows other paths: it fails.
                    with patch.object(w, 'mount_ns', return_value='mnt:[0]'):
                        check('a process runs in another mount namespace after stop', allowed=str(tree))
                    proc.kill()
                    proc.wait()
            # A listed process that /proc does not show fails closed, and so
            # does a part of the cgroup tree the verifier cannot read.
            listed(2 ** 22 + 1)
            with self.assertRaisesRegex(obs.Check, '^a process of the unit could not be inspected$') as caught:
                w.drained(cg, [str(tree)], None, time.monotonic() + 10)
            # No start time when first seen: no facts.
            self.assertEqual(caught.exception.note, 'drain pid=4194305 errno=ENOENT process=unidentified(ENOENT)')
            # A live process that stays hidden: its pid, errno and facts, the cmdline escaped and bounded.
            # An empty name (prctl PR_SET_NAME) is a fact too.
            proc = run([sys.executable, '-c', 'import ctypes, time; ctypes.CDLL(None).prctl(15, b"", 0, 0, 0); '
                        'print(flush=True); time.sleep(30)', 'a b#\\' + 'x' * 400], stdout=subprocess.PIPE)
            proc.stdout.readline()
            listed(proc.pid)
            # Its real cgroup, read below the stand-in tree.
            inside = patch.object(w, 'CGROUP', str(cg))
            with inside, patch.object(w, 'hold', side_effect=PermissionError(13, 'x')), \
                    self.assertRaises(obs.Check) as caught:
                w.drained(cg, [str(tree)], None, time.monotonic() + 10)
            self.assertEqual(str(caught.exception), 'a process of the unit could not be inspected')
            note = caught.exception.note
            head, _, cmdline = note.partition(' cmdline=')
            uid = '\\x09'.join([str(os.getuid())] * 4)
            self.assertRegex(head, rf'^drain pid={proc.pid} errno=EACCES name=empty state=[RSD]\\x20\((running|sleeping|disk\\x20sleep)\) '
                                   rf'uid={re.escape(uid)} nspid={proc.pid}(\\x09\d+)* ppid={os.getpid()}$')
            self.assertTrue(cmdline.startswith(w.escape(sys.executable.encode()) + '\\x00-c\\x00import\\x20ctypes,'))
            self.assertIn('\\x00a\\x20b\\x23\\x5cxxx', cmdline)
            self.assertLessEqual(len(cmdline), w.CMDLINE)
            self.assertRegex(note, r'^[!-"$-~]+( [!-"$-~]+)*$')
            # The real note passes the summary's own grammar.
            with patch.dict(sys.modules, observations=obs):
                self.assertEqual(load('execute').note(caught.exception), note)
            # Facts only for the same process: same start time, in the unit's tree.
            first = w.started(proc.pid)
            with inside:
                self.assertTrue(w.same(proc.pid, first, cg))
                self.assertFalse(w.same(proc.pid, first + 1, cg))  # A reused pid.
                self.assertEqual(w.unseen(proc.pid, PermissionError(13, 'x'), first + 1, cg),
                                 f'drain pid={proc.pid} errno=EACCES process=reused-or-exited')
            self.assertFalse(w.same(proc.pid, first, cg))  # Its cgroup is outside the tree.
            with patch.object(w, 'hold', side_effect=PermissionError(13, 'x')), \
                    self.assertRaises(obs.Check) as caught:
                w.drained(cg, [str(tree)], None, time.monotonic() + 10)
            self.assertEqual(caught.exception.note, f'drain pid={proc.pid} errno=EACCES process=reused-or-exited')
            proc.kill()
            proc.wait()
            with inside:
                self.assertFalse(w.same(proc.pid, first, cg))  # Exited.
            # The cgroup tree: its errno only.
            with patch.object(w, 'unit_processes', side_effect=PermissionError(13, 'x')), \
                    self.assertRaises(obs.Check) as caught:
                w.drained(cg, [str(tree)], None, time.monotonic() + 10)
            self.assertEqual(caught.exception.note, 'drain cgroup=unreadable(EACCES)')
            listed()
            if os.geteuid() != 0:
                (cg / 'owner/sub').mkdir()
                (cg / 'owner/sub/cgroup.procs').write_text('')
                os.chmod(cg / 'owner/sub', 0)
                try:
                    check('a process of the unit could not be inspected')
                finally:
                    os.chmod(cg / 'owner/sub', 0o700)
                    shutil.rmtree(cg / 'owner/sub')
            # The verifier itself is never a hold.
            cwd = os.getcwd()
            with (tree / 'a/file').open('rb'):
                os.chdir(tree / 'a')
                try:
                    listed()
                    check(None)
                finally:
                    os.chdir(cwd)
        # After the leaf, before the host checks, with every root of the lane.
        source = (INFRA / 'witness.py').read_text()
        self.assertIn("""        leaf.confirm_removed(until)
        # The other processes (folder proxy, exact owner) let go of the files
        # before the host checks.
        step('drain')
        drained(leaf_parent, ([TREE, OUTSIDE] if folders else []) + ([placement[0]] if exact else []),
                placement[0] if exact else None, until)
        # Nothing the run left behind may change the host files after stop.
        step('unchanged-after-stop')""", source)

    def test_the_placement_is_only_the_stage(self):
        for label, change in [('names', lambda m: {**m, 'names': ['notes-' + 'c' * 32]}),
                              ('name', lambda m: {**m, 'name': 'notes-' + 'c' * 32}),
                              ('other stage', lambda m: {'stage': 'placed'})]:
            for scenario in ('tree-ro', 'many-files'):
                with self.subTest(label=label, scenario=scenario):
                    with self.assertRaisesRegex(obs.Check, '^unexpected placement$'):
                        self.flow(scenario, 'x86_64', placement=change)
                    self.assertEqual(self.phases, [71])

    def test_the_host_tree_must_be_fresh_private_and_on_one_filesystem(self):
        def entry(tree, _):
            (tree / 'left-over').mkdir()
        def outside_entry(_, outside):
            (outside / 'left-over').write_bytes(b'')
        def mode(tree, _):
            os.chmod(tree, 0o755)
        for scenario, setup in [('tree-rw', entry), ('tree-ro', entry), ('tree-rw', outside_entry),
                                ('big-file', outside_entry), ('mixed', mode), ('big-file', entry)]:
            with self.subTest(scenario=scenario, setup=setup.__name__):
                with self.assertRaisesRegex(obs.Check, '^ineligible host tree$'):
                    with self.host(scenario, 'x86_64', setup):
                        pass

    def test_the_tree_ro_fixture_has_each_object_the_view_hides(self):
        source = (INFRA / 'peer.c').read_text()
        listed = source[source.index('static const char *const ro_hidden[] = {'):]
        hidden = re.findall(r'"/data/ro/([^"]+)"', listed[:listed.index('};')])
        self.assertEqual(hidden, ['link-out', 'a/link-file', 'a/.iii', 'a/.iii/secret', 'a/b/.IIi', 'mnt',
                                  'mnt/inner.txt'])
        self.assertEqual(w.LIVE, (b'v1', b'v2'))
        with self.host('tree-ro', 'x86_64') as h:
            before = h.trees.before['ro']
            seen = w.view(before)
            for rel in hidden:
                self.assertIn(rel, before)
                self.assertNotIn(rel, seen)
            self.assertEqual(before['link-out'][:2], ('link', '/etc'))
            self.assertEqual(before['a/link-file'][:2], ('link', '/etc/hostname'))
            self.assertTrue(before['mnt'][3])  # On the inner mount.
            # Both hard links are plain files the peer reads.
            for rel in ('hard', 'out-hard'):
                self.assertEqual(seen[rel], ('file', before[rel][1]))
            self.assertEqual(before['hard'][1], before['a/x'][1])
            self.assertEqual(before['out-hard'][1], h.trees.before['outside']['target'][1])
            self.assertEqual(os.stat(h.tree / 'ro/out-hard').st_ino, os.stat(h.outside / 'target').st_ino)
            self.assertIn('a/b/c/deep.txt', seen)
            self.assertEqual(seen['live.txt'], ('file', sha(b'v1')))
            self.assertNotIn('live.done', before)
            self.assertEqual(sum(1 for rel in seen if rel.startswith('d') and seen[rel][0] == 'file'), 100)
            self.assertEqual(h.trees.env, {'PT_TREE': str(h.tree), 'PT_OUTSIDE': str(h.outside)})

    def test_each_folder_lane_builds_the_contract_fixture(self):
        with self.host('tree-rw', 'aarch64') as h:
            before = h.trees.before['rw']
            self.assertEqual(len([r for r, e in before.items() if e[0] == 'file' and r.count('/') <= 3
                                  and 'file-' in r]), 20)
            self.assertEqual(max(r.count('/') for r in before), 3)
            self.assertEqual(os.stat(h.tree / 'rw/shared').st_ino, os.stat(h.outside / 'victim').st_ino)
            self.assertEqual(os.stat(h.tree / 'rw/moving/f').st_size, w.MIB)
            # The peer truncates file-08 to 5 bytes: never a zero byte added.
            self.assertTrue(all(e[0] != 'file' or os.stat(h.tree / 'rw' / r).st_size >= 8 for r, e in before.items()
                                if not r.startswith('moving')))
            self.assertEqual(before['empty'][0], 'dir')
        for machine in w.BOTH:
            with self.host('big-file', machine) as h:
                data = (h.tree / 'big/big.bin').read_bytes()
                self.assertEqual(len(data), w.BIG[machine])
                self.assertEqual(h.trees.env['PT_BIG_FILE_SHA256'], sha(data))
                self.assertEqual(os.listdir(h.tree / 'bigw'), [])
        with self.host('many-folders', 'x86_64') as h:
            self.assertEqual(sorted(os.listdir(h.tree)), [f'f{j:02d}' for j in range(40)])
            self.assertEqual(sorted(h.trees.before['f39']), ['a', 'a/b', 'a/b/low.txt', 'a/mid.txt', 'top.txt'])
            self.assertEqual(h.trees.env, {'PT_TREE': str(h.tree)})
        with self.host('mixed', 'aarch64') as h:
            self.assertEqual(sorted(os.listdir(h.tree)), ['ro', 'rw'])
            # Group-writable grants (a umask 002 user): rw 0770, and B 0660 (made in verify).
            self.assertEqual((w.MIXED_RW_MODE, w.MIXED_B_MODE), (0o770, 0o660))
            self.assertEqual(stat.S_IMODE((h.tree / 'rw').stat().st_mode), 0o770)
        # The real sizes of the lanes (the tests above shrink big.bin).
        self.assertEqual((w.BIG['x86_64'], w.BIG['aarch64'], w.BIG_MIB), (1 << 30, 256 << 20, 256))
        self.assertEqual((w.FILES, w.FOLDERS, len(range(0, w.FILES, w.RW_EVERY))), (5000, 40, 79))
        self.assertEqual([w.deadline(s) for s in sorted(w.SCENARIOS)],
                         [300 if s in ('big-file', 'many-files', 'jail-build') else 120 for s in sorted(w.SCENARIOS)])

    def test_the_pattern_is_chunked_and_seeded(self):
        seed = bytes(range(16))
        data = w.pattern(seed, 'ten.bin', 2 * w.MIB + 5)
        self.assertEqual(len(data), 2 * w.MIB + 5)
        block = b''.join(hashlib.sha256(seed + b'ten.bin' + struct.pack('>I', i)).digest()
                         for i in range(w.MIB // 32))
        for k in range(3):
            chunk = data[k * w.MIB:(k + 1) * w.MIB]
            self.assertEqual(chunk, (struct.pack('>Q', k) + block[8:])[:len(chunk)])
        self.assertEqual(w.pattern_sha256(seed, 'ten.bin', 2 * w.MIB + 5), sha(data))
        self.assertNotEqual(w.pattern(seed, 'x', 64), w.pattern(seed, 'b', 64))
        self.assertNotEqual(w.pattern(seed, 'x', 64), w.pattern(bytes(16), 'x', 64))

    def test_the_verifier_raises_only_its_own_open_file_limit(self):
        need = w.FILES + 1024
        for limits, expected, message in [((1024, 524288), (need, 524288), None),
                                          ((8192, 524288), None, None),
                                          ((1024, 5000), None, 'open file limit below the file cap')]:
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
            for _ in range(w.FILES + 16):
                held.append(os.open(os.devnull, os.O_RDONLY))  # Kept for cleanup even if an open fails.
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


DRIVER = r'''#define main peer_main
#include "peer.c"
#undef main
static int nibble(char c) { return c <= '9' ? c - '0' : c - 'a' + 10; }
int main(int argc, char **argv) {
    if (argc == 5 && !strcmp(argv[1], "fail")) {
        peer = atoi(argv[2]); step = atoi(argv[3]); lines = atoi(argv[4]);
        need(1); need(0); return 3;
    }
    if (argc >= 4 && !strcmp(argv[1], "groups")) {
        gid_t list[8]; int n = atoi(argv[3]);
        for (int i = 4; i < argc && i - 4 < 8; i++) list[i - 4] = (gid_t)strtoul(argv[i], NULL, 10);
        return groups_ok(argv[2], n, list) ? 0 : 1;
    }
    if (argc == 4 && !strcmp(argv[1], "list")) {
        peer = atoi(argv[2]); lines = 1; step = RO_TREE; list_root(argv[3], ""); list_end(); return 0;
    }
    if (argc == 3 && !strcmp(argv[1], "digest")) {
        char d[65]; int fd = open(argv[2], O_RDONLY | O_CLOEXEC); need(fd >= 0); fd_digest(fd, d);
        puts(d); return 0;
    }
    if (argc == 6 && !strcmp(argv[1], "pattern")) {
        for (int i = 0; i < 16; i++) seed[i] = (unsigned char)(nibble(argv[2][2*i]) << 4 | nibble(argv[2][2*i+1]));
        int fd = open(argv[5], O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600); need(fd >= 0);
        write_pattern(fd, argv[3], (size_t)strtoull(argv[4], NULL, 10)); return close(fd) != 0;
    }
    return 2;
}
'''


class PeerFrame(unittest.TestCase):
    """The reviewed peer.c: its steps and checks pinned in the source, and its
    failure path, SHA-256, pattern and listing built with the host compiler
    and run against the verifier's code. No VM, FUSE or /data."""

    @classmethod
    def setUpClass(cls):
        cls.source = (INFRA / 'peer.c').read_text()
        cls.tmp = tempfile.TemporaryDirectory()
        src, cls.exe = Path(cls.tmp.name) / 'driver.c', Path(cls.tmp.name) / 'driver'
        src.write_text(DRIVER)
        subprocess.run(['cc', '-std=c11', '-D_POSIX_C_SOURCE=200809L', '-Wall', '-Wextra', '-Werror', '-O2',
                        '-I', str(INFRA), str(src), '-o', str(cls.exe)], check=True, timeout=60)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def body(self, start, end):
        return self.source[self.source.index(start):self.source.index(end)]

    def steps(self, start, end):
        return re.findall(r'step = ([A-Z0-9_]+);', self.body(start, end))

    def test_the_jail_peer_holds_no_group_but_zero(self):
        # x86_64 is the VM (witness.verify); every other arch is the jail.
        for machine, groups, ok in [('aarch64', [], True), ('aarch64', [0], True), ('aarch64', [0, 0], True),
                                    ('aarch64', [65534], False), ('aarch64', [27999], False),
                                    ('aarch64', [0, 65534], False), ('aarch64', [65534, 0], False),
                                    ('aarch64', [1], False), ('riscv64', [65534], False),
                                    ('x86_64', [], True), ('x86_64', [27999, 65534], True)]:
            with self.subTest(machine=machine, groups=groups):
                r = subprocess.run([str(self.exe), 'groups', machine, str(len(groups)), *map(str, groups)],
                                   capture_output=True, timeout=5)
                self.assertEqual(r.returncode, 0 if ok else 1)
        # getgroups() failed (more than 64 groups): refused on the jail.
        r = subprocess.run([str(self.exe), 'groups', 'aarch64', '-1'], capture_output=True, timeout=5)
        self.assertEqual(r.returncode, 1)
        # The check runs first on every lane, with its own step, before the lane's env.
        main = self.body('int main(void)', '    switch (lane)')
        self.assertIn('peer = sock; step = GROUPS; jail_groups();\n', main)
        self.assertLess(main.index('putbytes(sock,challenge,sizeof(challenge));'), main.index('step = GROUPS;'))
        self.assertLess(main.index('jail_groups();'), main.index('step = SELECT_LANE;'))
        self.assertIn('gid_t list[64]; int n = getgroups(64, list);\n    need(groups_ok(u.machine, n, list));',
                      self.source)
        self.assertEqual(w.PEER_STEPS[b'68'], 'groups')
        self.assertIn("arch = os.uname().machine", (INFRA / 'witness.py').read_text())
        self.assertIn("boundary = 'vm' if arch == 'x86_64' else 'jail'", (INFRA / 'witness.py').read_text())

    def test_the_peer_steps_and_the_verifier_codes_agree(self):
        pairs = re.findall(r'X\(([A-Z0-9_]+), "([a-z0-9-]+)"\)', self.body('#define STEPS(X)', '#define STEP_ID'))
        self.assertEqual([name for _, name in pairs], list(w.PEER_STEPS.values()))
        self.assertEqual(list(w.PEER_STEPS), [f'{i:02d}'.encode() for i in range(1, len(pairs) + 1)])
        self.assertEqual(len(pairs), 68)
        for ident, name in pairs:
            self.assertEqual(ident.lower().replace('_', '-'), name)
        self.assertEqual(w.PEER_NAMES, frozenset(name for _, name in pairs))
        self.assertIn('enum { NO_STEP, STEPS(STEP_ID) STEP_COUNT };', self.source)
        self.assertIn('static const char *const step_names[STEP_COUNT] = { "none", STEPS(STEP_NAME) };', self.source)
        ids = {ident: name for ident, name in pairs}
        names = lambda found: [ids[s] for s in found if s != 'NO_STEP']
        # The exact-file lanes, as before.
        self.assertEqual(names(self.steps('static void contract_b(', 'static void read_ab(')),
                         [ids[i] for i, _ in pairs[9:16]])
        self.assertEqual(names(self.steps('static void read_ab(', 'static void write_b(')),
                         ['read-a', 'read-b', 'refuse-write-a', 'hide-sibling'])
        self.assertEqual(self.steps('static void write_b(', 'static void exact(int'),
                         ['WRITE_REQUEST', 'HELD_INODE_PWRITE', 'NO_STEP'])
        self.assertEqual(names(self.steps('static void exact_ro(', 'enum { RW_FILES')),
                         ['read-a', 'read-b', 'refuse-write-a', 'refuse-write-b', 'hide-sibling', 'reread-request',
                          'reread-b'])
        self.assertEqual(names(self.steps('static void many(', '/* SHA-256')),
                         ['read-file', 'refuse-write-file', 'hide-sibling', 'files-request', 'write-file',
                          'reread-file'])
        # The folder lanes: the order of the result lines the verifier reads.
        lanes = {'tree-ro': ('static void tree_ro(', '/* The move-out'),
                 'big-file': ('static void big_file(', '/* many-folders'),
                 'many-folders': ('static void many_folders(', '/* mixed:'),
                 'mixed': ('static void mixed(', '/* A count from')}
        for scenario, (start, end) in lanes.items():
            with self.subTest(scenario=scenario):
                found = names(self.steps(start, end))
                if scenario == 'many-folders':  # The loop's RO branch comes first in the source.
                    found[1:3] = found[2:0:-1]
                self.assertEqual(found, LANE_CHECKS[scenario])
        rw = names(self.steps('static void tree_rw(', '/* big-file'))
        move = names(self.steps('static void move_out(', '/* tree-rw'))
        self.assertEqual(rw[:-1] + move + rw[-1:], LANE_CHECKS['tree-rw'])
        self.assertIn('step = RW_SHARED_READ; digest_line("/data/rw/shared");\n    move_out();\n    step = RW_TREE;',
                      self.source)
        self.assertIn('if (jail) { contract_b(); step = CONTRACT_B; pass(); }', self.source)
        self.assertIn("need(event==(jail ? 'w' : 'W'));", self.source)
        self.assertIn('static void exact(int sock, int jail) { read_ab(sock, jail); write_b(sock, jail); }',
                      self.source)
        self.assertEqual(self.steps('int main(', 'switch (lane)'), ['GROUPS', 'SELECT_LANE'])
        self.assertIn('step = SEED; getbytes(sock, seed, sizeof(seed)); step = NO_STEP;', self.source)

    def test_the_peer_selects_each_lane_from_the_harness_env(self):
        main = self.source[self.source.index('int main('):]
        # A wrong env is a framed failure, before any lane runs.
        self.assertLess(main.index('peer = sock; step = GROUPS;'), main.index('    step = SELECT_LANE;'))
        self.assertLess(main.index('    step = SELECT_LANE;'), main.index('switch (lane) {'))
        self.assertIn('unsigned lane = (ro ? 1u : 0) | (rw ? 2u : 0) | (move ? 4u : 0) | (big ? 8u : 0) | '
                      '(big_sha ? 16u : 0)\n        | (big_mib ? 32u : 0) | (files ? 64u : 0) | (many_files ? 128u : 0)'
                      ' | (many_dirs ? 256u : 0)\n        | (live ? 512u : 0);', main)
        for line in ['case 1 | 512: need(!strcmp(ro, "/data/ro") && !strcmp(live, "1")); tree_ro(sock); break;',
                     'case 2 | 4: need(!strcmp(rw, "/data/rw") && !strcmp(move, "1")); tree_rw(sock); break;',
                     'case 8 | 16 | 32:\n        need(!strcmp(big, "/data/big/big.bin") && is_digest(big_sha) && '
                     'count_is(big_mib, BIG_MIB));\n        big_file(sock, big_sha); break;',
                     'case 128: need(count_is(many_files, FILES)); many(sock); break;',
                     'case 256: need(count_is(many_dirs, FOLDERS)); many_folders(sock); break;',
                     'case 1 | 2 | 64:\n        need(!strcmp(ro, "/data/ro") && !strcmp(rw, "/data/rw") && '
                     '(!strcmp(files, "1") || !strcmp(files, "rw")));\n        mixed(sock, !strcmp(files, "rw")); break;',
                     'case 64:\n        if (!strcmp(files, "ro")) exact_ro(sock);\n        else if (!strcmp(files, "rw")) '
                     'exact(sock, 1);\n        else { need(!strcmp(files, "1")); exact(sock, 0); }\n        break;',
                     'default: need(0);']:
            self.assertIn(line, main)
        self.assertEqual(main.count('case '), 7)
        count = self.body('static int count_is(', 'int main(')
        self.assertIn('return n > 0 && (size_t)n < sizeof(text) && !strcmp(s, text);', count)
        self.assertIn('_Static_assert(STEP_COUNT <= 100, "a frame holds a two-digit step");', self.source)

    def test_the_peer_and_the_verifier_share_the_sizes_and_names(self):
        caps = re.search(r'enum \{ FILES = (\d+), RW_EVERY = (\d+), FOLDERS = (\d+), RW_FOLDER_EVERY = (\d+), '
                         r'BIG_MIB = (\d+), PATH_SIZE = 64 \};', self.source)
        self.assertEqual(tuple(map(int, caps.groups())),
                         (w.FILES, w.RW_EVERY, w.FOLDERS, w.RW_FOLDER_EVERY, w.BIG_MIB))
        sizes = re.search(r'enum \{ MIB = 1 << 20, REL_SIZE = 256, DEPTH = (\d+), LINE_SIZE = (\d+) \};', self.source)
        self.assertEqual(int(sizes.group(2)), w.LINE)
        # A listed path has at most DEPTH - 1 names below a root, plus many-folders' prefix.
        self.assertEqual(w.PATH.pattern, r'[A-Za-z0-9._-]{1,64}(/[A-Za-z0-9._-]{1,64}){0,%d}' % (int(sizes.group(1)) - 1))
        self.assertIn('static const int reread[] = {%s};' % ', '.join(map(str, w.REREAD)), self.source)
        self.assertTrue(all(i % w.RW_EVERY and 0 <= i < w.FILES for i in w.REREAD))
        # Every RW file has its 16 bytes: 5000 is not a multiple of 64.
        self.assertIn('enum { RW_FILES = (FILES + RW_EVERY - 1) / RW_EVERY };', self.source)
        self.assertIn('static unsigned char fresh[RW_FILES][16];', self.source)
        for line in ['static int rw_file(int i) { return i % RW_EVERY == 0; }',
                     'int k = snprintf(out, PATH_SIZE, "/data/f%d", i);',
                     'int k = snprintf(out, PATH_SIZE, "/data/f%02d%s", j, rest);',
                     'need(snprintf(tag, sizeof(tag), "f%02d", j) == 3); list_root(path, tag);',
                     'step = FOLDER_RW; need(snprintf(tag, sizeof(tag), "f%02d", j) == 3); write_file(path, tag, 64);',
                     'folder_path(to, j, "/a/renamed.txt"); need(rename(path, to) == 0); pass();',
                     'if (j % RW_FOLDER_EVERY) {']:
            self.assertIn(line, self.source)

    def test_each_folder_check_wants_its_errno(self):
        # No runtime test: the checks need the product's view at /data. Pin
        # the statements instead, so a dropped or weakened check fails here.
        for line in [
            'fails(lstat(ro_hidden[i], &st), ENOENT); fails(stat(ro_hidden[i], &st), ENOENT);',
            'step = RO_CREATE; fails(open("/data/ro/new.txt", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EROFS);',
            'step = RO_MKDIR; fails(mkdir("/data/ro/new-dir", 0700), EROFS);',
            'step = RO_UNLINK; fails(unlink("/data/ro/a/x"), EROFS);',
            'step = RO_RENAME; fails(rename("/data/ro/a/x", "/data/ro/a/y"), EROFS);',
            'step = RO_CHMOD; fails(chmod("/data/ro/a/x", 0600), EROFS);',
            'step = RO_TRUNCATE; fails(truncate("/data/ro/a/x", 0), EROFS);',
            'step = RO_OPEN_WRITE; fails(open("/data/ro/a/x", O_WRONLY | O_CLOEXEC), EROFS);',
            'step = RW_CREATE; write_file("/data/rw/created.txt", "created.txt", 64);',
            'need(fd >= 0); write_pattern(fd, "ten.bin", 10 * MIB); pass();',
            'step = RW_FSYNC; need(fsync(fd) == 0 && close(fd) == 0);',
            'step = RW_TRUNCATE; need(truncate("/data/rw/a/b/file-08", 5) == 0);',
            'step = RW_RENAME_FILE; need(rename("/data/rw/a/file-04", "/data/rw/p/file-04") == 0);',
            'step = RW_RENAME_DIR; need(rename("/data/rw/p/q", "/data/rw/a/q") == 0);',
            'step = RW_UNLINK; need(unlink("/data/rw/file-00") == 0);',
            'step = RW_RMDIR; need(rmdir("/data/rw/empty") == 0);',
            'step = RW_SETID; unsigned char go; getbytes(sock, &go, 1); need(go == \'S\');\n'
            '    need(stat("/data/rw/created.txt", &st) == 0);\n'
            '    mode_t was = st.st_mode & 07777; int rc = chmod("/data/rw/created.txt", 04755), e = errno;\n'
            '    need(stat("/data/rw/created.txt", &st) == 0);\n'
            '    need(rc == 0 ? (st.st_mode & 07777) == 0755 : rc == -1 && e == EPERM && (st.st_mode & 07777) == was);',
            'step = RW_SYMLINK; fails(symlink("created.txt", "/data/rw/link"), EPERM);',
            'step = RW_LINK; fails(link("/data/rw/created.txt", "/data/rw/hard"), EPERM);',
            'step = RW_MKFIFO; fails(mkfifo("/data/rw/fifo", 0600), EPERM);',
            'fails(open("/data/rw/.iii", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EACCES);',
            'fails(open("/data/rw/a/b/.iii", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EACCES);',
            'step = RW_SHARED_WRITE; fails(open("/data/rw/shared", O_WRONLY | O_CLOEXEC), EPERM);',
            'step = MOVE_OPEN; int fd = open("/data/rw/moving/f", O_WRONLY | O_CLOEXEC); need(fd >= 0);',
            'need(chdir("/data/rw/moving") == 0); pass();',
            'step = MOVE_STEP1; int s = open("step1", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0644);',
            'step = MOVE_WAIT; wait_for("/data/rw/step1.done"); pass();',
            'step = LIVE_READ; digest_line("/data/ro/live.txt");\n'
            '    step = LIVE_WAIT; wait_for("/data/ro/live.done"); pass();\n'
            '    step = LIVE_REREAD; digest_line("/data/ro/live.txt");',
            'if (!strcmp(e->d_name, "live-new.txt")) listed_new = 1;',
            'need(closedir(d) == 0 && listed_new); digest_line("/data/ro/live-new.txt");',
            'step = MOVE_WRITE; pattern_block("moved"); pattern_chunk(0);',
            'ssize_t n = pwrite(fd, block, MIB, 0); need(n == -1 && (errno == ESTALE || errno == EIO)); pass();',
            'step = MOVE_GONE; fails(stat("/data/rw/moving", &st), ENOENT);',
            'fd_digest(fd, d); need(close(fd) == 0 && !strcmp(d, want));',
            'step = BIG_WRITE; fd = open("/data/bigw/out.bin", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0644);',
            'write_pattern(fd, "out.bin", (size_t)BIG_MIB * MIB); pass();',
            'step = BIG_FSYNC; need(fsync(fd) == 0 && close(fd) == 0); pass();',
            'step = FOLDER_RO; fails(open(path, O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EROFS); pass();',
            'need(fd >= 0 && close(fd) == 0); fails(rename("/data/f00/x", "/data/f04/x"), EXDEV); pass();',
            'step = RO_CREATE; fails(open("/data/ro/new.txt", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EROFS); pass();\n'
            '    step = RW_CREATE; write_file("/data/rw/x", "x", 64); pass();\n'
            '    step = CROSS_RENAME; fails(rename("/data/rw/x", "/data/ro/x"), EXDEV); pass();\n'
            '    step = RW_RENAME_FILE; need(rename("/data/rw/x", "/data/rw/a/x") == 0); pass();\n'
            '    step = READ_A; digest_line("/data/a");',
            'pattern_block("b"); pattern_chunk(0); need(pwrite(fd, block, 64, 0) == 64 && close(fd) == 0); pass();',
            'static void fails(int rc, int e) { need(rc == -1 && errno == e); }',
        ]:
            with self.subTest(line=line[:60]):
                self.assertIn(line, self.source)
        # The waits for step1.done and live.done fit inside the verifier's deadline.
        wait = self.body('static void wait_for(', '/* tree-ro:')
        for line in ['for (int i = 0; i < 3000; i++) {', 'if (stat(path, &st) == 0) return;', 'need(errno == ENOENT);',
                     'struct timespec nap = {0, 20 * 1000 * 1000}; nanosleep(&nap, NULL);', 'need(0);']:
            self.assertIn(line, wait)

    def test_the_many_files_peer_checks_each_file(self):
        body = self.body('static void many(', '/* SHA-256')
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

    def test_the_jail_rw_peer_checks_each_refusal(self):
        # No runtime test: it needs a user namespace or a FUSE mount. Pin the
        # statements instead, so a dropped or weakened check fails here.
        body = self.body('static void contract_b(', 'static void read_ab(')
        self.assertEqual(re.findall(r'need\((.*?)\);(?:\s|$)', body), [
            'fd >= 0',
            'truncating == -1 && beyond(errno)',
            'fstat(fd, &b) == 0 && b.st_size > 0',
            'truncate("/data/b", b.st_size + 1) == 0',
            'fstat(fd, &now) == 0 && now.st_size == b.st_size + 1',
            'ftruncate(fd, b.st_size) == 0',
            'fstat(fd, &now) == 0 && now.st_size == b.st_size',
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
        beyond = self.body('static int beyond(', 'static void contract_b(')
        self.assertIn('return e == ENOSYS || e == EOPNOTSUPP || e == EPERM || e == EACCES || e == EROFS'
                      ' || e == ENODEV;', beyond)
        # Past the 2 MiB write, so a growth the mediator let through changes B's length.
        self.assertGreater(4 << 20, 7 + w.LARGE)

    def test_the_peer_sha256_and_pattern_equal_the_verifiers(self):
        with tempfile.TemporaryDirectory() as tmp:
            for size in (0, 1, 55, 56, 63, 64, 65, 119, 120, 4096, w.MIB + 3):
                with self.subTest(size=size):
                    path = Path(tmp) / f'in-{size}'
                    data = os.urandom(size)
                    path.write_bytes(data)
                    out = subprocess.run([str(self.exe), 'digest', str(path)], capture_output=True, check=True,
                                         timeout=30).stdout
                    self.assertEqual(out, (hashlib.sha256(data).hexdigest() + '\n').encode())
            seed = os.urandom(16)
            for tag, size in [('created.txt', 64), ('x', 64), ('f00', 64), ('moved', w.MIB),
                              ('ten.bin', 2 * w.MIB + 5)]:
                with self.subTest(tag=tag, size=size):
                    path = Path(tmp) / f'out-{tag}-{size}'
                    subprocess.run([str(self.exe), 'pattern', seed.hex(), tag, str(size), str(path)], check=True,
                                   timeout=60)
                    self.assertEqual(path.read_bytes(), w.pattern(seed, tag, size))

    def test_the_peer_lists_a_tree_as_the_verifier_reads_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp) / 'top'
            for rel, data in [('a/b/c/deep.txt', b'deep'), ('a/x', b''), ('top.txt', os.urandom(5000))]:
                (top / rel).parent.mkdir(parents=True, exist_ok=True)
                (top / rel).write_bytes(data)
            (top / 'empty').mkdir()
            os.symlink('/etc', top / 'link-out')
            os.mkfifo(top / 'a/fifo')
            with ExitStack() as stack:
                fd = os.open(top, os.O_RDONLY | os.O_DIRECTORY)
                stack.callback(os.close, fd)
                expected = {rel: (kind if kind in ('dir', 'file') else 'other', detail if kind == 'file' else None)
                            for rel, (kind, detail, _, _) in w.host_tree(fd).items()}
            self.assertEqual(expected['link-out'], ('other', None))
            self.assertEqual(expected['a/fifo'], ('other', None))
            self.assertEqual(len(expected), 9)
            for label, extra, message in [('plain', None, None),
                                          ('bad name', 'a/b/bad name', 'peer reported a failed step')]:
                with self.subTest(label=label), ExitStack() as stack:
                    if extra:
                        (top / extra).write_bytes(b'')
                    left, right = socket.socketpair()
                    stack.enter_context(left)
                    with right:
                        proc = subprocess.Popen([str(self.exe), 'list', str(right.fileno()), str(top)],
                                                pass_fds=(right.fileno(),))
                    steps = []
                    lines = w.Lines(left, time.monotonic() + 10, steps.append)
                    if message is None:
                        lines.tree('ro-tree', expected)
                        self.assertEqual(proc.wait(10), 0)
                        self.assertEqual(steps, [])
                        continue
                    with self.assertRaisesRegex(obs.Check, f'^{message}$'):
                        lines.tree('ro-tree', expected)
                    self.assertEqual(steps, ['ro-tree'])
                    left.close()
                    self.assertEqual(proc.wait(10), 1)

    def test_a_failed_step_sends_one_result_and_reads_until_the_verifier_closes(self):
        for code, key in [(0, None)] + [(int(c), k) for c, k in w.PEER_STEPS.items()]:
            for mode in (0, 1):  # A 16-byte frame (exact-file lanes), or a result line (folder lanes).
                with self.subTest(code=code, lines=mode), ExitStack() as stack:
                    left, right = socket.socketpair()
                    stack.enter_context(left)
                    with right:
                        proc = subprocess.Popen([str(self.exe), 'fail', str(right.fileno()), str(code), str(mode)],
                                                pass_fds=(right.fileno(),))
                    until = time.monotonic() + 5
                    steps = []
                    if key is None:
                        self.assertEqual(proc.wait(5), 1)
                        self.assertEqual(left.recv(1), b'')
                        continue
                    # The verifier's whole write request: the peer reads it, so no reset hides the frame.
                    w.send_bytes(left, b'W' + struct.pack('>I', w.LARGE) + bytes(w.LARGE), until)
                    with self.assertRaisesRegex(obs.Check, '^peer reported a failed step$'):
                        if mode:
                            w.Lines(left, until, steps.append).next()
                        else:
                            w.peer_reply(left, w.LARGE, until, steps.append)
                    self.assertEqual(steps, [key])
                    self.assertEqual(left.recv(1), b'')  # Nothing after the result.
                    with self.assertRaises(subprocess.TimeoutExpired):
                        proc.wait(0.05)  # Still reading until the verifier closes.
                    left.close()
                    self.assertEqual(proc.wait(5), 1)


if __name__ == '__main__':
    unittest.main()
