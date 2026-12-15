"""Offline only: never invoke the probe entry point, systemd, unshare, mounts or /proc writes."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile
import unittest

INFRA = Path(__file__).resolve().parents[2] / 'r7-ci'
PHASES = ('namespace-create', 'setgroups-deny', 'uid-map', 'gid-map', 'map-readback', 'maps-complete')


class NamespaceReference(unittest.TestCase):
    def result(self, code, aa, proof):
        return subprocess.run(['/bin/bash', '-euc', 'source "$1"; r7_reference_result "$2" "$3" "$4"',
                               'test', str(INFRA / 'diagnostics.sh'), str(code), aa, str(proof)],
                              env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)

    def test_results_need_a_matching_record_profile_and_complete_maps(self):
        with tempfile.TemporaryDirectory() as tmp:
            proof = Path(tmp) / 'record'
            for base, profile in [(70, 'expected'), (80, 'different'), (90, 'unreadable'), (100, 'inactive'),
                                  (110, 'expected-component'), (120, 'bare-unconfined')]:
                for stage, phase in enumerate(PHASES):
                    code = base + stage
                    proof.write_bytes(f'R7N1:{code}'.encode('ascii'))
                    for aa in ['active', 'inactive']:
                        with self.subTest(code=code, aa=aa):
                            r = self.result(code, aa, proof)
                            passed = stage == 5 and (base, aa) in [(70, 'active'), (100, 'inactive')]
                            self.assertEqual(r.returncode == 0, passed)
                            self.assertEqual(r.stdout.strip(), f'R7 namespace reference: profile={profile}; '
                                             f'nnp=confirmed; phase={phase}; passed={str(passed).lower()}')
                            self.assertFalse(r.stderr)
            for value in [None, b'', b'R7N1:74', b'R7N1:75\n', b'R7N1:75\0private-data']:
                proof.unlink(missing_ok=True)
                if value is not None:
                    proof.write_bytes(value)
                self.assert_missing_record(proof)
            link = Path(tmp) / 'link'
            proof.write_bytes(b'R7N1:75')
            link.symlink_to(proof)
            self.assert_missing_record(link)
            for code in (0, 1, 51, 52, 53, 54, 55, 60, 63, 76, 128, 203):
                self.assertNotEqual(self.result(code, 'active', proof).returncode, 0)

    def assert_missing_record(self, path):
        r = self.result(75, 'active', path)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout.strip(), 'R7 namespace reference: profile=unknown; nnp=unconfirmed; '
                         'phase=reference-record-mismatch; passed=false')
        self.assertFalse(r.stderr)

    def test_inventory_never_echoes_unrelated_names(self):
        with tempfile.TemporaryDirectory() as tmp:
            profiles = Path(tmp) / 'profiles'
            def check(aa, adapter, jail):
                r = subprocess.run(['/bin/bash', '-euc', 'source "$1"; r7_reference_inventory "$2" "$3"',
                                    'test', str(INFRA / 'diagnostics.sh'), aa, str(profiles)],
                                   env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)
                self.assertEqual((r.returncode, r.stderr), (0, ''))
                self.assertEqual(r.stdout.strip(), f'R7 reference loaded profiles: adapter={adapter}; jail={jail}')
            check('inactive', 'inactive', 'inactive')
            check('active', 'unreadable', 'unreadable')
            profiles.write_text('r7-adapter (unconfined)\nprivate-value (enforce)\nr7-iii-jail (complain)\n')
            check('active', 'listed-unconfined', 'listed-other-mode')
            profiles.write_text('r7-adapter (enforce)\nr7-adapter (unconfined)\n:other:r7-iii-jail (enforce)\n')
            check('active', 'ambiguous', 'not-listed')
            profiles.write_text('r7-adapter-suffix (enforce)\nother//&r7-iii-jail (unconfined)\n')
            check('active', 'not-listed', 'not-listed')

    def test_exec_records_are_diagnostics_not_proof(self):
        with tempfile.TemporaryDirectory() as tmp:
            record = Path(tmp) / 'stage'
            for data, name in [(None, 'unobserved'), (b'', 'unobserved'), (b'R7L1:70', 'expected'),
                               (b'R7L1:80', 'different'), (b'R7L1:90', 'unreadable'), (b'R7L1:100', 'inactive'),
                               (b'R7L1:110', 'expected-component'), (b'R7L1:120', 'bare-unconfined'),
                               (b'R7L1:120\x00private', 'unobserved'), (b'R7N1:75', 'unobserved')]:
                with self.subTest(data=data):
                    if data is not None:
                        record.write_bytes(data)
                    r = subprocess.run(['/bin/bash', '-euc', 'source "$1"; r7_reference_exec_label "$2"',
                                        'test', str(INFRA / 'diagnostics.sh'), str(record)], env={'PATH': os.defpath},
                                       capture_output=True, text=True, timeout=5)
                    self.assertEqual((r.returncode, r.stdout.strip(), r.stderr), (0, name, ''))
            record.write_bytes(b'R7L1:70')
            self.assert_missing_record(record)  # cannot substitute a stage observation for R7N1

    def test_reference_is_gone_before_any_candidate_bytes_are_built_or_imported(self):
        driver = (INFRA / 'qualify.sh').read_text()
        ordered = ['r7_unit peer systemd-run', 'unit_gone r7-peer',
                   'install -m 0555 "$base/deps/ns-reference" "$base/ns-reference"',
                   'r7_unit deps systemd-run', 'stage=profile-setup', 'stage=reference-install',
                   'systemd-run "${accept_command[@]}" reference "$aa" || reference_status=$?',
                   'unit_gone r7-accept', 'r7_reference_result "$reference_status" "$aa" "$proof" || reference_rc=$?',
                   'rm -- "${records[@]}" "${ref_paths[@]}"', 'r7_unit build systemd-run', 'unit_gone r7-build',
                   '/usr/bin/python3 -IS "$base/transfer.py"', 'r7_unit accept systemd-run "${accept_command[@]}" || accept_rc=$?',
                   'stage=accept-retirement', 'umount "$r"', 'exit "$accept_rc"', 'exit "$reference_rc"']
        positions = [driver.index(s) for s in ordered]
        self.assertEqual(positions, sorted(positions))
        self.assertIn('records=("$proof" "$proof.entry" "$proof.boot")', driver)
        self.assertLess(driver.index('apparmor_parser -a'), driver.index('r7_reference_inventory "$aa"'))
        self.assertLess(driver.index('unit_gone r7-accept'), driver.index('r7_reference_exec_label "$proof.entry"'))
        self.assertIn('accept_props=("${common[@]}" --unit=r7-accept -p PrivateNetwork=yes', driver)
        build = next(l for l in driver.splitlines() if l.startswith('r7_unit build '))
        self.assertNotIn('accept_props', build)
        self.assertNotIn('common+=', driver)
        self.assertIn('[[ ! -e $dest && ! -L $dest ]]', driver)
        accept = (INFRA / 'accept.sh').read_text()
        self.assertIn('os.execv("/infra/harness", ["/infra/harness", "harness", *sys.argv[1:]])', accept)
        self.assertIn('exec "${python[@]}" /infra/execute.py "$scenario" "$name"', accept)
        self.assertIn('ref_paths=("$r/infra/harness" "$r/infra/adapter")', driver)
        self.assertIn('--clear-groups --ambient-caps=-all --inh-caps=-all /usr/bin/env -i', accept)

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
static int calls, fail;
static int create(int flags) {
    assert(!calls && flags == (CLONE_NEWUSER|CLONE_NEWNS|CLONE_NEWNET|CLONE_NEWIPC|CLONE_NEWUTS|BACKEND_NS));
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
static void labels(void) {
    const struct { const char *label; int base; } cases[] = {
        {PROFILE, 70}, {PROFILE " (unconfined)\n", 70}, {PROFILE " (enforce)", 70},
        {"unconfined\n", 120}, {"unconfined (complain)", 80}, {":ns:unconfined", 80},
        {":test:" PROFILE " (unconfined)", 110}, {PROFILE "//&other (mixed)", 110},
        {"other//&" PROFILE, 110}, {"other//&:ns:" PROFILE "//&third (enforce)", 110},
        {PROFILE "-sibling", 80}, {"prefix-" PROFILE, 80}, {PROFILE "//hat", 80},
        {":" PROFILE ":other", 80}, {"other//&:ns:" PROFILE "-suffix", 80},
        {"::" PROFILE, 80}, {"//&" PROFILE, 80}, {PROFILE "//&", 80},
        {PROFILE " (complain)", 80}, {":ns:" PROFILE " (unknown)", 80},
        {"other\n//&" PROFILE, 80}, {"", 80}
    };
    for (size_t i = 0; i < sizeof(cases)/sizeof(cases[0]); ++i) {
        char buf[512];
        assert(strlen(cases[i].label) < sizeof(buf));
        strcpy(buf, cases[i].label);
        assert(classify_profile(buf, PROFILE) == cases[i].base);
    }
}
int main(int argc, char **argv) {
    assert(argc == 2);
    labels();
    char adapter[] = "r7-adapter (unconfined)", jail[] = "r7-iii-jail (unconfined)";
    assert(classify_profile(adapter, "r7-adapter") == 70);
    assert(classify_profile(adapter, "r7-iii-jail") == 80);
    assert(classify_profile(jail, "r7-adapter") == 80);
    record_label(argv[1], classify_profile(jail, "r7-iii-jail"));
    for (fail = 0; fail <= 5; ++fail) {
        calls = 0; assert(measure(17001,18001,create,store,verify) == fail);
        assert(calls == (fail < 5 ? fail + 1 : 5));
    }
    return 0;
}
''')
            subprocess.run(['cc', '-std=c11', '-Wall', '-Wextra', '-Werror', '-O2', '-I', str(INFRA),
                            str(src), '-o', str(exe)], check=True, timeout=30)
            record = Path(tmp) / 'entry'
            for initial, expected in [(b'', b'R7L1:70'), (b'stale', b'stale')]:
                record.write_bytes(initial)
                record.chmod(0o200)
                subprocess.run([str(exe), str(record)], check=True, timeout=5)
                record.chmod(0o600)
                self.assertEqual(record.read_bytes(), expected)
