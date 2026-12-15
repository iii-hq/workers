"""Inert diagnostics checks. Never run the provisioner, build or systemd."""
import contextlib
import importlib.util
import io
import os
import re
import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch

INFRA = Path(__file__).resolve().parents[2] / 'r7-ci'
SPEC = importlib.util.spec_from_file_location('r7_stage_execute', INFRA / 'execute.py')
EXEC = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(EXEC)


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
            with self.subTest(code=code):
                def fail(*_, mark, code=code):
                    if code != 70:
                        mark(code)
                    raise ValueError('do-not-print-this-test-string')
                buf = io.StringIO()
                with patch.object(EXEC, 'main', side_effect=fail), contextlib.redirect_stderr(buf), contextlib.redirect_stdout(buf):
                    self.assertEqual(EXEC.exit_status('exact-files', 'fixture'), code)
                self.assertEqual(buf.getvalue(), '')
        with patch.object(EXEC, 'main', side_effect=lambda *_, mark: mark(0)):
            self.assertNotEqual(EXEC.exit_status('unused', 'fixture'), 0)


if __name__ == '__main__':
    unittest.main()
