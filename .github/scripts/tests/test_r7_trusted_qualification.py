"""Offline contract checks; never execute the provisioning path."""
import ipaddress
import os
from pathlib import Path
import shlex
import subprocess
import unittest

import yaml

ROOT = Path(__file__).resolve().parents[3]
DRIVER = ROOT / '.github/r7-ci/qualify.sh'
WORKFLOW = ROOT / '.github/workflows/_r7-platform-qualification.yml'
CASES = {
    ('x86_64', 'live-folder'): ('Live notas/* (KVM)', 'ubuntu-24.04'),
    ('aarch64', 'live-folder'): ('Live notas/* (jail)', 'ubuntu-24.04-arm'),
    ('x86_64', 'exact-files'): ('Exact files (KVM)', 'ubuntu-24.04'),
}


class PlanTests(unittest.TestCase):
    def plan(self, *args):
        return subprocess.run(['/bin/bash', str(DRIVER), '--plan', *args],
                              env={'PATH': os.defpath}, capture_output=True, text=True,
                              timeout=5)

    def test_exact_selections(self):
        for arch, scenario in CASES:
            with self.subTest(arch=arch, scenario=scenario):
                run = self.plan(arch, scenario)
                self.assertEqual(run.returncode, 0, run.stderr)
                self.assertEqual(run.stdout, 'worker_vm::sealed_start::platform_tests::'
                                 'selected_managed_' + scenario.replace('-', '_') + '\n')

    def test_image_package_sets_are_fixed_and_scenario_specific(self):
        def plan(scenario):
            return subprocess.run(['/bin/bash', str(DRIVER), '--package-plan', scenario],
                                  env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)
        exact, live = plan('exact-files'), plan('live-folder')
        self.assertEqual((exact.returncode, live.returncode), (0, 0))
        common, full = exact.stdout.splitlines(), live.stdout.splitlines()
        self.assertEqual(len(full), len(set(full)))
        self.assertTrue(set(common) < set(full))
        for package in ('musl-tools', 'libnss-resolve', 'python3', 'build-essential'):
            self.assertIn(package, common)
        for package in ('fuse3', 'libfuse3-dev', 'python3-venv'):
            self.assertIn(package, full)
            self.assertNotIn(package, common)
        self.assertNotEqual(plan('unrecognized').returncode, 0)

    def test_transient_build_unit_denies_the_intended_numeric_prefixes(self):
        line, = (line for line in DRIVER.read_text().splitlines() if line.startswith('build=('))
        argv = shlex.split(line.removeprefix('build=(').removesuffix(')'))
        value, = (arg for i, arg in enumerate(argv) if i and argv[i - 1] == '-p'
                  and arg.startswith('IPAddressDeny='))
        networks = [ipaddress.ip_network(word, strict=True)
                    for word in value.removeprefix('IPAddressDeny=').split()]
        # Exact systemd 255 expansion of the two aliases plus the private ranges.
        self.assertCountEqual([str(net) for net in networks], [
            '127.0.0.0/8', '::1/128', '169.254.0.0/16', 'fe80::/64',
            '10.0.0.0/8', '172.16.0.0/12', '192.168.0.0/16', 'fc00::/7',
        ])

    def test_image_dependencies_are_resolved_after_authenticated_minbase(self):
        driver = DRIVER.read_text()
        bootstrap = next(line for line in driver.splitlines() if line.startswith('if ! debootstrap '))
        self.assertIn('--force-check-gpg', bootstrap)
        self.assertIn('--include=ca-certificates ', bootstrap)
        self.assertNotIn('packages', bootstrap)
        phases = ['if ! debootstrap ', 'signed-by=', '/usr/bin/apt-get -o',
                  '/usr/bin/apt-get install -y --no-install-recommends', '/usr/bin/dpkg --audit',
                  'for u in r7deps r7build r7accept']
        positions = [driver.index(p) for p in phases]
        self.assertEqual(positions, sorted(positions))

    def test_invalid_plans(self):
        self.assertTrue(DRIVER.is_file())
        for args in [(), ('x86_64',), ('aarch64', 'exact-files'), ('amd64', 'live-folder'),
                     ('x86_64', 'all'), ('x86_64', 'live-folder', 'extra')]:
            with self.subTest(args=args):
                self.assertNotEqual(self.plan(*args).returncode, 0)


class WorkflowTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.flow = yaml.load(WORKFLOW.read_text(), Loader=yaml.BaseLoader)
        cls.job = cls.flow['jobs']['qualify']
        cls.steps = cls.job['steps']

    def test_only_reusable_fixed_jobs(self):
        self.assertEqual(self.flow['on'], {'workflow_call': ''})
        self.assertEqual(self.flow['permissions'], {'contents': 'read'})
        self.assertNotIn('permissions', self.job)
        self.assertEqual(set(self.flow['jobs']), {'qualify'})
        self.assertEqual(self.job['runs-on'], '${{ matrix.runner }}')
        self.assertEqual(self.job['name'], '${{ matrix.label }}')
        self.assertEqual(self.job['strategy']['fail-fast'], 'false')
        matrix = self.job['strategy']['matrix']
        self.assertEqual(set(matrix), {'include'})
        self.assertCountEqual(matrix['include'], [dict(arch=a, scenario=s, label=l, runner=r)
                              for (a, s), (l, r) in CASES.items()])
        self.assertNotIn('continue-on-error', self.job)
        for step in self.steps:
            self.assertNotIn('continue-on-error', step)

    def test_privileged_driver_never_installs_python_or_executes_candidate_inventory(self):
        infra = DRIVER.parent
        driver = DRIVER.read_text()
        deps = (infra / 'deps.sh').read_text()
        self.assertNotIn('pip install', driver)
        self.assertNotIn('/bin/pip', driver)
        self.assertIn('User=r7deps', driver)
        self.assertIn('--no-build-isolation --no-deps', deps)
        pins = [x for x in (infra / 'python-requirements.txt').read_text().splitlines() if x and not x.startswith('#')]
        self.assertEqual(len(pins), 2)
        for pin in pins:
            self.assertRegex(pin, r'^\w+ @ https://files\.pythonhosted\.org/\S+ --hash=sha256:[0-9a-f]{64}$')
        self.assertIn('unit_gone r7-build', driver)
        self.assertLess(driver.index('unit_gone r7-build'), driver.index('/usr/bin/python3 -IS'))
        self.assertIn('--list --ignored --exact', (infra / 'build.sh').read_text())
        self.assertNotIn("['--list']", (infra / 'execute.py').read_text())

    def test_checkout_and_invocation(self):
        gate, trusted, candidate, invoke = self.steps
        for step, path, role in [(trusted, 'trusted', 'base'), (candidate, 'candidate', 'head')]:
            self.assertRegex(step['uses'], r'^actions/checkout@[0-9a-f]{40}$')
            ref = '${{ github.event.pull_request.' + role + '.sha }}'
            opts = step['with']
            self.assertEqual((opts['repository'], opts['ref'], opts['path'], opts['persist-credentials']),
                             ('iii-hq/workers', ref, path, 'false'))
            self.assertNotIn('token', opts)
            self.assertEqual(invoke['env'][role.upper() + '_SHA'], ref)
            self.assertIn(f'[[ $(git -C "$GITHUB_WORKSPACE/{path}" rev-parse HEAD) == "${role.upper()}_SHA" ]]', invoke['run'])
        self.assertEqual(trusted['with']['sparse-checkout'], '.github/r7-ci')
        self.assertEqual(invoke['env']['ARCH'], '${{ matrix.arch }}')
        self.assertEqual(invoke['env']['SCENARIO'], '${{ matrix.scenario }}')
        command = next(line for line in invoke['run'].replace('\\\n', ' ').splitlines()
                       if line.strip().startswith('sudo '))
        self.assertEqual(shlex.split(command)[-6:], ['/bin/bash', '$GITHUB_WORKSPACE/trusted/.github/r7-ci/qualify.sh',
                         '$ARCH', '$SCENARIO', '$GITHUB_WORKSPACE/candidate', '$HEAD_SHA'])
        self.assertIn('set -euo pipefail', invoke['run'])

    def test_event_guard(self):
        gate = self.steps[0]
        env = dict(EVENT='pull_request', REPOSITORY='iii-hq/workers', BASE_REPOSITORY='iii-hq/workers',
                   HEAD_REPOSITORY='iii-hq/workers', BASE_REF='feat/effects', HEAD_REF='feat/fx-seal-lifecycle',
                   HEAD_SHA='1'*40, BASE_SHA='2'*40, HOST_KIND='github-hosted', EXPECTED_ARCH='x86_64')
        # Refuse to execute anything other than this guard's inert comparisons and uname fixture.
        body = gate['run'].strip().splitlines()
        self.assertEqual(body[0], 'set -euo pipefail')
        for line in body[1:]:
            self.assertRegex(line, r'^\[\[ [\w $="!&~^{}()\[\]./*-]+ \]\]$')
            self.assertNotIn('$(', line.replace('$(uname -s)', '').replace('$(uname -m)', ''))
        fixture = 'uname() { if [[ $1 == -s ]]; then echo Linux; else echo x86_64; fi; };\n'
        for change in [{}, {'EVENT': 'workflow_dispatch'}, {'HEAD_REPOSITORY': 'fork/workers'},
                       {'BASE_REF': 'main'}, {'HEAD_REF': 'other'}, {'HOST_KIND': 'self-hosted'},
                       {'HEAD_SHA': env['BASE_SHA']}, {'BASE_SHA': 'main'}, {'EXPECTED_ARCH': 'aarch64'}]:
            with self.subTest(change=change):
                result = subprocess.run(['/bin/bash', '-c', fixture + gate['run']], env={**env, **change}, timeout=5)
                self.assertEqual(result.returncode == 0, not change)


if __name__ == '__main__':
    unittest.main()
