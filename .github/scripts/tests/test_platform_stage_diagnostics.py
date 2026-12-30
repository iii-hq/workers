"""Inert diagnostics checks. Never run the provisioner, build or systemd."""
import ast
import contextlib
import importlib.util
import io
import os
import re
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

INFRA = Path(__file__).resolve().parents[2] / 'platform-ci'
SPEC = importlib.util.spec_from_file_location('pt_stage_execute', INFRA / 'execute.py')
EXEC = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(EXEC)
OBS_SPEC = importlib.util.spec_from_file_location('observations', INFRA / 'observations.py')
OBS = importlib.util.module_from_spec(OBS_SPEC)
OBS_SPEC.loader.exec_module(OBS)
FAILED = (b'running 1 test\ntest x ... FAILED\n\nfailures:\n\n---- x stdout ----\n::error::from the candidate\n'
          b'Platform reference passed: forged\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; '
          b'5 filtered out; finished in 0.10s\n')


CASE = 'worker_vm::sealed_start::platform_tests::selected_managed_tree_ro'
PANICKED = (b'running 1 test\ntest ' + CASE.encode() + b' ... FAILED\n\nfailures:\n\n---- ' + CASE.encode() + b' stdout ----\n'
            b"thread 'tokio-runtime-worker' (4242) panicked at src/worker_vm.rs:10:5:\nstop receipt: ##[error]x \x1b[31mred\x00\rcr\n"
            b'note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\nfailures:\n    ' + CASE.encode() +
            b'\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.10s\n')


def panic(path):
    return subprocess.run(['/bin/bash', '-euc', 'source "$1"; pt_accept_panic "$2"',
                           'test', str(INFRA / 'diagnostics.sh'), str(path)],
                          env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)


def detail(path, status):
    return subprocess.run(['/bin/bash', '-euc', 'source "$1"; pt_accept_detail "$2" "$3"',
                           'test', str(INFRA / 'diagnostics.sh'), str(path), str(status)],
                          env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)


def facts(returncode=None, output=None, started=True):
    f = EXEC.Facts()
    f.started, f.returncode = started, returncode
    if output is not None:
        f.output.append(output)
    return f


class StageDiagnostics(unittest.TestCase):
    def unit(self, role, status):
        # The mock follows systemd-run --wait's exit-status contract, without
        # connecting to systemd or inheriting candidate stdout/stderr.
        return subprocess.run(['/bin/bash', '-euc',
                               'source "$1"; isolated_unit() { return "$1"; }; '
                               'pt_unit "$2" isolated_unit "$3"; printf after',
                               'test', str(INFRA / 'diagnostics.sh'), role, str(status)],
                              env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)

    def test_failed_unit_keeps_its_nonzero_status_and_cannot_advance(self):
        for role, code, label in [('peer', 32, 'peer-compile'), ('peer', 31, 'peer-identity'),
                                  ('deps', 35, 'unclassified'),
                                  ('build', 45, 'checkout-fetch'), ('build', 49, 'adapter-build'),
                                  ('accept', 74, 'file-effects'), ('accept', 76, 'cleanup-witness'),
                                  ('accept', 1, 'unclassified'), ('peer', 74, 'unclassified'),
                                  ('accept', 72, 'start-command'), ('accept', 78, 'ready-frame-header'),
                                  ('accept', 79, 'ready-frame-body'), ('accept', 80, 'ready-receipt-identity'),
                                  ('accept', 81, 'ready-cgroup-witness'), ('build', 81, 'unclassified'),
                                  ('build', 203, 'unclassified')]:
            with self.subTest(role=role, code=code):
                r = self.unit(role, code)
                self.assertEqual(r.returncode, code)
                self.assertEqual(r.stdout.splitlines(), [f'Platform unit start: {role}'])
                self.assertEqual(r.stderr.splitlines(), [f'Platform unit failed: {role}; phase={label}; status={code}'])
        ok = self.unit('build', 0)
        self.assertEqual(ok.returncode, 0)
        self.assertEqual(ok.stdout.splitlines(), ['Platform unit start: build', 'Platform unit completed: build', 'after'])
        self.assertEqual(ok.stderr, '')

    def test_candidate_reports_have_distinct_fixed_failure_labels_only_for_accept(self):
        labels = set()
        for status in range(90, 114):
            with self.subTest(status=status):
                r = self.unit('accept', status)
                self.assertEqual(r.returncode, status)
                self.assertEqual(r.stdout.splitlines(), ['Platform unit start: accept'])
                match = re.fullmatch(r'Platform unit failed: accept; phase=(reported-[a-z-]+); status='
                                     + str(status) + r'\n', r.stderr)
                self.assertIsNotNone(match)
                labels.add(match.group(1))
        self.assertEqual(len(labels), 24)
        self.assertIn('reported-unclassified', labels)
        self.assertIn('phase=unclassified;', self.unit('build', 90).stderr)
        self.assertIn('phase=unclassified;', self.unit('accept', 114).stderr)

    def test_all_inner_stage_codes_used_by_the_wrappers_have_names(self):
        names = (INFRA / 'diagnostics.sh').read_text()
        # deps.sh runs only in the peer unit.
        for role, path in [('build', 'build.sh'), ('accept', 'accept.sh'), ('peer', 'deps.sh')]:
            script = (INFRA / path).read_text()
            self.assertIn('if (( rc != 0 )); then exit "$phase"; fi', script)
            for code in re.findall(r'^\s*phase=(\d+)$', script, re.M):
                self.assertIn(f'{role}:{code}) echo ', names)
        driver = (INFRA / 'qualify.sh').read_text()
        self.assertIn('StandardOutput=null -p StandardError=null', driver)
        self.assertNotIn('journalctl', driver)
        self.assertNotIn('set -x', driver)
        for role in ('peer', 'build', 'accept'):
            self.assertIn(f'pt_unit {role} systemd-run ', driver)
        self.assertNotIn('pt_unit deps ', driver)
        self.assertNotIn('deps:', names)

    def test_controller_phases_are_fixed_labels_in_grant_order(self):
        driver = (INFRA / 'qualify.sh').read_text()
        stages = [s.strip("'") for s in re.findall(r"^\s*stage=(\S+)$", driver, re.M)]
        for stage in stages:
            self.assertRegex(stage, r'^[a-z]+(-[a-z]+)*$')
        grant = ['tighten', 'host-packages', 'image-bootstrap', 'build', 'build-retirement', 'artifact-import',
                 'snapshot-before', 'controls-before', 'baseline', 'root-step', 'root-step-survivors', 'effects',
                 'effects-control', 'controls-after', 'accept', 'accept-retirement', 'survivors', 'effects-after', 'end']
        self.assertEqual([s for s in stages if s in grant], grant)
        # The root step is a labelled unit like the others; an unknown status is never success.
        self.assertIn('pt_unit root-step systemd-run ', (INFRA / 'grant.sh').read_text())
        r = self.unit('root-step', 1)
        self.assertEqual((r.returncode, r.stderr), (1, 'Platform unit failed: root-step; phase=unclassified; status=1\n'))

    def test_verifier_exception_is_redacted_and_never_passes(self):
        for code in range(70, 82):
            with self.subTest(code=code), tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as lines:
                def fail(*_, mark, facts=None, code=code):
                    if code != 70:
                        mark(code)
                    raise ValueError('do-not-print-this-test-string')
                buf = io.StringIO()
                with patch.object(EXEC, 'main', side_effect=fail), contextlib.redirect_stderr(buf), contextlib.redirect_stdout(buf):
                    self.assertEqual(EXEC.exit_status('exact-files', 'fixture', detail_fd=out.fileno(),
                                                      panic_fd=lines.fileno()), code)
                self.assertEqual(buf.getvalue(), '')
                out.seek(0)
                self.assertEqual(out.read().decode(),
                                 f'phase={code} check=exception-valueerror step=none harness=none transcript=absent bytes=0\n')
                lines.seek(0)
                self.assertEqual(lines.read(), b'')
        with patch.object(EXEC, 'main', side_effect=lambda *_, mark, facts=None: mark(0)):
            self.assertNotEqual(EXEC.exit_status('unused', 'fixture'), 0)

    def test_every_check_reason_is_a_literal_of_the_base(self):
        variable = []
        for name in ('observations.py', 'witness.py', 'execute.py'):
            for node in ast.walk(ast.parse((INFRA / name).read_text())):
                if isinstance(node, ast.Call) and getattr(node.func, 'id', None) in ('require', 'Check'):
                    self.assertEqual(len(node.args), 1 if node.func.id == 'Check' else 2, f'{name}:{node.lineno}')
                    reason = node.args[-1]
                    if not (isinstance(reason, ast.Constant) and isinstance(reason.value, str)):
                        variable.append((name, ast.unparse(node)))
        # require() is the only path to a Check with a variable argument.
        self.assertEqual(variable, [('observations.py', 'Check(reason)')])
        body = (INFRA / 'observations.py').read_text()
        self.assertIn('def require(value, reason):\n    if not value:\n        raise Check(reason)\n', body)

    def test_summary_names_the_check_and_the_harness_but_no_text(self):
        with patch.dict(sys.modules, observations=OBS):
            record = EXEC.summary(75, OBS.Check('wrong stop receipt'), facts(101, FAILED), 'x')
            self.assertEqual(record, f'phase=75 check=wrong-stop-receipt step=none harness=exit:101 transcript=failed '
                                     f'bytes={len(FAILED)}')
            # Only a Check of the base is named by its text; any other error by its class.
            forged = type('Check', (ValueError,), {})
            for error, key in [(forged('::error::x'), 'exception-other'),
                               (ValueError('Platform reference passed: x'), 'exception-valueerror'),
                               (ConnectionResetError('peer at /secret'), 'exception-connectionreseterror'),
                               (RuntimeError('x'), 'exception-other'),
                               (OBS.Check('Early end of evidence!'), 'early-end-of-evidence')]:
                record = EXEC.summary(73, error, facts(-9, b'::error::x\nPlatform x\n'), 'x')
                self.assertEqual(record, f'phase=73 check={key} step=none harness=signal:9 transcript=other bytes=22')
            self.assertEqual(EXEC.summary(74, OBS.Check('x'), facts(), 'x').split()[3:],
                             ['harness=running', 'transcript=absent', 'bytes=0'])
            self.assertIn('harness=none', EXEC.summary(71, OBS.Check('x'), facts(started=False), 'x'))
        self.assertEqual(EXEC.slug('a' * 70 + ' b'), 'a' * 64)

    def test_the_summary_crosses_only_in_the_checked_form(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'accept.detail'
            with open(path, 'wb') as out:
                def fail(*_, mark, facts):
                    mark(75)
                    facts.started, facts.returncode = True, 101
                    facts.output.append(FAILED)
                    raise OBS.Check('wrong stop receipt')
                with patch.dict(sys.modules, observations=OBS), patch.object(EXEC, 'main', side_effect=fail):
                    self.assertEqual(EXEC.exit_status('tree-ro', 'x', detail_fd=out.fileno()), 75)
            r = detail(path, 75)
            self.assertEqual((r.returncode, r.stdout), (0, 'Platform accept detail (diagnostic, not evidence): phase=75 '
                             f'check=wrong-stop-receipt step=none harness=exit:101 transcript=failed bytes={len(FAILED)}\n'))
            self.assertNotIn('forged', r.stdout)
            # The phase must be the unit's status.
            self.assertEqual(detail(path, 74).stdout, 'Platform accept detail: unavailable\n')
            # Nothing on a descriptor that is not a regular file.
            read, write = os.pipe()
            EXEC.write_summary(write, 'phase=75 check=x step=none harness=none transcript=absent bytes=0')
            os.close(write)
            self.assertEqual(os.read(read, 100), b'')
            os.close(read)

    def test_the_drain_note_crosses_only_after_its_record(self):
        note = ('drain pid=4242 errno=EACCES name=sleep state=S\\x20(sleeping) uid=1000\\x091000\\x091000\\x091000 '
                'nspid=4242 ppid=1 cmdline=sleep\\x0030\\x00')
        record = 'phase=76 check=a-process-of-the-unit-could-not-be-inspected step=drain harness=exit:0 transcript=ok bytes=9'
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'accept.detail'
            for error, text, written in [(OBS.Check('a process of the unit could not be inspected'), note, note),
                                         (OBS.Check('a process of the unit could not be inspected'), note + ' #x', None),
                                         (OBS.Check('a process of the unit could not be inspected'), 'pid=1', None),
                                         (OBS.Check('a process of the unit could not be inspected'), note * 3, None),
                                         (OBS.Check('a process of the unit could not be inspected'),
                                          note + ' x=' + 'a' * 800, None),
                                         (ValueError('x'), note, None)]:
                with self.subTest(text=text[:40], error=type(error).__name__):
                    error.note = text
                    with open(path, 'wb') as out:
                        def fail(*_, mark, facts):
                            mark(76)
                            facts.step = 'drain'
                            raise error
                        with patch.dict(sys.modules, observations=OBS), patch.object(EXEC, 'main', side_effect=fail):
                            self.assertEqual(EXEC.exit_status('tree-ro', 'x', detail_fd=out.fileno()), 76)
                    lines = path.read_text().splitlines()
                    self.assertEqual(lines[1:], [written] if written else [])
            # The controller prints the note behind its own prefix, after a valid record only.
            # One line, or a record and a note: printed.
            path.write_text(record + '\n')
            self.assertEqual(detail(path, 76).stdout, f'Platform accept detail (diagnostic, not evidence): {record}\n')
            path.write_text(record + '\n' + note + '\n')
            r = detail(path, 76)
            self.assertEqual((r.returncode, r.stdout, r.stderr),
                             (0, f'Platform accept detail (diagnostic, not evidence): {record}\n'
                                 f'Platform accept note (unit process facts, not evidence): {note}\n', ''))
            for raw in [record + '\n' + note + ' x=##[group]\n', record + '\n' + note + '\nextra\n',
                        record + '\n' + note.replace('drain', 'drained') + '\n', 'x' + record + '\n' + note + '\n',
                        record + '\n' + note + ' x=' + 'a' * 800 + '\n', record + '\n::error::x\n',
                        record + '\n' + note + '\nX', record + '\n\n', record + '\n \n',
                        record.replace('step=drain', 'step=none') + '\n' + note + '\n',
                        record.replace('a-process-of-the-unit-could-not-be-inspected', 'wrong-stop-receipt') + '\n'
                        + note + '\n']:
                with self.subTest(raw=raw[-40:]):
                    path.write_text(raw)
                    self.assertEqual(detail(path, 76).stdout, 'Platform accept detail: unavailable\n')

    def test_the_controller_knows_exactly_the_keys_the_verifier_can_name(self):
        text = (INFRA / 'diagnostics.sh').read_text()
        listed = text[text.index('pt_accept_checks=(\n') + 18:text.index('\n)\n', text.index('pt_accept_checks=('))].split()
        keys = set()
        for name in ('observations.py', 'witness.py', 'execute.py'):
            for node in ast.walk(ast.parse((INFRA / name).read_text())):
                if isinstance(node, ast.Call) and getattr(node.func, 'id', None) in ('require', 'Check'):
                    if isinstance(node.args[-1], ast.Constant):
                        keys.add(EXEC.slug(node.args[-1].value))
        keys |= {'exception-' + n.lower() for n in EXEC.NAMED} | {'exception-other'}
        self.assertEqual(sorted(listed), sorted(keys))
        self.assertEqual(len(listed), len(set(listed)))
        for key in listed:
            self.assertTrue(re.fullmatch(r'[a-z0-9]+(-[a-z0-9]+)*', key) and len(key) <= 64, key)

    def test_the_controller_knows_exactly_the_steps_the_verifier_can_name(self):
        text = (INFRA / 'diagnostics.sh').read_text()
        start = text.index('pt_accept_steps=(\n')
        listed = text[start + 17:text.index('\n)\n', start)].split()
        source = (INFRA / 'witness.py').read_text()
        keys, variable = {'none', 'other'}, []
        for node in ast.walk(ast.parse(source)):
            if isinstance(node, ast.Call) and 'step' in (getattr(node.func, 'id', None), getattr(node.func, 'attr', None)):
                if isinstance(node.args[0], ast.Constant):
                    keys.add(node.args[0].value)
                else:
                    variable.append(ast.unparse(node))
            if isinstance(node, ast.Assign) and getattr(node.targets[0], 'id', None) == 'PEER_STEPS':
                keys |= {v.value for v in node.value.values}
        # Only the peer's frame code or check name is not a literal, and each
        # maps through PEER_STEPS (its codes, or its names) or to other.
        self.assertEqual(variable, ["step(PEER_STEPS.get(head[len(PEER_FAILED):], 'other'))",
                                    "self.step(name if name in PEER_NAMES else 'other')",
                                    "self.step(PEER_STEPS.get(frame[len(PEER_FAILED):], 'other'))"])
        self.assertIn('PEER_NAMES = frozenset(PEER_STEPS.values())', source)
        self.assertEqual(sorted(listed), sorted(keys))
        self.assertEqual(len(listed), len(set(listed)))
        for key in listed:
            self.assertTrue(re.fullmatch(r'[a-z0-9]+(-[a-z0-9]+)*', key) and len(key) <= 32, key)

    def test_a_step_is_printed_only_from_the_list_and_for_its_phase(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'accept.detail'
            with open(path, 'wb') as out:
                def fail(*_, mark, facts):
                    mark(74)
                    facts.step = 'hide-sibling'
                    raise OBS.Check('peer reported a failed step')
                with patch.dict(sys.modules, observations=OBS), patch.object(EXEC, 'main', side_effect=fail):
                    self.assertEqual(EXEC.exit_status('exact-files', 'x', detail_fd=out.fileno()), 74)
            self.assertEqual(detail(path, 74).stdout, 'Platform accept detail (diagnostic, not evidence): phase=74 '
                             'check=peer-reported-a-failed-step step=hide-sibling harness=none transcript=absent bytes=0\n')
            valid = path.read_bytes()
            for raw in [valid.replace(b'hide-sibling', b'hide-secret'), valid.replace(b'step=hide-sibling ', b''),
                        valid.replace(b'hide-sibling', b'Hide-sibling'), valid.replace(b'hide-sibling', b'hide-sibling::x'),
                        valid.replace(b'step=hide-sibling', b'step=')]:
                with self.subTest(raw=raw):
                    path.write_bytes(raw)
                    self.assertEqual(detail(path, 74).stdout, 'Platform accept detail: unavailable\n')
            # The longest allow-listed line still fits the size bound.
            longest = (b'phase=113 check=original-processes-or-sealed-leaf-survived-stop step=unchanged-replacement '
                       b'harness=signal:99 transcript=failed bytes=999999\n')
            path.write_bytes(longest)
            self.assertIn('step=unchanged-replacement', detail(path, 113).stdout)
        # A new phase clears the step: it never names a check of an earlier phase.
        with tempfile.TemporaryFile() as out:
            def later(*_, mark, facts):
                mark(74)
                facts.step = 'leaf-alive'
                mark(75)
                raise OBS.Check('wrong stop receipt')
            with patch.dict(sys.modules, observations=OBS), patch.object(EXEC, 'main', side_effect=later):
                self.assertEqual(EXEC.exit_status('exact-files', 'x', detail_fd=out.fileno()), 75)
            out.seek(0)
            self.assertIn(b' step=none ', out.read())
        # main() hands the verifier the one step callback that sets this field.
        runner = (INFRA / 'execute.py').read_text()
        self.assertIn('verify(scenario, observer, placement, trees, until, mark=mark, step=step)', runner)

    def test_a_forged_or_malformed_record_is_never_printed(self):
        valid = b'phase=75 check=wrong-stop-receipt step=none harness=exit:101 transcript=failed bytes=812\n'
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'accept.detail'
            for raw in [b'::error::x\n', b'Platform reference passed: tree-ro on x86_64.\n', valid + b'::error::x\n',
                        valid.replace(b'812', b'8\x0012'), valid.replace(b'wrong', b'Wrong'),
                        valid.replace(b'check=wrong-stop-receipt', b'check=' + b'a' * 65),
                        valid.replace(b'812', b'812 ::warning::x'), valid.replace(b'exit:101', b'exit:101\r'),
                        valid.replace(b'transcript=failed', b'transcript=::error::'), b'', b'x' * 200,
                        valid.replace(b'wrong-stop-receipt', b'reference-passed'), b' ' + valid,
                        valid.replace(b'phase=75', b'phase=075')]:
                with self.subTest(raw=raw):
                    path.write_bytes(raw)
                    r = detail(path, 75)
                    self.assertEqual((r.returncode, r.stdout, r.stderr), (0, 'Platform accept detail: unavailable\n', ''))
            path.write_bytes(valid)
            self.assertIn('check=wrong-stop-receipt', detail(path, 75).stdout)
            link = Path(tmp) / 'link'
            link.symlink_to(path)
            self.assertEqual(detail(link, 75).stdout, 'Platform accept detail: unavailable\n')
            self.assertEqual(detail(Path(tmp) / 'missing', 75).stdout, 'Platform accept detail: unavailable\n')

    def test_only_the_verifier_holds_the_summary_descriptors(self):
        accept = (INFRA / 'accept.sh').read_text()
        opened = accept.index('exec 3>> /infra/accept.detail 4>> /infra/accept.panic')
        self.assertLess(accept.index('for f in /infra/accept.detail /infra/accept.panic; do\n'
                                     '  [[ -f $f && ! -L $f && ! -s $f ]]\ndone'), opened)
        self.assertLess(opened, accept.index('exec "${python[@]}" /infra/execute.py'))
        self.assertEqual((EXEC.DETAIL_FD, EXEC.PANIC_FD), (3, 4))
        runner = (INFRA / 'execute.py').read_text()
        self.assertIn('sys.exit(exit_status(*sys.argv[1:], detail_fd=DETAIL_FD, panic_fd=PANIC_FD, harden=undumpable))',
                      runner)
        self.assertIn('close_fds=True, pass_fds=fds)', runner)
        for name in ('DETAIL_FD', 'PANIC_FD'):
            self.assertNotIn(name, runner[runner.index('def main('):runner.index('def slug(')])
        driver = (INFRA / 'qualify.sh').read_text()
        order = ['for f in "$r/infra/accept.detail" "$r/infra/accept.panic"; do',
                 'install -m 0600 -o root -g root /dev/null "$f"',
                 'pt_unit accept systemd-run "${accept_command[@]}" || accept_status=$?',
                 'if (( accept_status != 0 )); then',
                 'pt_accept_detail "$r/infra/accept.detail" "$accept_status" >&2',
                 'pt_accept_panic "$r/infra/accept.panic" >&2', 'exit "$accept_status"',
                 'unit_gone pt-accept', 'rm -- "$r/infra/accept.detail" "$r/infra/accept.panic"']
        self.assertEqual([driver.index(s) for s in order], sorted(driver.index(s) for s in order))
        # Printed only inside the failure branch, never on success.
        self.assertEqual(driver.count('pt_accept_panic'), 1)
        self.assertEqual(driver.count('pt_accept_detail'), 1)

    def test_panic_lines_are_the_failing_tests_first_panic_or_error(self):
        self.assertEqual(EXEC.panic_lines(PANICKED, CASE), [
            "thread 'tokio-runtime-worker' (4242) panicked at src/worker_vm.rs:10:5:",
            'stop receipt: \\x23\\x23[error]x \\x1b[31mred\\x00\\rcr'.replace('\\r', '\\x0d')])
        error = PANICKED.replace(b"thread 'tokio-runtime-worker' (4242) panicked at src/worker_vm.rs:10:5:\nstop receipt: ##[error]x "
                                 b'\x1b[31mred\x00\rcr\n', b'Error: start failed\n\nCaused by:\n    jail mount refused\n')
        self.assertEqual(EXEC.panic_lines(error, CASE), ['Error: start failed', 'jail mount refused'])
        # The pre-1.89 header without a thread ID is still accepted.
        legacy = PANICKED.replace(b"'tokio-runtime-worker' (4242) panicked", b"'tokio-runtime-worker' panicked")
        self.assertEqual(EXEC.panic_lines(legacy, CASE)[0], "thread 'tokio-runtime-worker' panicked at src/worker_vm.rs:10:5:")
        # Only the named test's section; nothing when the harness printed none.
        self.assertEqual(EXEC.panic_lines(PANICKED, CASE + 'x'), [])
        self.assertEqual(EXEC.panic_lines(b'running 1 test\n', CASE), [])
        outside = b"thread 'main' panicked at x:\nboom\n" + PANICKED.replace(b'thread', b'not a thread')
        self.assertEqual(EXEC.panic_lines(outside, CASE), [])
        # At most two lines and 300 bytes, all printable ASCII without '#'.
        long = PANICKED.replace(b'stop receipt:', b'\xff' * 200)
        got = EXEC.panic_lines(long, CASE)
        self.assertEqual(len(got), 2)
        self.assertEqual(sum(map(len, got)), EXEC.PANIC_BYTES)
        many = PANICKED.replace(b'stop receipt:', b'one\ntwo\nthree')
        self.assertEqual(len(EXEC.panic_lines(many, CASE)), 2)
        for line in got + EXEC.panic_lines(PANICKED, CASE):
            self.assertTrue(re.fullmatch(r'[ -"$-~]*', line), line)

    def test_a_failed_run_writes_its_panic_lines_and_the_controller_prints_them(self):
        with tempfile.TemporaryDirectory() as tmp:
            out, lines = Path(tmp) / 'accept.detail', Path(tmp) / 'accept.panic'
            with open(out, 'wb') as d, open(lines, 'wb') as p:
                def fail(*_, mark, facts):
                    mark(75)
                    facts.started, facts.returncode = True, 101
                    facts.output.append(PANICKED)
                    raise OBS.Check('wrong stop receipt')
                with patch.dict(sys.modules, observations=OBS), patch.object(EXEC, 'main', side_effect=fail):
                    self.assertEqual(EXEC.exit_status('tree-ro', CASE, detail_fd=d.fileno(), panic_fd=p.fileno()), 75)
            self.assertIn('check=wrong-stop-receipt step=none harness=exit:101 transcript=failed', detail(out, 75).stdout)
            r = panic(lines)
            self.assertEqual((r.returncode, r.stderr), (0, ''))
            self.assertEqual(r.stdout.splitlines(), [
                "Platform accept panic (candidate text, not evidence): thread 'tokio-runtime-worker' (4242) panicked at src/worker_vm.rs:10:5:",
                'Platform accept panic (candidate text, not evidence): stop receipt: \\x23\\x23[error]x \\x1b[31mred\\x00\\x0dcr'])

    def test_the_controller_prints_candidate_text_only_behind_its_prefix(self):
        prefix = 'Platform accept panic (candidate text, not evidence): '
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'accept.panic'
            for raw, want in [
                (b'::error::forged\n', ['::error::forged']),
                (b'  ::warning::x\n', ['  ::warning::x']),
                (b'Platform unit completed: accept\nPlatform reference passed: x\n', ['Platform unit completed: accept', 'Platform reference passed: x']),
                (b'a ##[error]x ##[stop-commands]t\n', ['a \\x23\\x23[error]x \\x23\\x23[stop-commands]t']),
                (b'\x1b[2K\x1b[31mred\x1b[0m\n', ['[2K[31mred[0m']),
                (b'a\x00b\rPlatform unit completed: accept\n', ['abPlatform unit completed: accept']),
                (b'\xe2\x80\xae\tx\n', ['x']),
                (b'one\ntwo\nthree\n', ['one', 'two']),
                (b'\n\n\none\n', ['one']),
                (b'x' * 280 + b'\n' + b'y' * 280 + b'\n', ['x' * 280, 'y' * 20]),
                (b'#' * 400 + b'\n', ['\\x23' * 75]),
                (b'z' * 5000, ['z' * 300]),
                (b'', []), (b'\x00\x1b\n', [])]:
                with self.subTest(raw=raw[:40]):
                    path.write_bytes(raw)
                    r = panic(path)
                    self.assertEqual((r.returncode, r.stderr), (0, ''))
                    self.assertEqual(r.stdout, ''.join(prefix + line + '\n' for line in want))
                    for line in r.stdout.splitlines():
                        self.assertTrue(line.startswith(prefix) and re.fullmatch(r'[ -"$-~]*', line), line)
                    self.assertLessEqual(sum(len(line) - len(prefix) for line in r.stdout.splitlines()), 300)
            link = Path(tmp) / 'link'
            link.symlink_to(path)
            path.write_bytes(b'x\n')
            self.assertEqual(panic(link).stdout, '')
            self.assertEqual(panic(Path(tmp) / 'missing').stdout, '')

    def test_the_verifier_is_not_dumpable_and_its_harness_still_runs(self):
        probe = (
            'import importlib.util, ctypes, os, socket, subprocess, sys\n'
            'spec = importlib.util.spec_from_file_location("x", sys.argv[1])\n'
            'm = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)\n'
            'a, b = socket.socketpair()\n'
            'm.undumpable()\n'
            'print(ctypes.CDLL(None).prctl(3, 0, 0, 0, 0))\n'
            'print(sum(l.startswith("mnt_id:") for l in open(f"/proc/self/fdinfo/{a.fileno()}")))\n'
            'r = subprocess.run(["/bin/sh", "-c", "cat /proc/$PPID/fdinfo/$1 >/dev/null 2>&1; echo $?; '
            'exec python3 -I -c \'import ctypes; print(ctypes.CDLL(None).prctl(3, 0, 0, 0, 0))\'", "sh", str(a.fileno())],\n'
            '                   close_fds=True, capture_output=True, text=True)\n'
            'print(r.stdout, end="")\n')
        r = subprocess.run([sys.executable, '-I', '-c', probe, str(INFRA / 'execute.py')],
                           env={'PATH': os.defpath}, capture_output=True, text=True, timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)
        # Not dumpable; its own fdinfo still readable (witness.mount_id); a
        # same-UID child cannot read it; the child runs, dumpable again.
        self.assertEqual(r.stdout.split(), ['0', '1', '1', '1'])

    def test_hardening_failure_is_a_verifier_setup_failure(self):
        def refuse():
            raise OSError(22, 'PR_SET_DUMPABLE')
        with patch.object(EXEC, 'main') as main, tempfile.TemporaryFile() as out:
            self.assertEqual(EXEC.exit_status('tree-ro', CASE, detail_fd=out.fileno(), harden=refuse), 70)
            main.assert_not_called()
            out.seek(0)
            self.assertEqual(out.read(), b'phase=70 check=exception-oserror step=none harness=none transcript=absent bytes=0\n')

    def test_a_failed_run_ends_the_evidence_stream_and_waits_a_bounded_time(self):
        runner = (INFRA / 'execute.py').read_text()
        body = runner[runner.index('def main('):runner.index('def slug(')]
        self.assertIn("        except Exception:\n            settle(proc, observer)\n            raise\n        finally:\n"
                      "            facts.returncode = proc.poll()  # Before any kill below.\n", body)
        # Deadline 120 s, grace, kill wait 5 s and reader join 2 s stay inside RuntimeMaxSec=180s.
        self.assertLess(120 + EXEC.GRACE + 5 + 2, 170)
        left, right = socket.socketpair()
        with left, right:
            proc = subprocess.Popen(['/bin/sh', '-c', 'exit 101'])
            EXEC.settle(proc, left)
            self.assertEqual((proc.returncode, right.recv(1)), (101, b''))
        with patch.object(EXEC, 'GRACE', 0.2):
            proc = subprocess.Popen(['/bin/sleep', '30'])
            try:
                left, right = socket.socketpair()
                with left, right:
                    EXEC.settle(proc, left)
                self.assertIsNone(proc.poll())
            finally:
                proc.kill()
                proc.wait()

    def test_the_capture_keeps_a_readable_prefix_and_the_same_bytes(self):
        runner = (INFRA / 'execute.py').read_text()
        self.assertIn('pipe.read1(LOG_LIMIT + 1 - len(partial))', runner)
        f = EXEC.Facts()
        f.partial.extend(b'running 1 test\n')
        self.assertEqual(EXEC.transcript(f), b'running 1 test\n')
        f.output.append(PANICKED)
        self.assertEqual(EXEC.transcript(f), PANICKED)


if __name__ == '__main__':
    unittest.main()
