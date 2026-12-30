"""Offline only: never invoke the fixture's entry point, systemd, unshare, mounts or /proc writes."""
import os
import re
import shlex
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

INFRA = Path(__file__).resolve().parents[2] / 'platform-ci'
PHASES = ('namespace-create', 'setgroups-deny', 'uid-map', 'gid-map', 'map-readback', 'maps-complete')
PROFILES = [(70, 'expected'), (80, 'different'), (90, 'unreadable'), (110, 'expected-component'),
            (120, 'bare-unconfined')]


def diagnostics(script, *args):
    return subprocess.run(['/bin/bash', '-euc', 'source "$1"; shift; ' + script, 'test',
                           str(INFRA / 'diagnostics.sh'), *map(str, args)],
                          env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)


class ControlVerdicts(unittest.TestCase):
    def verdict(self, expect, code, proof):
        return diagnostics('pt_control_verdict "$@"', 'NC1', expect, code, proof)

    def test_verdict_needs_a_matching_record_and_the_expected_outcome(self):
        with tempfile.TemporaryDirectory() as tmp:
            proof = Path(tmp) / 'record'
            for base, profile in PROFILES:
                for stage, phase in enumerate(PHASES):
                    code = base + stage
                    proof.write_bytes(f'PTN1:{code}'.encode('ascii'))
                    for expect in ('denied', 'granted', 'no-grant'):
                        with self.subTest(code=code, expect=expect):
                            r = self.verdict(expect, code, proof)
                            passed = {'denied': base == 70 and stage <= 1,
                                      'granted': base == 70 and stage == 5,
                                      'no-grant': stage <= 1}[expect]
                            self.assertEqual(r.returncode == 0, passed)
                            self.assertEqual(r.stdout, f'Platform control NC1: profile={profile}; phase={phase}; '
                                             f'record=match; expected={expect}; passed={str(passed).lower()}\n')
                            self.assertFalse(r.stderr)
            for code, phase in ((56, 'change-onexec'), (57, 'change-exec')):
                proof.write_bytes(f'PTN1:{code}'.encode())
                r = self.verdict('no-grant', code, proof)
                self.assertEqual(r.returncode, 0)
                self.assertIn(f'profile=change-refused; phase={phase}; record=match', r.stdout)
                for expect in ('denied', 'granted'):
                    self.assertNotEqual(self.verdict(expect, code, proof).returncode, 0)

    def test_missing_or_altered_record_never_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            proof = Path(tmp) / 'record'
            for value in [None, b'', b'PTN1:74', b'PTN1:75\n', b'PTN1:75\0private-data']:
                proof.unlink(missing_ok=True)
                if value is not None:
                    proof.write_bytes(value)
                with self.subTest(value=value):
                    r = self.verdict('granted', 75, proof)
                    self.assertNotEqual(r.returncode, 0)
                    self.assertEqual(r.stdout, 'Platform control NC1: profile=expected; phase=maps-complete; '
                                     'record=mismatch; expected=granted; passed=false\n')
            link = Path(tmp) / 'link'
            proof.write_bytes(b'PTN1:75')
            link.symlink_to(proof)
            self.assertNotEqual(self.verdict('granted', 75, link).returncode, 0)
            for code, phase in [(0, 'unclassified'), (51, 'identity-or-invocation'), (52, 'fixture-exec'),
                                (55, 'result-record'), (76, 'unclassified'), (100, 'unclassified'), (203, 'unclassified')]:
                proof.write_bytes(f'PTN1:{code}'.encode())
                for expect in ('denied', 'granted', 'no-grant'):
                    with self.subTest(code=code, expect=expect):
                        r = self.verdict(expect, code, proof)
                        self.assertNotEqual(r.returncode, 0)
                        self.assertIn(f'profile=unknown; phase={phase}; record=mismatch', r.stdout)

    def test_launcher_probe_reads_only_a_fixed_prefix(self):
        with tempfile.TemporaryDirectory() as tmp:
            err = Path(tmp) / 'err'
            cases = [(b'iii-jail: write /proc/self/setgroups: Operation not permitted (os error 1)\n', 111,
                      'refused', 'refused-at-setgroups', True),
                     (b'iii-jail: write /proc/self/setgroups: private\n', 0, 'refused', 'works', False),
                     (b'iii-jail: unshare(user, mount, net, pid, ipc, uts): EPERM\n', 111, 'refused',
                      'refused-at-unshare', True),
                     (b'iii-jail: mount proc in a new PID namespace: private\n', 111, 'refused', 'other', False),
                     (b'first\niii-jail: write /proc/self/setgroups: x\n', 1, 'refused', 'other', False),
                     (b'', 0, 'works', 'works', True), (b'', 1, 'works', 'other', False),
                     (None, 1, 'refused', 'other', False)]
            for data, status, expect, seen, ok in cases:
                err.unlink(missing_ok=True)
                if data is not None:
                    err.write_bytes(data)
                with self.subTest(data=data, status=status):
                    r = diagnostics('pt_probe_verdict "$@"', 'NC7a', expect, status, err)
                    self.assertEqual(r.returncode == 0, ok)
                    self.assertEqual(r.stdout, f'Platform control NC7a: launcher={seen}; expected={expect}; '
                                     f'passed={str(ok).lower()}\n')
                    self.assertNotIn('private', r.stdout + r.stderr)

    def test_controls_run_trusted_bytes_and_retire_before_the_verdict(self):
        grant = (INFRA / 'grant.sh').read_text()
        body = grant[grant.index('pt_control() {'):grant.index('\n}\n', grant.index('pt_control() {'))]
        ordered = ['[[ ! -e $proof && ! -L $proof ]]', 'install -o ptaccept -g ptaccept -m 0200 /dev/null "$proof"',
                   'bind=(-p "BindReadOnlyPaths=$base/ns-reference:$at")',
                   'systemd-run "${control_props[@]}" "${bind[@]}" "$at" "$mode" "$flags" "$label" || status=$?',
                   'unit_gone pt-control', 'pt_control_verdict "$id" "$expect" "$status" "$proof"', 'rm -- "$proof"']
        positions = [body.index(s) for s in ordered]
        self.assertEqual(positions, sorted(positions))
        driver = (INFRA / 'qualify.sh').read_text()
        self.assertIn('control_props=("${common[@]}" --unit=pt-control -p PrivateNetwork=yes -p RuntimeMaxSec=30s '
                      '-p User=ptaccept -p Group=ptaccept -p NoNewPrivileges=yes -p CapabilityBoundingSet= '
                      '"${device_props[@]}")', driver)
        self.assertIn('install -m 0555 "$base/deps/ns-reference" "$r$neutral"', driver)
        # F is built by ptdeps before any candidate build and copied before import.
        self.assertLess(driver.index('install -m 0555 "$base/deps/ns-reference" "$base/ns-reference"'),
                        driver.index('pt_unit build systemd-run'))
        self.assertIn('/usr/bin/musl-gcc -std=c11 -Wall -Wextra -Werror -O2 -static /infra/ns-reference.c',
                      (INFRA / 'deps.sh').read_text())

    @unittest.skipUnless(sys.platform.startswith('linux'), 'Linux reference ABI')
    def test_native_measure_stops_at_the_first_failed_operation(self):
        # Compile the real translation unit, but never call its entry point. All
        # three functions passed to measure are stubs: no namespace or proc IO.
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / 'offline'
            src = Path(tmp) / 'offline.c'
            src.write_text(r'''
#define main never_run_reference
#include "ns-reference.c"
#undef main
#include <assert.h>
static int calls, fail, want;
static int create(int flags) {
    assert(!calls && flags == want);
    return calls++ == fail ? -1 : 0;
}
static int store(const char *path, const char *data) {
    const char *names[] = {"/proc/self/setgroups", "/proc/self/uid_map", "/proc/self/gid_map"};
    const char *values[] = {"deny", "0 17001 1", "0 18001 1"};
    assert(calls >= 1 && calls <= 3);
    assert(!strcmp(path,names[calls-1]) && !strcmp(data,values[calls-1]));
    return calls++ != fail;
}
static int verify(unsigned long uid, unsigned long gid) {
    assert(calls == 4 && uid == 17001 && gid == 18001);
    return calls++ != fail;
}
static void labels(const char *p) {
    char a[64], b[64], c[64], d[64], e[64];
    snprintf(a, sizeof a, "%s", p);
    snprintf(b, sizeof b, "%s (unconfined)\n", p);
    snprintf(c, sizeof c, ":test:%s (unconfined)", p);
    snprintf(d, sizeof d, "other//&%s", p);
    snprintf(e, sizeof e, "%s-sibling", p);
    assert(classify_profile(a, p) == 70 && classify_profile(b, p) == 70);
    assert(classify_profile(c, p) == 110 && classify_profile(d, p) == 110);
    assert(classify_profile(e, p) == 80);
}
int main(void) {
    labels("iii-jail");
    labels("iii-sealed-vmm");
    char bare[] = "unconfined", nl[] = "unconfined\n", stacked[] = "iii-jail//&unconfined (mixed)";
    assert(classify_profile(bare, "unconfined") == 70);
    assert(classify_profile(nl, "iii-jail") == 120);
    assert(classify_profile(stacked, "iii-jail") == 110);
    assert(flags_of("jail") == (CLONE_NEWUSER|CLONE_NEWNS|CLONE_NEWNET|CLONE_NEWPID|CLONE_NEWIPC|CLONE_NEWUTS));
    assert(flags_of("vmm") == (CLONE_NEWUSER|CLONE_NEWNS|CLONE_NEWNET|CLONE_NEWIPC|CLONE_NEWUTS|CLONE_NEWCGROUP));
    assert(!flags_of("all") && !flags_of(""));
    assert(label_ok("unconfined") && label_ok("iii-sealed-vmm"));
    assert(!label_ok("") && !label_ok("a b") && !label_ok("x//&y") && !label_ok("Upper"));
    assert(!label_ok("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    for (int set = 0; set < 2; ++set) {
        want = set ? flags_of("vmm") : flags_of("jail");
        for (fail = 0; fail <= 5; ++fail) {
            calls = 0; assert(measure(17001, 18001, want, create, store, verify) == fail);
            assert(calls == (fail < 5 ? fail + 1 : 5));
        }
    }
    return 0;
}
''')
            subprocess.run(['cc', '-std=c11', '-Wall', '-Wextra', '-Werror', '-O2', '-I', str(INFRA),
                            str(src), '-o', str(exe)], check=True, timeout=30)
            subprocess.run([str(exe)], check=True, timeout=5)

    def test_fixture_writes_only_one_fixed_record_and_execs_only_itself(self):
        source = (INFRA / 'ns-reference.c').read_text()
        self.assertEqual(source.count('execve('), 1)
        self.assertIn('finish(proof, CHANGE_EXEC_REFUSED)', source)
        self.assertIn('execve(NEUTRAL, next, empty);', source)
        self.assertIn('#define NEUTRAL "/infra/ns-reference"', source)
        self.assertIn('#define RESULT "/infra/control.result"', source)
        self.assertIn('#define UNIT "0::/system.slice/pt-control.service\\n"', source)
        self.assertIn('prctl(PR_GET_NO_NEW_PRIVS, 0L, 0L, 0L, 0L) == 1', source)
        # The record is opened before unshare, so it never depends on the new namespaces.
        main = source[source.index('int main('):]
        self.assertLess(main.index('int proof = open_result(RESULT);\n    if (proof < 0) return 55;'),
                        main.index('measure(getuid()'))


# systemd settings that make context_has_seccomp() true (src/core/exec-invoke.c, v255).
SECCOMP_SETTINGS = ('LockPersonality', 'MemoryDenyWriteExecute', 'PrivateDevices', 'ProtectClock', 'ProtectHostname',
                    'ProtectKernelTunables', 'ProtectKernelModules', 'ProtectKernelLogs', 'RestrictAddressFamilies',
                    'RestrictNamespaces', 'RestrictRealtime', 'RestrictSUIDSGID', 'SystemCallArchitectures',
                    'SystemCallFilter', 'SystemCallLog')
CAP_SETPCAP, CAP_SYS_ADMIN = 8, 21


def unit_settings(words):
    """The -p settings of a systemd-run argument list; a later value replaces an earlier one."""
    return dict(words[i + 1].split('=', 1) for i, w in enumerate(words) if w == '-p')


def inheritable_at_exec(settings):
    """CapInh of a non-root User= service at exec, as systemd 255 sets it.

    With User= and any seccomp setting, exec-invoke.c keeps CAP_SYS_ADMIN and
    CAP_SETPCAP across the UID change with keep_capability(), which sets the
    inheritable, permitted and effective bits. After the filter it drops each
    one only if the bounding set lacks it. Exec as a non-root user clears
    permitted and effective; inheritable stays.
    """
    if settings.get('User', 'root') in ('root', '0'):
        return 0
    if not any(settings.get(name, 'no') not in ('no', 'false', '') for name in SECCOMP_SETTINGS):
        return 0
    if 'SystemCallFilter' in settings:
        raise AssertionError('model covers only units without SystemCallFilter=')
    bset = settings.get('CapabilityBoundingSet')
    kept = {CAP_SYS_ADMIN, CAP_SETPCAP}
    if bset is not None:
        names = {'CAP_SYS_ADMIN': CAP_SYS_ADMIN, 'CAP_SETPCAP': CAP_SETPCAP}
        listed = {names[n] for n in bset.lstrip('~').split() if n in names}
        kept = kept - listed if bset.startswith('~') else kept & listed
    return sum(1 << cap for cap in kept)


@unittest.skipUnless(sys.platform.startswith('linux'), 'Linux reference ABI')
class ControlCapabilities(unittest.TestCase):
    """NC1 failed with 51 (identity-or-invocation) on every leg of run 49568135579."""

    def control_words(self):
        driver = (INFRA / 'qualify.sh').read_text()
        common = re.search(r'^common=\((.*)\)$', driver, re.M).group(1)
        props = re.search(r'^control_props=\((.*)\)$', driver, re.M).group(1)
        words = shlex.split(props.replace('"${common[@]}"', common))
        self.assertEqual(words[-1], '${device_props[@]}')
        return words[:-1]

    def fixture_caps(self, inheritable):
        """F's own check (no_caps) on a status with this CapInh and nothing else."""
        status = (f'Name:\tns-reference\nCapInh:\t{inheritable:016x}\nCapPrm:\t{0:016x}\n'
                  f'CapEff:\t{0:016x}\nCapBnd:\t000001ffffffffff\nCapAmb:\t{0:016x}\n')
        with tempfile.TemporaryDirectory() as tmp:
            exe, src = Path(tmp) / 'caps', Path(tmp) / 'caps.c'
            src.write_text(r'''
#define main never_run_reference
#include "ns-reference.c"
#undef main
int main(int argc, char **argv) {
    (void)argc;
    printf("%d\n", no_caps("\nCapEff:", argv[1]) && no_caps("\nCapPrm:", argv[1])
                     && no_caps("\nCapInh:", argv[1]) && no_caps("\nCapAmb:", argv[1]));
    return 0;
}
''')
            subprocess.run(['cc', '-std=c11', '-Wall', '-Wextra', '-Werror', '-O2', '-I', str(INFRA),
                            str(src), '-o', str(exe)], check=True, timeout=30)
            return subprocess.run([str(exe), status], check=True, capture_output=True, text=True,
                                  timeout=5).stdout == '1\n'

    def test_the_merged_control_unit_left_sys_admin_and_setpcap_inheritable(self):
        # The control unit of 90df1eea: User=, seccomp settings, default bounding set.
        settings = unit_settings(self.control_words())
        del settings['CapabilityBoundingSet']
        inheritable = inheritable_at_exec(settings)
        self.assertEqual(inheritable, 0x200100)
        self.assertFalse(self.fixture_caps(inheritable))

    def test_the_control_unit_execs_the_fixture_with_no_capability(self):
        settings = unit_settings(self.control_words())
        self.assertEqual(settings['User'], 'ptaccept')
        self.assertEqual(settings['CapabilityBoundingSet'], '')
        self.assertEqual(inheritable_at_exec(settings), 0)
        self.assertTrue(self.fixture_caps(0))
        # The model itself: no User=, no seccomp setting, or the caps outside the bounding set.
        self.assertEqual(inheritable_at_exec({'ProtectKernelModules': 'yes'}), 0)
        self.assertEqual(inheritable_at_exec({'User': 'ptaccept'}), 0)
        self.assertEqual(inheritable_at_exec({'User': 'ptaccept', 'ProtectKernelModules': 'yes',
                                              'CapabilityBoundingSet': '~CAP_SYS_ADMIN'}), 1 << CAP_SETPCAP)


if __name__ == '__main__':
    unittest.main()
