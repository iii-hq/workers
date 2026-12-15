"""Offline contract checks; never execute the provisioning path."""
import ipaddress
import os
import re
import shlex
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]
INFRA = ROOT / '.github/r7-ci'
DRIVER = INFRA / 'qualify.sh'
GRANT = INFRA / 'grant.sh'
WORKFLOW = ROOT / '.github/workflows/_r7-platform-qualification.yml'
CASES = {
    ('x86_64', 'live-folder'): ('Live notas/* (KVM)', 'ubuntu-24.04'),
    ('aarch64', 'live-folder'): ('Live notas/* (jail)', 'ubuntu-24.04-arm'),
    ('x86_64', 'exact-files'): ('Exact files (KVM)', 'ubuntu-24.04'),
}
JAIL_TEXT = '''# Written by `iii-jail install`. Lets the iii sandbox launcher create a
# user namespace and keep its capabilities there.
abi <abi/4.0>,
include <tunables/global>

profile iii-jail /usr/local/libexec/iii/iii-jail flags=(unconfined) {
  userns,

  include if exists <local/iii-jail>
}
'''
VMM_TEXT = '''# Written by `iii-jail install`. Lets the iii sealed VMM helper create the
# VMM's user namespace and keep its capabilities there.
abi <abi/4.0>,
include <tunables/global>

profile iii-sealed-vmm /usr/local/libexec/iii/iii-sealed-vmm flags=(unconfined) {
  userns,

  include if exists <local/iii-sealed-vmm>
}
'''


def grant(script, *args):
    """Run one pure grant.sh function; nothing here touches the host."""
    return subprocess.run(['/bin/bash', '-c', 'set -euo pipefail; source "$1"; shift; ' + script,
                           'test', str(GRANT), *map(str, args)],
                          env={'PATH': os.defpath}, capture_output=True, text=True, timeout=10)


def unit_props(text, start):
    """The -p values of the first systemd-run command after `start`."""
    body = text[text.index(start):]
    body = body[:body.index('\n\n') if '\n\n' in body else len(body)]
    words = shlex.split(body.replace('\\\n', ' ').split('\n  unit_gone')[0])
    return {words[i + 1] for i, w in enumerate(words) if w == '-p'}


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

    def test_privileged_driver_never_installs_python_or_executes_candidate_inventory(self):
        driver = DRIVER.read_text()
        deps = (INFRA / 'deps.sh').read_text()
        self.assertNotIn('pip install', driver)
        self.assertNotIn('/bin/pip', driver)
        self.assertIn('User=r7deps', driver)
        self.assertIn('--no-build-isolation --no-deps', deps)
        pins = [x for x in (INFRA / 'python-requirements.txt').read_text().splitlines() if x and not x.startswith('#')]
        self.assertEqual(len(pins), 2)
        for pin in pins:
            self.assertRegex(pin, r'^\w+ @ https://files\.pythonhosted\.org/\S+ --hash=sha256:[0-9a-f]{64}$')
        self.assertLess(driver.index('unit_gone r7-build'), driver.index('/usr/bin/python3 -IS'))
        self.assertIn('--list --ignored --exact', (INFRA / 'build.sh').read_text())
        self.assertNotIn("['--list']", (INFRA / 'execute.py').read_text())


class WorkflowTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.flow = yaml.load(WORKFLOW.read_text(), Loader=yaml.BaseLoader)
        cls.jobs = cls.flow['jobs']

    def test_two_job_topology_without_permissions_or_status_functions(self):
        self.assertEqual(self.flow['on'], {'workflow_call': ''})
        self.assertEqual(self.flow['permissions'], {})
        self.assertEqual(set(self.jobs), {'reference', 'candidate'})
        self.assertNotIn('needs', self.jobs['reference'])
        self.assertEqual(self.jobs['candidate']['needs'], 'reference')
        for role, job in self.jobs.items():
            with self.subTest(role=role):
                self.assertEqual(job['permissions'], {})
                self.assertEqual(job['name'], role.capitalize() + ': ${{ matrix.label }}')
                self.assertEqual(job['runs-on'], '${{ matrix.runner }}')
                self.assertEqual(job['strategy']['fail-fast'], 'false')
                matrix = job['strategy']['matrix']
                self.assertEqual(set(matrix), {'include'})
                self.assertCountEqual(matrix['include'], [dict(arch=a, scenario=s, label=lb, runner=r)
                                      for (a, s), (lb, r) in CASES.items()])
                for key in ('if', 'continue-on-error', 'outputs', 'secrets', 'environment'):
                    self.assertNotIn(key, job)
                self.assertEqual(len(job['steps']), 2)
                for step in job['steps']:
                    # No action means no post step, no token and no cache or artifact.
                    for key in ('uses', 'if', 'continue-on-error', 'with'):
                        self.assertNotIn(key, step)
        text = WORKFLOW.read_text()
        for word in ('secrets', 'always()', 'cancelled()', 'failure()', 'GITHUB_TOKEN',
                     'github.token', 'actions/', 'upload-artifact', 'cache'):
            self.assertNotIn(word, text)

    def test_anonymous_fetch_and_invocation(self):
        for role, job in self.jobs.items():
            with self.subTest(role=role):
                step = job['steps'][-1]
                run = step['run']
                self.assertTrue(run.startswith('set -euo pipefail\n'))
                self.assertEqual(step['env']['BASE_SHA'], '${{ github.event.pull_request.base.sha }}')
                self.assertEqual(step['env']['HEAD_SHA'], '${{ github.event.pull_request.head.sha }}')
                self.assertEqual(step['env']['ARCH'], '${{ matrix.arch }}')
                self.assertEqual(step['env']['SCENARIO'], '${{ matrix.scenario }}')
                self.assertRegex(run, r'fetch -q --no-tags --depth=1 https://github\.com/iii-hq/workers\.git "\$')
                self.assertIn('checkout -q --detach FETCH_HEAD', run)
                self.assertIn('rev-parse HEAD) == "$', run)
                command = next(line for line in run.replace('\\\n', ' ').splitlines()
                               if line.strip().startswith('sudo '))
                self.assertEqual(shlex.split(command)[-8:], [
                    '/bin/bash', '$GITHUB_WORKSPACE/trusted/.github/r7-ci/qualify.sh', role, '$ARCH',
                    '$SCENARIO', '$GITHUB_WORKSPACE', '$BASE_SHA', '$HEAD_SHA'])
                self.assertLess(run.index('rev-parse'), run.index('sudo '))
        self.assertIn('"trusted:$BASE_SHA" "candidate:$HEAD_SHA"', self.jobs['candidate']['steps'][-1]['run'])
        reference = self.jobs['reference']['steps'][-1]['run']
        self.assertNotIn('HEAD_SHA"\n', reference.split('sudo ')[0])
        self.assertNotIn('candidate', reference)

    def test_event_guard(self):
        env = dict(EVENT='pull_request', REPOSITORY='iii-hq/workers', BASE_REPOSITORY='iii-hq/workers',
                   HEAD_REPOSITORY='iii-hq/workers', BASE_REF='feat/effects', HEAD_REF='feat/fx-seal-lifecycle',
                   HEAD_SHA='1'*40, BASE_SHA='2'*40, HOST_KIND='github-hosted', EXPECTED_ARCH='x86_64')
        fixture = 'uname() { if [[ $1 == -s ]]; then echo Linux; else echo x86_64; fi; };\n'
        for role, job in self.jobs.items():
            gate = job['steps'][0]
            # Refuse to execute anything other than this guard's inert comparisons and uname fixture.
            body = gate['run'].strip().splitlines()
            self.assertEqual(body[0], 'set -euo pipefail')
            for line in body[1:]:
                self.assertRegex(line, r'^\[\[ [\w $="!&~^{}()\[\]./*-]+ \]\]$')
                self.assertNotIn('$(', line.replace('$(uname -s)', '').replace('$(uname -m)', ''))
            for change in [{}, {'EVENT': 'workflow_dispatch'}, {'HEAD_REPOSITORY': 'fork/workers'},
                           {'BASE_REF': 'main'}, {'HEAD_REF': 'other'}, {'HOST_KIND': 'self-hosted'},
                           {'HEAD_SHA': env['BASE_SHA']}, {'BASE_SHA': 'main'}, {'EXPECTED_ARCH': 'aarch64'}]:
                with self.subTest(role=role, change=change):
                    result = subprocess.run(['/bin/bash', '-c', fixture + gate['run']], env={**env, **change}, timeout=5)
                    self.assertEqual(result.returncode == 0, not change)


class ControllerTests(unittest.TestCase):
    """The order and limits of the grant (design §3); text only, nothing runs."""

    def test_controller_order_puts_the_root_step_between_snapshots_and_controls(self):
        driver = DRIVER.read_text()
        ordered = ['source "$base/grant.sh"', 'trap ', 'r7_tighten', 'apt-get update -qq', 'if ! debootstrap ',
                   'r7_unit peer systemd-run', 'unit_gone r7-peer', 'install -m 0555 "$base/deps/ns-reference" "$base/ns-reference"',
                   'r7_unit build systemd-run', 'unit_gone r7-build', '/usr/bin/python3 -IS "$base/transfer.py" "$role"',
                   'r7_snapshot "$base/s0"', 'r7_control NC1 denied', 'r7_control NC2 denied', 'r7_control NC2v denied',
                   'r7_root_step', 'r7_snapshot "$base/s1"', 'r7_effects "$role" "$base/s0" "$base/s1"',
                   'r7_control PC3 granted', 'r7_control NC4 denied', 'r7_control NC5 no-grant',
                   'r7_control PC3v granted', 'r7_control NC2w denied', 'r7_survivor_control',
                   'r7_unit accept systemd-run "${accept_command[@]}"', 'unit_gone r7-accept',
                   'left=$(r7_survivors "${ids[@]}")', '[[ $left == 0 ]]', 'stage=end']
        positions = [driver.index(s) for s in ordered]
        self.assertEqual(positions, sorted(positions))
        self.assertEqual(driver.count('r7_unit accept '), 1)
        self.assertEqual(driver.count('r7_root_step'), 1)
        self.assertIn('set -euo pipefail\nshopt -s inherit_errexit\n', driver)
        # The trap only prints a fixed phase label and the status.
        trap = next(line for line in driver.splitlines() if line.startswith('trap '))
        self.assertEqual(trap, '''trap 'rc=$?; if (( rc != 0 )); then printf "R7 controller failed: phase=%s; '''
                               '''status=%d\\n" "$stage" "$rc" >&2; fi; exit "$rc"' EXIT''')

    def test_nothing_unloads_relaxes_or_retries(self):
        for path in (DRIVER, GRANT):
            text = path.read_text()
            with self.subTest(path=path.name):
                for word in ('apparmor_parser -a', 'apparmor_parser -r', 'apparmor_parser -R', '.remove',
                             'uninstall', 'umount', 'sysctl', 'aa-exec', 'restrict_unprivileged_userns=0',
                             'complain', 'continue-on-error', 'retry', '|| true'):
                    self.assertNotIn(word, text)
                self.assertEqual(re.findall(r'apparmor_parser[^\n]*', text),
                                 [] if path == DRIVER else ['apparmor_parser -S "$base/expected/$name" | sha256sum)'])

    def test_root_step_unit_is_the_product_command_under_fixed_limits(self):
        text = GRANT.read_text()
        props = unit_props(text, 'r7_root_step() {')
        self.assertEqual(props, {
            'NoNewPrivileges=yes', 'CapabilityBoundingSet=CAP_MAC_ADMIN', 'ProtectSystem=strict',
            'ReadWritePaths=/usr/local/libexec /etc/apparmor.d /sys/kernel/security/apparmor',
            'ReadOnlyPaths=/proc/sys /sys/module', 'ProtectHome=yes', 'ProtectProc=invisible',
            'PrivateNetwork=yes', 'PrivateTmp=yes', 'ProtectKernelModules=yes', 'RestrictSUIDSGID=yes',
            'RestrictNamespaces=yes', 'RuntimeMaxSec=60', 'KillMode=control-group', 'TimeoutStopSec=5',
            'StandardOutput=null', 'StandardError=null'})
        body = text[text.index('r7_root_step() {'):]
        self.assertIn('/usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin "$base/adapter/iii-jail" install\n'
                      '  unit_gone r7-root-step\n', body)

    def test_tighten_requires_the_restriction_and_fresh_product_paths(self):
        text = GRANT.read_text()
        body = text[text.index('r7_tighten() {'):text.index('\n}\n', text.index('r7_tighten() {'))]
        for line in ('[[ $value == Y ]]', 'value=$(< /proc/sys/kernel/apparmor_restrict_unprivileged_userns)',
                     '[[ -f $knob ]]', 'printf 1 > "$knob"', '[[ ! -e /usr/local/libexec/iii && ! -L /usr/local/libexec/iii ]]',
                     "if grep -qE '^(iii-jail|iii-sealed-vmm) ' <<< \"$value\"; then return 1; fi"):
            self.assertIn(line, body)
        self.assertIn('knob=/proc/sys/kernel/apparmor_restrict_unprivileged_unconfined', body)

    def test_image_has_no_launcher_and_acceptance_binds_the_installed_files(self):
        driver = DRIVER.read_text()
        transfer = (INFRA / 'transfer.py').read_text()
        self.assertIn("'reference': {'iii-jail': (ADAPTER,)}", transfer)
        self.assertIn("'candidate': {'adapter': (IMAGE, ADAPTER), 'harness': (IMAGE,), 'iii-jail': (ADAPTER,)}", transfer)
        self.assertIn('jail=/usr/local/libexec/iii/iii-jail vmm=/usr/local/libexec/iii/iii-sealed-vmm', driver)
        self.assertIn('accept_props+=(-p "BindReadOnlyPaths=$jail $vmm")', driver)
        self.assertIn('for f in "${mounts[@]}"; do install -m 0444 /dev/null "$f"; done', driver)
        accept = (INFRA / 'accept.sh').read_text()
        self.assertIn('[[ $# == 4 ]]\n', accept)
        self.assertNotIn('reference', accept)
        self.assertNotIn('ns-reference.result', driver)


class GrantEffects(unittest.TestCase):
    def test_profile_texts_are_the_reviewed_constants(self):
        for name, text in (('iii-jail', JAIL_TEXT), ('iii-sealed-vmm', VMM_TEXT)):
            with self.subTest(name=name):
                r = grant('r7_profile_text "$1"', name)
                self.assertEqual((r.returncode, r.stdout, r.stderr), (0, text, ''))
        self.assertNotEqual(grant('r7_profile_text other').returncode, 0)
        self.assertEqual(grant('r7_expected_names reference').stdout, 'iii-jail\n')
        self.assertEqual(grant('r7_expected_names candidate').stdout, 'iii-jail iii-sealed-vmm\n')
        self.assertNotEqual(grant('r7_expected_names other').returncode, 0)
        # The product's own jail text: this base's format string, or the
        # literal that a later product pins in its unit test.
        source = (ROOT / 'sandbox-libkrun/crates/iii-init/src/jail/install.rs').read_text()
        self.assertTrue(JAIL_TEXT in source or 'profile iii-jail {path} flags=(unconfined) {{\\n  userns,\\n\\n'
                        '  include if exists <local/iii-jail>\\n}}\\n' in source)

    def test_expected_s1_adds_exactly_the_reviewed_files_and_profiles(self):
        import hashlib
        launcher, raw = 'a' * 64, ['b' * 64, 'c' * 64]
        with tempfile.TemporaryDirectory() as tmp:
            s0 = Path(tmp) / 's0'
            s0.write_text('profile other enforce ' + 'd' * 64 + '\ntree d 0:0 755 - /etc/apparmor.d -\n'
                          'tree d 0:0 755 - /usr/local/libexec -\nvalue /proc/sys/kernel/x 1\n')
            for role, names in (('reference', ['iii-jail']), ('candidate', ['iii-jail', 'iii-sealed-vmm'])):
                with self.subTest(role=role):
                    r = grant('r7_expected_s1 "$@"', role, s0, launcher, *raw[:len(names)])
                    self.assertEqual(r.returncode, 0, r.stderr)
                    added = sorted(set(r.stdout.splitlines()) - set(s0.read_text().splitlines()))
                    want = ['tree d 0:0 755 - /usr/local/libexec/iii -']
                    for name, sha in zip(names, raw, strict=False):
                        text = JAIL_TEXT if name == 'iii-jail' else VMM_TEXT
                        want += [f'profile {name} unconfined {sha}',
                                 f'tree f 0:0 644 1 /etc/apparmor.d/{name} {hashlib.sha256(text.encode()).hexdigest()}',
                                 f'tree f 0:0 755 1 /usr/local/libexec/iii/{name} {launcher}']
                    self.assertEqual(added, sorted(want))
                    self.assertEqual(r.stdout.splitlines(), sorted(r.stdout.splitlines(), key=lambda s: s.encode()))
                    self.assertTrue(set(s0.read_text().splitlines()) <= set(r.stdout.splitlines()))
            # The hash count must match the role; hashes must be hex digests.
            for args in (('reference', s0, launcher), ('reference', s0, launcher, *raw),
                         ('candidate', s0, launcher, raw[0]), ('reference', s0, 'x' * 64, raw[0]),
                         ('other', s0, launcher, raw[0]), ('reference', s0, launcher, 'B' * 64)):
                with self.subTest(args=args[0::2]):
                    self.assertNotEqual(grant('r7_expected_s1 "$@"', *args).returncode, 0)

    def test_effect_diff_prints_only_fixed_counts(self):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / 'a', Path(tmp) / 'b'
            a.write_text('profile private-name enforce -\nvalue /x 1\ntree f 0:0 644 1 /etc/apparmor.d/p -\n')
            b.write_text('profile private-name complain -\nvalue /x 1\ntree f 0:0 644 1 /etc/apparmor.d/p -\n'
                         'tree f 0:0 644 1 /etc/apparmor.d/local/iii-jail -\n')
            r = grant('r7_effects_diff "$1" "$2"', a, b)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, 'profile=2 value=0 tree=1\n', ''))
            r = grant('r7_effects_diff "$1" "$2"', a, a)
            self.assertEqual(r.stdout, 'profile=0 value=0 tree=0\n')

    def test_survivor_scan_counts_tasks_by_any_uid(self):
        own = grant('r7_survivors "$1"', os.getuid())
        self.assertEqual(own.returncode, 0, own.stderr)
        self.assertGreaterEqual(int(own.stdout), 1)
        unused = grant('r7_survivors 4000000000 3999999999')
        self.assertEqual((unused.returncode, unused.stdout), (0, '0\n'))
        self.assertNotEqual(grant('r7_survivors r7accept').returncode, 0)


if __name__ == '__main__':
    unittest.main()
