"""Inert diagnostics checks. Never run the provisioner, build or systemd."""
import ast
import contextlib
import importlib.util
import io
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

INFRA = Path(__file__).resolve().parents[2] / 'r7-ci'
SPEC = importlib.util.spec_from_file_location('r7_stage_execute', INFRA / 'execute.py')
EXEC = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(EXEC)
OBS_SPEC = importlib.util.spec_from_file_location('observations', INFRA / 'observations.py')
OBS = importlib.util.module_from_spec(OBS_SPEC)
OBS_SPEC.loader.exec_module(OBS)
FAILED = (b'running 1 test\ntest x ... FAILED\n\nfailures:\n\n---- x stdout ----\n::error::from the candidate\n'
          b'R7 reference passed: forged\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; '
          b'5 filtered out; finished in 0.10s\n')


def detail(path, status):
    return subprocess.run(['/bin/bash', '-euc', 'source "$1"; r7_accept_detail "$2" "$3"',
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
                               'r7_unit "$2" isolated_unit "$3"; printf after',
                               'test', str(INFRA / 'diagnostics.sh'), role, str(status)],
                              env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)

    def test_failed_unit_keeps_its_nonzero_status_and_cannot_advance(self):
        for role, code, label in [('peer', 32, 'peer-compile'), ('deps', 35, 'deps-install'),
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
                self.assertEqual(r.stdout.splitlines(), [f'R7 unit start: {role}'])
                self.assertEqual(r.stderr.splitlines(), [f'R7 unit failed: {role}; phase={label}; status={code}'])
        ok = self.unit('build', 0)
        self.assertEqual(ok.returncode, 0)
        self.assertEqual(ok.stdout.splitlines(), ['R7 unit start: build', 'R7 unit completed: build', 'after'])
        self.assertEqual(ok.stderr, '')

    def test_candidate_reports_have_distinct_fixed_failure_labels_only_for_accept(self):
        labels = set()
        for status in range(90, 114):
            with self.subTest(status=status):
                r = self.unit('accept', status)
                self.assertEqual(r.returncode, status)
                self.assertEqual(r.stdout.splitlines(), ['R7 unit start: accept'])
                match = re.fullmatch(r'R7 unit failed: accept; phase=(reported-[a-z-]+); status='
                                     + str(status) + r'\n', r.stderr)
                self.assertIsNotNone(match)
                labels.add(match.group(1))
        self.assertEqual(len(labels), 24)
        self.assertIn('reported-unclassified', labels)
        self.assertIn('phase=unclassified;', self.unit('build', 90).stderr)
        self.assertIn('phase=unclassified;', self.unit('accept', 114).stderr)

    def test_all_inner_stage_codes_used_by_the_wrappers_have_names(self):
        names = (INFRA / 'diagnostics.sh').read_text()
        for role, path in [('build', 'build.sh'), ('accept', 'accept.sh'), ('deps', 'deps.sh')]:
            script = (INFRA / path).read_text()
            self.assertIn('if (( rc != 0 )); then exit "$phase"; fi', script)
            for code in re.findall(r'^\s*phase=(\d+)$', script, re.M):
                prefix = 'peer' if role == 'deps' and code == '32' else role
                self.assertIn(f'{prefix}:{code}) echo ', names)
        driver = (INFRA / 'qualify.sh').read_text()
        self.assertIn('StandardOutput=null -p StandardError=null', driver)
        self.assertNotIn('journalctl', driver)
        self.assertNotIn('set -x', driver)
        for role in ('peer', 'deps', 'build', 'accept'):
            self.assertIn(f'r7_unit {role} systemd-run ', driver)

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
        self.assertIn('r7_unit root-step systemd-run ', (INFRA / 'grant.sh').read_text())
        r = self.unit('root-step', 1)
        self.assertEqual((r.returncode, r.stderr), (1, 'R7 unit failed: root-step; phase=unclassified; status=1\n'))

    def test_verifier_exception_is_redacted_and_never_passes(self):
        for code in range(70, 82):
            with self.subTest(code=code), tempfile.TemporaryFile() as out:
                def fail(*_, mark, facts=None, code=code):
                    if code != 70:
                        mark(code)
                    raise ValueError('do-not-print-this-test-string')
                buf = io.StringIO()
                with patch.object(EXEC, 'main', side_effect=fail), contextlib.redirect_stderr(buf), contextlib.redirect_stdout(buf):
                    self.assertEqual(EXEC.exit_status('exact-files', 'fixture', detail_fd=out.fileno()), code)
                self.assertEqual(buf.getvalue(), '')
                out.seek(0)
                self.assertEqual(out.read().decode(),
                                 f'phase={code} check=exception-valueerror harness=none transcript=absent bytes=0\n')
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
            self.assertEqual(record, f'phase=75 check=wrong-stop-receipt harness=exit:101 transcript=failed '
                                     f'bytes={len(FAILED)}')
            # Only a Check of the base is named by its text; any other error by its class.
            forged = type('Check', (ValueError,), {})
            for error, key in [(forged('::error::x'), 'exception-other'),
                               (ValueError('R7 reference passed: x'), 'exception-valueerror'),
                               (ConnectionResetError('peer at /secret'), 'exception-connectionreseterror'),
                               (RuntimeError('x'), 'exception-other'),
                               (OBS.Check('Early end of evidence!'), 'early-end-of-evidence')]:
                record = EXEC.summary(73, error, facts(-9, b'::error::x\nR7 x\n'), 'x')
                self.assertEqual(record, f'phase=73 check={key} harness=signal:9 transcript=other bytes=16')
            self.assertEqual(EXEC.summary(74, OBS.Check('x'), facts(), 'x').split()[2:],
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
                    self.assertEqual(EXEC.exit_status('live-folder', 'x', detail_fd=out.fileno()), 75)
            r = detail(path, 75)
            self.assertEqual((r.returncode, r.stdout), (0, 'R7 accept detail (diagnostic, not evidence): phase=75 '
                             f'check=wrong-stop-receipt harness=exit:101 transcript=failed bytes={len(FAILED)}\n'))
            self.assertNotIn('forged', r.stdout)
            # The phase must be the unit's status.
            self.assertEqual(detail(path, 74).stdout, 'R7 accept detail: unavailable\n')
            # Nothing on a descriptor that is not a regular file.
            read, write = os.pipe()
            EXEC.write_summary(write, 'phase=75 check=x harness=none transcript=absent bytes=0')
            os.close(write)
            self.assertEqual(os.read(read, 100), b'')
            os.close(read)

    def test_the_controller_knows_exactly_the_keys_the_verifier_can_name(self):
        text = (INFRA / 'diagnostics.sh').read_text()
        listed = text[text.index('r7_accept_checks=(\n') + 18:text.index('\n)\n', text.index('r7_accept_checks=('))].split()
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

    def test_a_forged_or_malformed_record_is_never_printed(self):
        valid = b'phase=75 check=wrong-stop-receipt harness=exit:101 transcript=failed bytes=812\n'
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'accept.detail'
            for raw in [b'::error::x\n', b'R7 reference passed: live-folder on x86_64.\n', valid + b'::error::x\n',
                        valid.replace(b'812', b'8\x0012'), valid.replace(b'wrong', b'Wrong'),
                        valid.replace(b'check=wrong-stop-receipt', b'check=' + b'a' * 65),
                        valid.replace(b'812', b'812 ::warning::x'), valid.replace(b'exit:101', b'exit:101\r'),
                        valid.replace(b'transcript=failed', b'transcript=::error::'), b'', b'x' * 200,
                        valid.replace(b'wrong-stop-receipt', b'reference-passed'), b' ' + valid,
                        valid.replace(b'phase=75', b'phase=075')]:
                with self.subTest(raw=raw):
                    path.write_bytes(raw)
                    r = detail(path, 75)
                    self.assertEqual((r.returncode, r.stdout, r.stderr), (0, 'R7 accept detail: unavailable\n', ''))
            path.write_bytes(valid)
            self.assertIn('check=wrong-stop-receipt', detail(path, 75).stdout)
            link = Path(tmp) / 'link'
            link.symlink_to(path)
            self.assertEqual(detail(link, 75).stdout, 'R7 accept detail: unavailable\n')
            self.assertEqual(detail(Path(tmp) / 'missing', 75).stdout, 'R7 accept detail: unavailable\n')

    def test_only_the_verifier_holds_the_summary_descriptor(self):
        accept = (INFRA / 'accept.sh').read_text()
        opened = accept.index('exec 3>> /infra/accept.detail')
        self.assertLess(accept.index('[[ -f /infra/accept.detail && ! -L /infra/accept.detail && ! -s /infra/accept.detail ]]'),
                        opened)
        self.assertLess(opened, accept.index('exec "${python[@]}" /infra/execute.py'))
        self.assertEqual(EXEC.DETAIL_FD, 3)
        self.assertIn("sys.exit(exit_status(*sys.argv[1:], detail_fd=DETAIL_FD))", runner := (INFRA / 'execute.py').read_text())
        self.assertIn('close_fds=True, pass_fds=fds)', runner)
        self.assertNotIn('DETAIL_FD', runner[runner.index('def main('):runner.index('def slug(')])
        driver = (INFRA / 'qualify.sh').read_text()
        order = ['install -m 0600 -o root -g root /dev/null "$r/infra/accept.detail"',
                 'r7_unit accept systemd-run "${accept_command[@]}" || accept_status=$?',
                 'r7_accept_detail "$r/infra/accept.detail" "$accept_status" >&2', 'exit "$accept_status"',
                 'unit_gone r7-accept', 'rm -- "$r/infra/accept.detail"']
        self.assertEqual([driver.index(s) for s in order], sorted(driver.index(s) for s in order))


if __name__ == '__main__':
    unittest.main()
