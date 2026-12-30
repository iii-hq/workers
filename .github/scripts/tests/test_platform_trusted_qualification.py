"""Offline contract checks; never execute the provisioning path."""
import ipaddress
import os
import re
import shlex
import signal
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]
INFRA = ROOT / '.github/platform-ci'
DRIVER = INFRA / 'qualify.sh'
GRANT = INFRA / 'grant.sh'
WORKFLOW = ROOT / '.github/workflows/_platform-qualification.yml'
# The door's profile text and test vectors; absent in a tree without the door.
DOOR_PATHS = ROOT / 'sandbox-libkrun/crates/iii-door/src/paths.rs'
VECTORS = ROOT / 'sandbox-libkrun/crates/iii-door/tests/vectors'
# The crate's test vector (TEST ONLY key, which the door refuses to trust),
# inline so the signature format is checked on a tree without the crate.
VECTOR = {
    'test-only-key.pem': b'-----BEGIN PRIVATE KEY-----\n'
                         b'MC4CAQAwBQYDK2VwBCIEIBXvUIHB8vLqjXRawD1MSKFTj5rwCXoY0wvl3J9TkvaM\n'
                         b'-----END PRIVATE KEY-----\n',
    'test-only-key.pub': b'11931fae7bf2b18091f3555ce5dc338bd57a6da20e1956d764cd755229d9a855\n',
    'payload': b'iii-door test vector payload: not a program\n',
    'payload.iii-sig': b'iii-sig v1\nrole jail\narch x86_64\nepoch 1\nkey 30e136a4bc5601f4\n'
                       b'sig WZRuCv9iwwZET4K7GbaUtxh5oHqe7Y3tKAIhewkCbJS+p12kYVW9W00m7UiQHbTKC/OTWDTqmcD3y3ik3Y6gDw==\n',
}
# The COPIES list of the last v1 product (jail/install.rs), for a v1 base: the
# door removes that file, and the controller reads it only from a v1 base.
V1_INSTALL = '''pub struct InstalledCopy {
    /// The profile name.
    pub name: &'static str,
    pub installed: &'static str,
    pub profile: &'static str,
    /// What the profile's comment says the copy does.
    what: &'static str,
}

pub const COPIES: [InstalledCopy; 2] = [
    InstalledCopy {
        name: "iii-jail",
        installed: INSTALLED,
        profile: PROFILE,
        what: "the iii sandbox launcher create a\\n# user namespace",
    },
    InstalledCopy {
        name: "iii-sealed-vmm",
        installed: VMM_INSTALLED,
        profile: VMM_PROFILE,
        what: "the iii sealed VMM helper create the\\n# VMM's user namespace",
    },
];
'''
CASES = {
    ('x86_64', 'exact-files'): ('Exact files (KVM)', 'ubuntu-24.04'),
    ('aarch64', 'exact-ro'): ('Exact files RO (jail)', 'ubuntu-24.04-arm'),
    ('aarch64', 'exact-rw'): ('Exact files RW (jail)', 'ubuntu-24.04-arm'),
    ('x86_64', 'tree-ro'): ('Whole RO tree (KVM)', 'ubuntu-24.04'),
    ('aarch64', 'tree-ro'): ('Whole RO tree (jail)', 'ubuntu-24.04-arm'),
    ('x86_64', 'tree-rw'): ('Whole RW tree (KVM)', 'ubuntu-24.04'),
    ('aarch64', 'tree-rw'): ('Whole RW tree (jail)', 'ubuntu-24.04-arm'),
    ('x86_64', 'big-file'): ('Big file (KVM)', 'ubuntu-24.04'),
    ('aarch64', 'big-file'): ('Big file (jail)', 'ubuntu-24.04-arm'),
    ('x86_64', 'many-files'): ('5000 exact files (KVM)', 'ubuntu-24.04'),
    ('aarch64', 'many-files'): ('5000 exact files (jail)', 'ubuntu-24.04-arm'),
    ('x86_64', 'many-folders'): ('40 folders (KVM)', 'ubuntu-24.04'),
    ('aarch64', 'many-folders'): ('40 folders (jail)', 'ubuntu-24.04-arm'),
    ('x86_64', 'mixed'): ('Mixed folders and files (KVM)', 'ubuntu-24.04'),
    ('aarch64', 'mixed'): ('Mixed folders and files (jail)', 'ubuntu-24.04-arm'),
    ('aarch64', 'jail-build'): ('Jail build (jail)', 'ubuntu-24.04-arm'),
}
# Host folders below /srv/pt-tree (accept.sh); the rest has only exact files.
FOLDER_LANES = ('tree-ro', 'tree-rw', 'big-file', 'many-folders', 'mixed')
EXACT_LANES = ('exact-files', 'exact-ro', 'exact-rw', 'many-files', 'mixed', 'jail-build')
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
DOOR_TEXT = '''# Written by `iii-door install`. Lets the iii signed door, and the signed
# payloads it runs in place, create a user namespace and keep its
# capabilities there.
abi <abi/4.0>,
include <tunables/global>

profile iii-door /usr/local/libexec/iii/iii-door flags=(unconfined) {
  userns,

  include if exists <local/iii-door>
}
'''


def grant(script, *args, base_copies=None, kind='v1'):
    """Run one pure grant.sh function; nothing here touches the host.
    base_copies stands in for qualify.sh's pt_base_copies (the reference),
    kind for its pt_kind (None: unset)."""
    if base_copies is not None:
        script = f'pt_base_copies={shlex.quote(base_copies)}; ' + script
    if kind is not None:
        script = f'pt_kind={shlex.quote(kind)}; ' + script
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

    def test_image_package_set_is_fixed_and_the_same_for_every_lane_but_the_groups_lane(self):
        def plan(scenario):
            return subprocess.run(['/bin/bash', str(DRIVER), '--package-plan', scenario],
                                  env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)
        exact = plan('exact-files')
        self.assertEqual(exact.returncode, 0, exact.stderr)
        common = exact.stdout.splitlines()
        self.assertEqual(len(common), len(set(common)))
        # busybox-static: the jail-build lane's offline base image.
        for package in ('musl-tools', 'libnss-resolve', 'python3', 'build-essential', 'busybox-static'):
            self.assertIn(package, common)
        # The product serves FUSE itself: no lane installs fuse3 (fusermount3).
        self.assertFalse([p for p in common if 'fuse' in p])
        self.assertNotIn('uidmap', common)
        for scenario in sorted({s for _, s in CASES}):
            with self.subTest(scenario=scenario):
                run = plan(scenario)
                # The groups lane adds uidmap (newgidmap), and nothing else.
                want = exact.stdout + ('uidmap\n' if scenario == 'exact-ro' else '')
                self.assertEqual((run.returncode, run.stdout), (0, want), run.stderr)
        for scenario in ('unrecognized', 'live-folder', 'multi-folder', ''):
            with self.subTest(refused=scenario):
                self.assertNotEqual(plan(scenario).returncode, 0)

    def test_prepare_paths_creates_every_image_folder_it_installs_into(self):
        # Dropping infra/site from the mkdir list left $r/infra uncreated, so
        # the next install stopped every fresh image at prepare-paths.
        driver = DRIVER.read_text()
        start = driver.index('mkdir -p "$r"/{')
        last = 'for f in "${mounts[@]}"; do install -m 0444 /dev/null "$f"; done'
        block = driver[start:driver.index(last) + len(last)]
        names = re.search(r'for f in ([^;]+); do install -m 0555 "\$base/\$f" "\$r/infra/\$f"', block).group(1).split()
        for role in ('reference', 'candidate'):
            with self.subTest(role=role), tempfile.TemporaryDirectory() as tmp:
                base, root = Path(tmp) / 'base', Path(tmp) / 'root'
                base.mkdir()
                root.mkdir()
                for name in names:
                    (base / name).write_text('x')
                run = subprocess.run(['/bin/bash', '-c', 'set -euo pipefail; base=$1 r=$2 role=$3\n' + block,
                                      'prepare', base, root, role],
                                     env={'PATH': os.defpath}, capture_output=True, text=True, timeout=10)
                self.assertEqual(run.returncode, 0, run.stderr)
                for name in names:
                    self.assertTrue((root / 'infra' / name).is_file(), name)
                mounts = ['usr/local/libexec/iii/iii-jail', 'usr/local/libexec/iii/iii-sealed-vmm',
                          'usr/local/libexec/iii/iii-door', 'usr/local/libexec/iii/iii-door.trust']
                if role == 'reference':
                    mounts += ['infra/adapter', 'infra/iii-jail']
                for mount in mounts:
                    self.assertEqual((root / mount).stat().st_size, 0, mount)
                self.assertFalse((root / 'infra/site').exists())

    def test_the_image_has_no_python_fuse_dependencies(self):
        # python3 stays for the base verifier (execute.py, witness.py,
        # observations.py); nothing builds or loads a Python FUSE binding.
        for scenario in sorted({s for _, s in CASES}):
            with self.subTest(scenario=scenario):
                run = subprocess.run(['/bin/bash', str(DRIVER), '--package-plan', scenario],
                                     env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)
                self.assertEqual(run.returncode, 0, run.stderr)
                packages = run.stdout.splitlines()
                self.assertEqual([p for p in packages if p.startswith('python')], ['python3'])
                self.assertEqual([p for p in packages if 'fuse' in p or 'cython' in p], [])
        self.assertFalse((INFRA / 'python-requirements.txt').exists())
        for path in sorted(INFRA.iterdir()):
            if path.suffix in ('.sh', '.py', '.c', '.txt'):
                with self.subTest(path=path.name):
                    text = path.read_text()
                    for word in ('pyfuse3', 'trio', 'pip ', 'venv', 'dist-packages', 'site-packages',
                                 '/infra/site', 'pythonhosted', 'python-requirements'):
                        self.assertNotIn(word, text)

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
                  'for u in ptdeps ptbuild ptaccept']
        positions = [driver.index(p) for p in phases]
        self.assertEqual(positions, sorted(positions))

    def test_the_image_has_no_publisher_setup(self):
        # The live publisher is gone: no fuse.conf, no /etc/mtab link for a
        # non-root fusermount3, no setuid exception, no /iii-note-* folders.
        driver = DRIVER.read_text()
        for word in ('publisher-config', 'user_allow_other', 'fuse.conf', 'etc/mtab', 'fusermount3',
                     'iii-note', 'has_folder'):
            with self.subTest(word=word):
                self.assertNotIn(word, driver)
                self.assertNotIn(word, (INFRA / 'accept.sh').read_text())
        # No setuid or setgid file stays in the image, except newgidmap on the
        # groups lane (test_the_groups_lane_keeps_only_newgidmap_setuid).
        self.assertEqual([line.strip() for line in driver.splitlines() if '/6000' in line],
                         ['find "$r" -xdev -type f -perm /6000 ! -path "$r/usr/bin/newgidmap" -exec chmod a-s {} +',
                          '[[ $(find "$r" -xdev -type f -perm /6000) == "$r/usr/bin/newgidmap" ]]',
                          'find "$r" -xdev -type f -perm /6000 -exec chmod a-s {} +'])

    def test_the_groups_lane_is_one_aarch64_jail_lane_everywhere(self):
        driver = DRIVER.read_text()
        accept = (INFRA / 'accept.sh').read_text()
        self.assertEqual(re.findall(r'^groups_lane=(.*)$', driver, re.M), ['exact-ro'])
        self.assertEqual(re.findall(r'^if \[\[ \$scenario == (\S+) \]\]; then$', accept, re.M), ['exact-ro'])
        self.assertIn("GROUPS_LANE, EXTRA_GROUP = 'exact-ro', 'ptextra'\n", (INFRA / 'witness.py').read_text())
        self.assertEqual([arch for arch, s in CASES if s == 'exact-ro'], ['aarch64'])
        self.assertNotEqual(self.plan('x86_64', 'exact-ro').returncode, 0)
        # ptextra has no member: units with User=ptaccept (F) keep only its own group.
        self.assertEqual(re.findall(r'groupadd [^\n]*ptextra', driver),
                         ['groupadd --gid "$n" ptextra', 'groupadd --gid "$n" ptextra'])
        for word in ('usermod', '--users', '-U ', 'gpasswd', 'adduser', 'groupmems', '--groups', ' -G ', '-aG'):
            self.assertNotIn(word, driver)
        # Only the groups lane: ptextra, the subgid range and the newgidmap exception.
        start = driver.index('if [[ $scenario == "$groups_lane" ]]; then\n  # No member')
        self.assertLess(driver.index('for u in ptdeps ptbuild ptaccept'), start)
        self.assertLess(start, driver.index('stage=prepare-paths'))
        rest, blocks = driver, 0
        while 'if [[ $scenario == "$groups_lane" ]]; then\n' in rest:
            at = rest.index('if [[ $scenario == "$groups_lane" ]]; then\n')
            rest = rest[:at] + rest[rest.index('\nfi\n', at) + 4:]
            blocks += 1
        self.assertEqual(blocks, 2)
        code = [line for line in rest.splitlines() if not line.lstrip().startswith('#')]
        for word in ('ptextra', 'subgid', 'newgidmap', 'dpkg -s'):
            self.assertEqual([line for line in code if word in line], [], word)
        self.assertEqual([line.strip() for line in code if 'uidmap' in line],
                         ['[[ $1 != "$groups_lane" ]] || packages+=(uidmap)'])

    def test_the_groups_lane_adds_one_subgid_range_for_ptaccept(self):
        driver = DRIVER.read_text()
        first = '[[ -e $r/etc/subgid ]] || install -m 0644 /dev/null "$r/etc/subgid"'
        last = 'printf \'ptaccept:%s:65536\\n\' "$start" >> "$r/etc/subgid"'
        block = driver[driver.index(first):driver.index(last) + len(last)]
        for before, after in [
            (None, 'ptaccept:100000:65536\n'),
            # useradd's ranges stay; ptaccept's own is replaced by one past them all.
            ('ptdeps:100000:65536\nptbuild:165536:65536\nptaccept:231072:65536\n',
             'ptdeps:100000:65536\nptbuild:165536:65536\nptaccept:231072:65536\n'),
            ('ptaccept:100000:65536\nptaccept:300000:10\nother:400000:65536\n',
             'other:400000:65536\nptaccept:465536:65536\n'),
            ('# comment\nbad:x:y\n', '# comment\nbad:x:y\nptaccept:100000:65536\n'),
        ]:
            with self.subTest(before=before), tempfile.TemporaryDirectory() as tmp:
                (Path(tmp) / 'etc').mkdir()
                subgid = Path(tmp) / 'etc/subgid'
                if before is not None:
                    subgid.write_text(before)
                    subgid.chmod(0o644)
                run = subprocess.run(['/bin/bash', '-c', 'set -euo pipefail; r=$1\n' + block, 'subgid', tmp],
                                     env={'PATH': os.defpath}, capture_output=True, text=True, timeout=10)
                self.assertEqual(run.returncode, 0, run.stderr)
                self.assertEqual(subgid.read_text(), after)
                self.assertEqual(stat.S_IMODE(subgid.stat().st_mode), 0o644)

    def test_the_groups_lane_keeps_only_newgidmap_setuid(self):
        driver = DRIVER.read_text()
        start = driver.index('if [[ $scenario == "$groups_lane" ]]; then\n  # The one set-ID')
        block = driver[start:driver.index('\nfi\n', start) + 4]
        lines = block.splitlines()
        check = "[[ $(stat -c '%U:%G %a %F' \"$r/usr/bin/newgidmap\") == 'root:root 4755 regular file' ]]"
        self.assertEqual(lines[2].strip(), check)
        self.assertEqual(lines[3].strip(), 'find "$r" -xdev -type f -perm /6000 ! -path "$r/usr/bin/newgidmap" -exec chmod a-s {} +')
        # The printed facts: the package status, the range and the helper's owner and mode.
        for fact in ("chroot \"$r\" /usr/bin/dpkg-query -W -f='${db:Status-Abbrev}' uidmap)",
                     'chroot "$r" /usr/bin/dpkg -s uidmap)', """grep '^ptaccept:' "$r/etc/subgid")""",
                     "stat -c '%U:%G %a' \"$r/usr/bin/newgidmap\")"):
            self.assertIn(fact, block)
        self.assertLess(block.index(lines[4].strip()), block.index('dpkg -s uidmap'))
        self.assertIn('else\n  find "$r" -xdev -type f -perm /6000 -exec chmod a-s {} +\nfi\n', block)
        strip = '\n'.join(line.strip() for line in lines[3:5])
        for owner, helper, others in [(True, 'file', True), (False, 'file', True), (True, 'link', True),
                                      (True, 'file', False)]:
            with self.subTest(owner=owner, helper=helper, others=others), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                (root / 'usr/bin').mkdir(parents=True)
                for name, mode in [('newuidmap', 0o4755), ('chage', 0o2755), ('plain', 0o755)]:
                    (root / 'usr/bin' / name).write_text('x')
                    (root / 'usr/bin' / name).chmod(mode if others else 0o755)
                helper_path = root / 'usr/bin/newgidmap'
                if helper == 'link':
                    helper_path.symlink_to('newuidmap')
                else:
                    helper_path.write_text('x')
                    helper_path.chmod(0o4755)
                # The owner comes from a stand-in stat, so the case does not
                # depend on the uid that runs the suite; the mode and the file
                # type are the real ones.
                owner_text = 'root:root' if owner else 'nobody:nogroup'
                fake = ('stat() { if [[ $1 == -c && $2 == "%U:%G %a %F" ]]; then echo "' + owner_text +
                        ' $(command stat -c "%a %F" "$3")"; else command stat "$@"; fi; }\n')
                run = subprocess.run(['/bin/bash', '-c', 'set -euo pipefail; r=$1\n' + fake + check + '\n' + strip,
                                      'strip', tmp], env={'PATH': os.defpath}, capture_output=True, text=True,
                                     timeout=10)
                passes = owner and helper == 'file'
                self.assertEqual(run.returncode == 0, passes, run.stderr)
                if passes:
                    self.assertEqual(stat.S_IMODE(helper_path.stat().st_mode), 0o4755)
                    for name in ('newuidmap', 'chage', 'plain'):
                        self.assertEqual(stat.S_IMODE((root / 'usr/bin' / name).stat().st_mode), 0o755, name)

    def test_each_groups_lane_fact_stops_the_job_when_it_is_false(self):
        driver = DRIVER.read_text()
        start = driver.index('  # Printed facts, not inference')
        last = "printf 'Platform groups lane: ptextra gid %s; /usr/bin/newgidmap %s\\n' \"$extra_gid\" \"$helper_mode\"\n"
        block = driver[start:driver.index(last, start) + len(last)]
        # Stand-ins for the image's tools; FAIL names the one that fails.
        fakes = '''chroot() { [[ $1 == "$r" ]] || return 9; shift; case $1 in
  /usr/bin/dpkg-query) [[ $FAIL != query ]] || return 1; printf '%s' "$STATE";;
  /usr/bin/dpkg) [[ $FAIL != dpkg ]] || return 1; printf 'Package: uidmap\\nStatus: install ok installed\\n';;
  getent) [[ $FAIL != getent ]] || return 2; printf 'ptextra:x:%s:\\n' "$GID";;
  *) return 9;; esac; }
stat() { [[ $FAIL != stat ]] || return 1; printf '%s\\n' "$MODE"; }
'''
        good = {'FAIL': '', 'STATE': 'ii ', 'GID': '27999', 'MODE': 'root:root 4755',
                'SUBGID': 'ptdeps:100000:65536\nptaccept:231072:65536\n'}
        def run(**change):
            facts = {**good, **change}
            with tempfile.TemporaryDirectory() as tmp:
                (Path(tmp) / 'etc').mkdir()
                (Path(tmp) / 'etc/subgid').write_text(facts.pop('SUBGID'))
                return subprocess.run(['/bin/bash', '-c', 'set -euo pipefail; shopt -s inherit_errexit; r=$1\n' +
                                       fakes + block, 'facts', tmp], env={'PATH': os.defpath, **facts},
                                      capture_output=True, text=True, timeout=10)
        ok = run()
        self.assertEqual((ok.returncode, ok.stdout), (0, 'Platform groups lane: Package: uidmap\n'
                                                          'Platform groups lane: Status: install ok installed\n'
                                                          'Platform groups lane: subgid ptaccept:231072:65536\n'
                                                          'Platform groups lane: ptextra gid 27999; /usr/bin/newgidmap '
                                                          'root:root 4755\n'), ok.stderr)
        for change in [{'STATE': 'rc '}, {'STATE': 'ii'}, {'STATE': ''}, {'FAIL': 'query'}, {'FAIL': 'dpkg'},
                       {'SUBGID': 'ptdeps:100000:65536\n'}, {'SUBGID': 'ptaccept:231072:10\n'},
                       {'SUBGID': 'ptaccept:231072:65536\nptaccept:300000:65536\n'},
                       {'FAIL': 'getent'}, {'GID': ''}, {'GID': '0'}, {'GID': '27999x'},
                       {'FAIL': 'stat'}, {'MODE': 'root:root 755'}, {'MODE': 'runner:runner 4755'}]:
            with self.subTest(change=change):
                bad = run(**change)
                self.assertNotEqual(bad.returncode, 0, bad.stdout)
                self.assertNotIn('ptextra gid', bad.stdout)

    def test_only_the_groups_lane_runs_ptaccept_with_a_supplementary_group(self):
        accept = (INFRA / 'accept.sh').read_text()
        start = accept.index('groups=--clear-groups\n')
        block = accept[start:accept.index('\nfi\n', start) + 4]
        self.assertIn('/usr/bin/setpriv --reuid="$uid" --regid="$gid" "$groups" --ambient-caps=-all --inh-caps=-all ',
                      accept)
        self.assertEqual(accept.count('setpriv'), 1)
        self.assertLess(accept.index(block), accept.index('python=('))
        for scenario, entry, want in [('exact-ro', 'ptextra:x:27999:', '--groups=27999'),
                                      ('exact-rw', 'ptextra:x:27999:', '--clear-groups'),
                                      ('tree-ro', '', '--clear-groups'),
                                      ('jail-build', 'ptextra:x:27999:', '--clear-groups'),
                                      ('exact-ro', '', None), ('exact-ro', 'ptextra:x:27002:', None),
                                      ('exact-ro', 'ptextra:x:0:', None), ('exact-ro', 'ptextra:x:1 2:', None)]:
            with self.subTest(scenario=scenario, entry=entry):
                fake = f'getent() {{ [[ $1 == group && $2 == ptextra && -n "{entry}" ]] && echo "{entry}"; }}\n'
                run = subprocess.run(['/bin/bash', '-euc', 'scenario=$1 gid=27002\n' + fake + block +
                                      '\necho "$groups"', 'test', scenario],
                                     env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)
                if want is None:
                    self.assertNotEqual(run.returncode, 0)
                else:
                    self.assertEqual((run.returncode, run.stdout), (0, want + '\n'), run.stderr)

    def test_invalid_plans(self):
        self.assertTrue(DRIVER.is_file())
        for args in [(), ('x86_64',), ('aarch64', 'exact-files'), ('x86_64', 'exact-ro'), ('x86_64', 'exact-rw'),
                     ('x86_64', 'live-folder'), ('aarch64', 'live-folder'), ('x86_64', 'multi-folder'),
                     ('amd64', 'tree-ro'), ('amd64', 'mixed'), ('x86_64', 'many_folders'), ('x86_64', 'tree'),
                     ('aarch64', 'many'), ('x86_64', 'mixed-files'), ('aarch64', 'big_file'),
                     ('x86_64', 'all'), ('x86_64', 'tree-rw', 'extra'), ('x86_64', 'jail-build'),
                     ('aarch64', 'jail_build')]:
            with self.subTest(args=args):
                self.assertNotEqual(self.plan(*args).returncode, 0)

    def test_privileged_driver_never_installs_python_or_executes_candidate_inventory(self):
        driver = DRIVER.read_text()
        deps = (INFRA / 'deps.sh').read_text()
        self.assertNotIn('pip install', driver)
        self.assertNotIn('/bin/pip', driver)
        self.assertIn('User=ptdeps', driver)
        # ptdeps only compiles the trusted peer and F, offline.
        self.assertIn('[[ $# == 1 && $1 == peer ]]', deps)
        self.assertNotIn('pip ', deps)
        self.assertEqual(driver.count('/infra/deps.sh '), 1)
        self.assertIn('--unit=pt-peer -p PrivateNetwork=yes /usr/bin/env -i HOME=/deps PATH=/usr/bin:/bin '
                      '/bin/bash /infra/deps.sh peer', driver)
        self.assertLess(driver.index('unit_gone pt-build'), driver.index('/usr/bin/python3 -IS'))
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
                    '/bin/bash', '$GITHUB_WORKSPACE/trusted/.github/platform-ci/qualify.sh', role, '$ARCH',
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
                self.assertRegex(line, r'^\[\[ [\w $="!&~^{}()\[\]./*?-]+ \]\]$')
                self.assertNotIn('$(', line.replace('$(uname -s)', '').replace('$(uname -m)', ''))
            # The head is any same-repository `feat/fx-` branch with plain ref characters.
            accepted = [{}, {'HEAD_REF': 'feat/fx-jail-rust-fuse'}, {'HEAD_REF': 'feat/fx-a'},
                        {'HEAD_REF': 'feat/fx-A.b_c/d-1'}]
            refused = [{'EVENT': 'workflow_dispatch'}, {'HEAD_REPOSITORY': 'fork/workers'},
                       {'BASE_REF': 'main'}, {'HEAD_REF': 'other'}, {'HOST_KIND': 'self-hosted'},
                       {'HEAD_SHA': env['BASE_SHA']}, {'BASE_SHA': 'main'}, {'EXPECTED_ARCH': 'aarch64'},
                       {'HEAD_REF': 'feat/fx-'}, {'HEAD_REF': 'feat/fx'}, {'HEAD_REF': 'feat/fxa'},
                       {'HEAD_REF': 'xfeat/fx-a'}, {'HEAD_REF': 'feat/effects'}, {'HEAD_REF': 'main'},
                       {'HEAD_REF': 'feat/fx-a b'}, {'HEAD_REF': 'feat/fx-a\nfeat/fx-b'},
                       {'HEAD_REF': 'feat/fx-$(id)'}, {'HEAD_REF': 'feat/fx-a;b'}, {'HEAD_REF': 'feat/fx-a*'},
                       {'HEAD_REF': 'feat/fx-\u00e9'}, {'HEAD_REF': 'feat/fx-a\\b'}]
            for change, ok in [(c, True) for c in accepted] + [(c, False) for c in refused]:
                with self.subTest(role=role, change=change):
                    result = subprocess.run(['/bin/bash', '-c', fixture + gate['run']], env={**env, **change}, timeout=5)
                    self.assertEqual(result.returncode == 0, ok)


class ControllerTests(unittest.TestCase):
    """The order and limits of the grant (design §3); text only, nothing runs."""

    def test_controller_order_puts_the_root_step_between_snapshots_and_controls(self):
        driver = DRIVER.read_text()
        ordered = ['source "$base/grant.sh"', 'trap ', 'pt_tighten', 'apt-get update -qq', 'if ! debootstrap ',
                   'pt_unit peer systemd-run', 'unit_gone pt-peer', 'install -m 0555 "$base/deps/ns-reference" "$base/ns-reference"',
                   'pt_unit build systemd-run', 'unit_gone pt-build', '/usr/bin/python3 -IS "$base/transfer.py" "$role"',
                   'pt_snapshot "$base/s0"', 'pt_control NC1 denied', 'pt_control NC2 denied', 'pt_control NC2v denied',
                   "systemctl stop '*.timer'", 'pt_baseline "$base/b0"', 'pt_root_step', "pt_nothing_new 'after the root step' \"$base/b0\"",
                   'pt_snapshot "$base/s1"', 'pt_effects "$role" "$base/s0" "$base/s1"',
                   'pt_namespace_control "$role" "$base/s0" "$base/s1"',
                   'pt_control PC3 granted', 'pt_control NC4 denied', 'pt_control NC5 no-grant',
                   'pt_control PC3v granted', 'pt_control NC2w denied', 'pt_survivor_control',
                   'pt_unit accept systemd-run "${accept_command[@]}"', 'unit_gone pt-accept',
                   'pt_no_survivors \'after the last unit\' "${ids[@]}"',
                   "pt_nothing_new 'after the last unit' \"$base/b0\"", 'pt_snapshot "$base/s2"',
                   'pt_effects_same "$base/s1" "$base/s2"', 'stage=end']
        positions = [driver.index(s) for s in ordered]
        self.assertEqual(positions, sorted(positions))
        self.assertEqual(driver.count('pt_unit accept '), 1)
        self.assertEqual(driver.count('pt_root_step'), 1)
        self.assertEqual(driver.count('pt_namespace_control'), 1)
        # Gone means no cgroup and no transient unit file left.
        self.assertIn('while [[ -e /sys/fs/cgroup/system.slice/$1.service || -e /run/systemd/transient/$1.service ]]; do',
                      driver)
        self.assertIn('set -euo pipefail\nshopt -s inherit_errexit\n', driver)
        # The trap only prints a fixed phase label and the status.
        trap = next(line for line in driver.splitlines() if line.startswith('trap '))
        self.assertEqual(trap, '''trap 'rc=$?; if (( rc != 0 )); then printf "Platform controller failed: phase=%s; '''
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
                                 [] if path == DRIVER else ['apparmor_parser -S "$base/expected/$name" | sha256sum)',
                                                            'apparmor_parser -K -a "$base/nc9.profile"'])
        # The only load and removal: NC9's own namespace, a fixed path, in one function.
        text = GRANT.read_text()
        body = text[text.index('pt_namespace_control() {'):]
        body = body[:body.index('\n}\n')]
        self.assertIn('ns=/sys/kernel/security/apparmor/policy/namespaces/pt-nc9 ', body)
        self.assertEqual(re.findall(r'\b(?:mkdir|rmdir)\b[^\n]*', text), ['mkdir -- "$ns"', 'rmdir -- "$ns"'])
        self.assertLess(body.index('mkdir -- "$ns"'), body.index('apparmor_parser -K -a'))
        self.assertLess(body.index('apparmor_parser -K -a'), body.index('pt_snapshot "$base/s1.nc9"'))
        self.assertLess(body.index('pt_snapshot "$base/s1.nc9"'), body.index('rmdir -- "$ns"'))
        self.assertLess(body.index('rmdir -- "$ns"'), body.index('pt_snapshot "$base/s1.after-nc9"'))
        self.assertLess(body.index('apparmor_parser -K -a'), body.index('if checks=$(pt_nc9_loaded "$ns"); then loaded=yes; fi'))
        self.assertLess(body.index('pt_nc9_loaded "$ns"'), body.index('pt_snapshot "$base/s1.nc9"'))
        self.assertTrue(body.rstrip().endswith(
            'pt_nc9_verdict "$status" "$out" "$s1" "$base/s1.after-nc9" "$loaded" "$base/s1.nc9"'))
        self.assertNotIn('apparmor_parser -K -a', text.replace(body, ''))

    def test_root_step_unit_is_the_product_command_under_fixed_limits(self):
        text = GRANT.read_text()
        props = unit_props(text, 'pt_root_step() {')
        self.assertEqual(props, {
            'NoNewPrivileges=yes', 'CapabilityBoundingSet=CAP_MAC_ADMIN', 'UMask=0022', 'ProtectSystem=strict',
            'ReadWritePaths=/usr/local/libexec /etc/apparmor.d /sys/kernel/security/apparmor',
            'ProtectKernelTunables=yes', 'ProtectKernelModules=yes', 'ProtectKernelLogs=yes',
            'ProtectControlGroups=yes', 'ProtectClock=yes', 'ProtectHostname=yes', 'ProtectHome=yes',
            'ProtectProc=invisible', 'PrivateDevices=yes', 'PrivateTmp=yes', 'PrivateIPC=yes',
            'PrivateNetwork=yes', 'RestrictAddressFamilies=',
            'InaccessiblePaths=-/run/systemd/private -/run/systemd/notify -/run/dbus -/run/user '
            '-/run/udev/control -/run/docker.sock -/run/containerd -/dev/shm -/dev/mqueue',
            'SystemCallFilter=~@aio @debug @mount @module @reboot @swap @raw-io @cpu-emulation @obsolete',
            'SystemCallFilter=~kill tkill tgkill rt_sigqueueinfo rt_tgsigqueueinfo pidfd_send_signal',
            'SystemCallErrorNumber=EPERM', 'SystemCallArchitectures=native', 'RestrictNamespaces=yes', 'RestrictSUIDSGID=yes',
            'RestrictRealtime=yes', 'LockPersonality=yes', 'KeyringMode=private',
            'RuntimeMaxSec=60', 'KillMode=control-group', 'TimeoutStopSec=5',
            'StandardOutput=null', 'StandardError=null'})
        # PrivateUsers= is not in the set: a policy load needs CAP_MAC_ADMIN
        # in the initial user namespace.
        body = text[text.index('pt_root_step() {'):]
        self.assertIn('  local command=("$base/adapter/iii-jail" install)\n'
                      '  if [[ ${pt_kind:?} == door ]]; then command=("$base/adapter/iii-door" install --trust-key '
                      '"$base/door-key/key.pub"); fi\n', body)
        self.assertIn('/usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin "${command[@]}"\n'
                      '  unit_gone pt-root-step\n', body)

    def test_tighten_requires_the_restriction_and_fresh_product_paths(self):
        text = GRANT.read_text()
        body = text[text.index('pt_tighten() {'):text.index('\n}\n', text.index('pt_tighten() {'))]
        for line in ('[[ $value == Y ]]', 'value=$(< /proc/sys/kernel/apparmor_restrict_unprivileged_userns)',
                     '[[ -f $knob ]]', 'printf 1 > "$knob"', '[[ ! -e /usr/local/libexec/iii && ! -L /usr/local/libexec/iii ]]',
                     'for name in iii-jail iii-sealed-vmm iii-door; do',
                     "if grep -qE '^(iii-jail|iii-sealed-vmm|iii-door) ' <<< \"$value\"; then return 1; fi"):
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

    def test_only_the_jail_lanes_get_the_fuse_device(self):
        driver = DRIVER.read_text()
        start = driver.index('devices=(/dev/net/tun)')
        block = driver[start:driver.index('\ndevice_props=()', start)]
        tun, kvm, fuse = '/dev/net/tun', '/dev/kvm', '/dev/fuse'
        for arch, scenario in CASES:
            expected = [tun, kvm] if arch == 'x86_64' else [tun, fuse]
            with self.subTest(arch=arch, scenario=scenario):
                r = subprocess.run(['/bin/bash', '-euc', 'arch=$1 scenario=$2; ' + block +
                                    '\nprintf "%s\\n" "${devices[@]}"',
                                    'test', arch, scenario], env={'PATH': os.defpath}, capture_output=True, text=True,
                                   timeout=5)
                self.assertEqual((r.returncode, r.stdout.splitlines()), (0, expected), r.stderr)
        # The jail needs the device in the unit; the VM's views go through the guest kernel.
        accept = (INFRA / 'accept.sh').read_text()
        self.assertIn('[[ $(uname -m) == x86_64 || -c /dev/fuse ]]', accept)

    def test_the_verifier_can_list_the_unit_cgroup_tree(self):
        # accept.sh runs under umask 077, and a cgroup v2 mkdir takes the umask:
        # owner must be 0755 (root's, not chowned) for the drain check's walk.
        accept = (INFRA / 'accept.sh').read_text()
        line = next(l for l in accept.splitlines() if l.startswith('mkdir') and '"$cg/owner"' in l)
        with tempfile.TemporaryDirectory() as tmp:
            r = subprocess.run(['/bin/bash', '-euc', 'umask 077; cg=$1; ' + line.split(';')[0] + '; stat -c %a "$cg/owner"',
                                'test', tmp], env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)
        self.assertEqual((r.returncode, r.stdout), (0, '755\n'), r.stderr)
        chown = next(l for l in accept.splitlines() if l.startswith('chown') and '$cg' in l)
        self.assertEqual(chown, 'chown "$uid:$gid" "$cg" "$cg/cgroup.procs" "$cg/owner/cgroup.procs"')

    def test_each_lane_gets_the_host_folders_and_projects_of_its_mounts(self):
        # accept.sh: /srv/pt-tree and /srv/pt-outside for a host-folder lane, a
        # fresh /dev/shm for exact files, both for mixed; nothing for an unknown name.
        accept = (INFRA / 'accept.sh').read_text()
        start = accept.index('case $scenario in')
        block = accept[start:accept.index('esac\n', start) + 4]
        for scenario in sorted({s for _, s in CASES}) + ['live-folder', 'multi-folder', 'exact-wo', '']:
            with self.subTest(scenario=scenario):
                r = subprocess.run(['/bin/bash', '-euc', 'scenario=$1\n' + block + '\necho "$folder $exact"',
                                    'test', scenario], env={'PATH': os.defpath}, capture_output=True, text=True,
                                   timeout=5)
                if scenario not in {s for _, s in CASES}:
                    self.assertNotEqual(r.returncode, 0)
                    continue
                folder, exact = scenario in FOLDER_LANES, scenario in EXACT_LANES
                self.assertEqual((r.returncode, r.stdout), (0, f'{int(folder)} {int(exact)}\n'), r.stderr)
        self.assertIn('if (( folder )); then\n # /srv/pt-outside is on the same filesystem and never granted.\n'
                      ' install -d -m 0700 -o "$uid" -g "$gid" /srv/pt-tree /srv/pt-outside\n', accept)
        self.assertIn('if (( exact )); then\n mkdir -p /dev/shm', accept)
        # Only tree-ro gets the inner mount, owned by ptaccept, before the drop.
        inner = 'mount -t tmpfs -o "size=1m,nodev,nosuid,noexec,mode=0755,uid=$uid,gid=$gid" tmpfs /srv/pt-tree/ro/mnt'
        self.assertEqual(accept.count('mount -t tmpfs'), 3)
        self.assertIn(" if [[ $scenario == tree-ro ]]; then\n", accept)
        self.assertLess(accept.index(inner), accept.index('setpriv'))
        # The image has the empty /srv the two folders go into.
        driver = DRIVER.read_text()
        self.assertRegex(driver, r'mkdir -p "\$r"/\{[^}]*\bsrv\b')

    def test_only_the_jail_lane_relaxes_proc_for_the_acceptance_unit(self):
        driver = DRIVER.read_text()
        start = driver.index('accept_props=("${common[@]}" --unit=pt-accept')
        block = driver[start:driver.index('\ndevices=(', start)]
        # NC7c's probe, which mounts a fresh procfs too, relaxes the same two
        # settings; ProtectKernelTunables=no is in every lane's no-filter set.
        relax = '-p ProtectProc=default'
        nofilter = ['-p', 'ProtectKernelModules=no', '-p', 'ProtectKernelTunables=no',
                    '-p', 'CapabilityBoundingSet=~CAP_SYS_MODULE', '-p', 'InaccessiblePaths=-/usr/lib/modules']
        self.assertIn(f'[[ $arch == x86_64 ]] || accept_props+=({relax})', block)
        self.assertIn('-p ProtectKernelTunables=no -p ProtectProc=default', GRANT.read_text())
        self.assertEqual(driver.count('ProtectKernelTunables=no'), 1)
        for arch, extra in [('x86_64', []), ('aarch64', relax.split())]:
            with self.subTest(arch=arch):
                r = subprocess.run(['/bin/bash', '-euc', 'arch=$1; common=(C); ' + block + '\nprintf "%s\\n" "${accept_props[@]}"',
                                    'test', arch], env={'PATH': os.defpath}, capture_output=True, text=True, timeout=5)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(r.stdout.split('\n')[:-1], ['C', '--unit=pt-accept', '-p', 'PrivateNetwork=yes', '-p',
                                 'MemoryMax=6G', '-p', 'Delegate=cpu memory pids', '-p', 'RuntimeMaxSec=420s',
                                 '-p', 'LimitNOFILE=1024:524288', *nofilter, *extra])


    def test_the_acceptance_unit_has_no_seccomp_filter(self):
        # The door's first entry check is Seccomp: 0. These settings install a
        # filter in systemd 255 (exec-invoke.c); ProtectKernelTunables= only on
        # x86_64 (_sysctl), DynamicUser= through RestrictSUIDSGID=.
        filters = {'SystemCallFilter', 'SystemCallArchitectures', 'SystemCallLog', 'RestrictAddressFamilies',
                   'RestrictNamespaces', 'RestrictRealtime', 'RestrictSUIDSGID', 'DynamicUser', 'LockPersonality',
                   'PrivateDevices', 'ProtectClock', 'ProtectHostname', 'ProtectKernelLogs', 'ProtectKernelModules',
                   'ProtectKernelTunables', 'MemoryDenyWriteExecute'}
        driver = DRIVER.read_text()
        common = driver[driver.index('common=('):].split('\n', 1)[0]
        start = driver.index('accept_props=("${common[@]}" --unit=pt-accept')
        block = driver[start:driver.index('\ndevices=(', start)]
        for arch in ('x86_64', 'aarch64'):
            with self.subTest(arch=arch):
                r = subprocess.run(['/bin/bash', '-euc', 'arch=$1; ' + common + '\n' + block +
                                    '\nprintf "%s\\n" "${accept_props[@]}"', 'test', arch],
                                   env={'PATH': os.defpath, 'r': '/r'}, capture_output=True, text=True, timeout=5)
                self.assertEqual(r.returncode, 0, r.stderr)
                words = r.stdout.splitlines()
                props = [words[k + 1] for k, w in enumerate(words) if w == '-p']
                last = {}
                for prop in props:
                    key, value = prop.split('=', 1)
                    last[key] = value
                self.assertEqual({k: v for k, v in last.items() if k in filters and v not in ('no', 'false', '')},
                                 {})
                self.assertEqual(last['CapabilityBoundingSet'], '~CAP_SYS_MODULE')
                self.assertEqual(last['InaccessiblePaths'], '-/usr/lib/modules')
        # The build, peer and control units keep both settings.
        self.assertIn('-p ProtectKernelTunables=yes -p ProtectKernelModules=yes', common)
        # accept.sh requires Seccomp: 0 first, as root, under its own status.
        accept = (INFRA / 'accept.sh').read_text()
        self.assertTrue(accept.startswith("#!/bin/bash\nset -euo pipefail\nphase=64\n"))
        check = "grep -qx $'Seccomp:\\t0' /proc/self/status\nphase=60\n"
        self.assertIn(check, accept)
        self.assertLess(accept.index(check), accept.index('setpriv'))
        self.assertIn('accept:64) echo acceptance-seccomp;;', (INFRA / 'diagnostics.sh').read_text())
        with tempfile.TemporaryDirectory() as tmp:
            status = Path(tmp) / 'status'
            for text, code in (('Name:\tx\nSeccomp:\t0\n', 0), ('Seccomp:\t2\n', 1), ('Seccomp:\t0 \n', 1), ('', 1)):
                status.write_text(text)
                r = subprocess.run(['/bin/bash', '-c', "grep -qx $'Seccomp:\\t0' \"$1\"", 'test', str(status)],
                                   env={'PATH': os.defpath}, capture_output=True, timeout=5)
                self.assertEqual(r.returncode, code, text)


class BaseCopies(unittest.TestCase):
    """The reference expects what the base product installs. A fixed list (the
    jail only) failed every reference once the base installed the VMM copy too
    (run 49678588567: profile=1 tree=2 on both arches). Since the signed door
    the list is read only from a v1 base; V1_INSTALL is the last v1 list."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.install = Path(tmp.name) / 'install.rs'
        self.install.write_text(V1_INSTALL)

    @staticmethod
    def copies():
        # An independent read of the product's list: the name of each entry.
        block = re.search(r'^pub const COPIES: \[InstalledCopy; (\d+)\] = \[\n(.*?)^\];$', V1_INSTALL, re.M | re.S)
        names = re.findall(r'^ +name: "([^"]+)",$', block.group(2), re.M)
        assert len(names) == int(block.group(1)), names
        return names

    @staticmethod
    def s1_for(s0, names, launcher, raw):
        """S1 as a root step that installs `names` leaves it."""
        import hashlib
        texts = {'iii-jail': JAIL_TEXT, 'iii-sealed-vmm': VMM_TEXT}
        lines = s0.read_text().splitlines() + ['tree d 0:0 755 - /usr/local/libexec/iii -']
        for name, sha in zip(names, raw, strict=True):
            lines += [f'profile {name} unconfined {sha}',
                      f'tree f 0:0 644 1 /etc/apparmor.d/{name} {hashlib.sha256(texts[name].encode()).hexdigest()}',
                      f'tree f 0:0 755 1 /usr/local/libexec/iii/{name} {launcher}']
        return ''.join(line + '\n' for line in sorted(lines, key=lambda x: x.encode()))

    def test_the_controller_reads_the_copies_of_the_base_tree(self):
        driver = DRIVER.read_text()
        kind = ('base_kind=v1 pt_base_copies=\'\' pt_kind=\'\'\n'
                'if [[ -f $trusted/sandbox-libkrun/crates/iii-door/EPOCH && ! -L $trusted/sandbox-libkrun/crates/iii-door/EPOCH ]]; '
                'then base_kind=door; fi\n')
        line = ('if [[ $base_kind == v1 ]]; then pt_base_copies=$(pt_product_names '
                '"$trusted/sandbox-libkrun/crates/iii-init/src/jail/install.rs"); fi\n')
        self.assertEqual(driver.count(line), 1)
        self.assertEqual(driver.count('pt_base_copies'), 2)
        # Both roles, after the tighten and before any package, image or unit.
        order = ['trap ', 'pt_tighten\n', 'stage=base-copies\n' + kind + line, 'apt-get update -qq', 'pt_unit peer']
        positions = [driver.index(s) for s in order]
        self.assertEqual(positions, sorted(positions))
        r = grant('pt_product_names "$1"', self.install)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, ' '.join(self.copies()) + '\n', ''))
        self.assertEqual(self.copies(), ['iii-jail', 'iii-sealed-vmm'])

    def test_the_reference_accepts_exactly_what_this_tree_installs(self):
        names, launcher = self.copies(), 'a' * 64
        raw = [c * 64 for c in 'bcdef'[:len(names)]]
        with tempfile.TemporaryDirectory() as tmp:
            s0, s1 = Path(tmp) / 's0', Path(tmp) / 's1'
            s0.write_text('profile other enforce ' + 'd' * 64 + '\ntree d 0:0 755 - /etc/apparmor.d -\n')
            s1.write_text(self.s1_for(s0, names, launcher, raw))
            r = grant('pt_base_copies=$(pt_product_names "$1"); shift; pt_effects_check reference "$@"',
                      self.install, s0, s1, launcher, *raw)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, 'Platform root step effects: exact (reference)\n', ''))

    def test_the_former_jail_only_reference_gives_the_counts_of_the_live_failure(self):
        launcher, raw = 'a' * 64, ['b' * 64, 'c' * 64]
        with tempfile.TemporaryDirectory() as tmp:
            s0, s1 = Path(tmp) / 's0', Path(tmp) / 's1'
            s0.write_text('tree d 0:0 755 - /etc/apparmor.d -\n')
            s1.write_text(self.s1_for(s0, ['iii-jail', 'iii-sealed-vmm'], launcher, raw))
            r = grant('pt_effects_check reference "$@"', s0, s1, launcher, raw[0], base_copies='iii-jail')
            self.assertEqual((r.returncode, r.stderr),
                             (1, 'Platform root step effects: differ; namespace=0 profile=1 value=0 tree=2\n'))
            r = grant('pt_effects_check reference "$@"', s0, s1, launcher, *raw, base_copies='iii-jail iii-sealed-vmm')
            self.assertEqual((r.returncode, r.stdout), (0, 'Platform root step effects: exact (reference)\n'))

    def test_product_names_refuse_a_list_they_cannot_vouch_for(self):
        def source(n, *names, extra=''):
            entries = ''.join(f'    InstalledCopy {{\n        name: "{name}",\n        installed: X,\n    }},\n'
                              for name in names)
            return ("pub struct InstalledCopy {\n    pub name: &'static str,\n}\n\n"
                    f'pub const COPIES: [InstalledCopy; {n}] = [\n{extra}{entries}];\n')
        cases = [
            (source(1, 'iii-jail'), 'iii-jail'),
            (source(2, 'iii-jail', 'iii-sealed-vmm'), 'iii-jail iii-sealed-vmm'),
            (source(2, 'iii-sealed-vmm', 'iii-jail'), 'iii-sealed-vmm iii-jail'),
            (source(3, 'iii-jail', 'iii-sealed-vmm'), None),
            (source(1, 'iii-jail', 'iii-sealed-vmm'), None),
            (source(0), None),
            (source(2, 'iii-jail', 'iii-jail'), None),
            (source(1, 'iii-other'), None),
            (source(2, 'iii-jail', 'iii-sealed-vmm', extra='    #[cfg(target_arch = "x86_64")]\n'), None),
            (source(1, 'iii-jail').replace('];\n', ''), None),
            ('pub const OTHER: [u8; 1] = [\n    1,\n];\n', None),
        ]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'install.rs'
            for text, want in cases:
                with self.subTest(text=text):
                    path.write_text(text)
                    r = grant('pt_product_names "$1"', path)
                    if want is None:
                        self.assertNotEqual(r.returncode, 0)
                        self.assertEqual(r.stdout, '')
                    else:
                        self.assertEqual((r.returncode, r.stdout), (0, want + '\n'))
            # Only the canonical path of a regular file.
            path.write_text(source(1, 'iii-jail'))
            link = Path(tmp) / 'link.rs'
            link.symlink_to(path)
            for bad in (link, f'{tmp}/./install.rs', f'{tmp}/missing.rs', tmp):
                with self.subTest(path=bad):
                    self.assertNotEqual(grant('pt_product_names "$1"', bad).returncode, 0)

    def test_the_vmm_path_control_follows_the_installed_copies(self):
        driver = DRIVER.read_text()
        start = driver.index('# The VMM path has a grant only')
        block = driver[start:driver.index('pt_survivor_control\n', start)]
        stub = 'pt_control() { echo "$1 $2"; }; pt_jail_probe() { echo "$1 $2"; }; role=$1 arch=$2 base=/b jail=/j vmm=/v; '
        both = 'iii-jail iii-sealed-vmm'
        for role, copies, arch, want in [
            ('reference', both, 'x86_64', ['PC3v granted', 'NC7b refused', 'NC7c works', 'NC8 denied']),
            ('reference', both, 'aarch64', ['PC3v granted', 'NC7b refused', 'NC7c works']),
            ('reference', 'iii-jail', 'aarch64', ['NC2w denied', 'NC7b refused', 'NC7c works']),
            ('candidate', 'iii-jail', 'x86_64', ['PC3v granted']),
        ]:
            with self.subTest(role=role, copies=copies, arch=arch):
                r = grant(stub + block, role, arch, base_copies=copies)
                self.assertEqual((r.returncode, r.stdout.splitlines(), r.stderr), (0, want, ''))
        # A reference without the base's list runs no control.
        r = grant(stub + block, 'reference', 'x86_64')
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout, '')


class GrantEffects(unittest.TestCase):
    def test_profile_texts_are_the_reviewed_constants(self):
        for name, text in (('iii-jail', JAIL_TEXT), ('iii-sealed-vmm', VMM_TEXT)):
            with self.subTest(name=name):
                r = grant('pt_profile_text "$1"', name)
                self.assertEqual((r.returncode, r.stdout, r.stderr), (0, text, ''))
        self.assertNotEqual(grant('pt_profile_text other').returncode, 0)
        # The reference expects the base product's copies; never a default.
        self.assertNotEqual(grant('pt_expected_names reference').returncode, 0)
        self.assertNotEqual(grant('pt_expected_names reference', base_copies='').returncode, 0)
        for copies in ('iii-jail', 'iii-jail iii-sealed-vmm'):
            self.assertEqual(grant('pt_expected_names reference', base_copies=copies).stdout, copies + '\n')
        self.assertEqual(grant('pt_expected_names candidate').stdout, 'iii-jail iii-sealed-vmm\n')
        self.assertNotEqual(grant('pt_expected_names other').returncode, 0)
        # A door installs one profile in both roles; no kind, no names.
        for role in ('reference', 'candidate'):
            self.assertEqual(grant('pt_expected_names "$1"', role, kind='door').stdout, 'iii-door\n')
            self.assertEqual(grant('pt_expected_names "$1"', role, kind='door', base_copies='iii-jail').stdout,
                             'iii-door\n')
            self.assertNotEqual(grant('pt_expected_names "$1"', role, kind=None).returncode, 0)
            self.assertNotEqual(grant('pt_expected_names "$1"', role, kind='other').returncode, 0)
        r = grant('pt_profile_text iii-door')
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, DOOR_TEXT, ''))

    @unittest.skipUnless(DOOR_PATHS.exists(), 'a tree without the signed door')
    def test_the_door_text_is_the_products_profile_text(self):
        source = DOOR_PATHS.read_text()
        literal = re.search(r'pub const PROFILE_TEXT: &str = "\\\n(.*?)";\n', source, re.S).group(1)
        self.assertEqual(literal, DOOR_TEXT)

    def test_expected_s1_adds_exactly_the_reviewed_files_and_profiles(self):
        import hashlib
        launcher, raw = 'a' * 64, ['b' * 64, 'c' * 64]
        with tempfile.TemporaryDirectory() as tmp:
            s0 = Path(tmp) / 's0'
            s0.write_text('profile other enforce ' + 'd' * 64 + '\ntree d 0:0 755 - /etc/apparmor.d -\n'
                          'tree d 0:0 755 - /usr/local/libexec -\nvalue /proc/sys/kernel/x 1\n')
            for role, names in (('reference', ['iii-jail']), ('reference', ['iii-jail', 'iii-sealed-vmm']),
                                ('candidate', ['iii-jail', 'iii-sealed-vmm'])):
                with self.subTest(role=role, names=names):
                    r = grant('pt_expected_s1 "$@"', role, s0, launcher, *raw[:len(names)], base_copies=' '.join(names))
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
                    self.assertNotEqual(grant('pt_expected_s1 "$@"', *args, base_copies='iii-jail').returncode, 0)

    def test_effect_diff_prints_only_fixed_counts(self):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / 'a', Path(tmp) / 'b'
            a.write_text('profile private-name enforce -\nvalue /x 1\ntree f 0:0 644 1 /etc/apparmor.d/p -\n')
            b.write_text('profile private-name complain -\nvalue /x 1\ntree f 0:0 644 1 /etc/apparmor.d/p -\n'
                         'tree f 0:0 644 1 /etc/apparmor.d/local/iii-jail -\n')
            r = grant('pt_effects_diff "$1" "$2"', a, b)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, 'namespace=0 profile=2 value=0 tree=1\n', ''))
            r = grant('pt_effects_diff "$1" "$2"', a, a)
            self.assertEqual(r.stdout, 'namespace=0 profile=0 value=0 tree=0\n')

    def test_policy_inventory_covers_every_namespace_and_child_profile(self):
        with tempfile.TemporaryDirectory() as tmp:
            pol = Path(tmp) / 'policy'

            def profile(path, name, mode, sha=None):
                d = pol / path
                d.mkdir(parents=True)
                (d / 'name').write_text(name + '\n')
                (d / 'mode').write_text(mode + '\n')
                if sha:
                    (d / 'raw_sha256').write_text(sha + '\n')
            profile('profiles/a.1', 'a', 'enforce', '1' * 64)
            profile('profiles/a.1/profiles/hat.2', 'hat', 'complain', '2' * 64)
            profile('profiles/.hidden.3', '.hidden', 'unconfined')
            profile('namespaces/ns1/profiles/p.4', 'p', 'enforce', '4' * 64)
            profile('namespaces/ns1/namespaces/ns2/profiles/q.5', 'q', 'kill', '5' * 64)
            (pol / 'namespaces/empty').mkdir(parents=True)
            (pol / 'raw_data/1').mkdir(parents=True)
            r = grant('pt_policy "$1" "" ""', pol)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(sorted(r.stdout.splitlines()), sorted([
                'profile a enforce ' + '1' * 64, 'profile a//hat complain ' + '2' * 64,
                'profile .hidden unconfined -', 'namespace :ns1:', 'profile :ns1:p enforce ' + '4' * 64,
                'namespace :ns1//ns2:', 'profile :ns1//ns2:q kill ' + '5' * 64, 'namespace :empty:']))
            # An unlistable namespace or an unreadable profile stops the inventory.
            ns2 = pol / 'namespaces/ns1/namespaces'
            ns2.chmod(0)
            try:
                self.assertNotEqual(grant('pt_policy "$1" "" "" > /dev/null', pol).returncode, 0)
            finally:
                ns2.chmod(0o755)
            self.assertEqual(grant('pt_policy "$1" "" "" > /dev/null', pol).returncode, 0)
            (pol / 'profiles/a.1/mode').unlink()
            self.assertNotEqual(grant('pt_policy "$1" "" "" > /dev/null', pol).returncode, 0)

    def test_an_extra_profile_in_any_namespace_fails_the_effects_check(self):
        launcher, raw = 'a' * 64, 'b' * 64
        with tempfile.TemporaryDirectory() as tmp:
            s0, s1 = Path(tmp) / 's0', Path(tmp) / 's1'
            s0.write_text('namespace :glycin:\nprofile :glycin:bwrap enforce ' + 'c' * 64 + '\n')
            exact = grant('pt_expected_s1 "$@"', 'reference', s0, launcher, raw, base_copies='iii-jail').stdout
            s1.write_text(exact)
            r = grant('pt_effects_check "$@"', 'reference', s0, s1, launcher, raw, base_copies='iii-jail')
            self.assertEqual((r.returncode, r.stdout), (0, 'Platform root step effects: exact (reference)\n'))
            for extra, counts in [('profile :glycin:extra unconfined ' + 'd' * 64, 'namespace=0 profile=1'),
                                  ('namespace :new:', 'namespace=1 profile=0'),
                                  ('profile iii-jail//hat unconfined -', 'namespace=0 profile=1')]:
                with self.subTest(extra=extra):
                    lines = sorted(exact.splitlines() + [extra], key=lambda x: x.encode())
                    s1.write_text('\n'.join(lines) + '\n')
                    r = grant('pt_effects_check "$@"', 'reference', s0, s1, launcher, raw, base_copies='iii-jail')
                    self.assertEqual(r.returncode, 1)
                    self.assertEqual(r.stderr, f'Platform root step effects: differ; {counts} value=0 tree=0\n')
                    self.assertNotIn('extra', r.stdout + r.stderr)

    def test_tree_records_link_targets_and_quotes_names(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / 'etc'
            (root / 'force-complain').mkdir(parents=True)
            (root / 'usr.sbin.a').write_text('a')
            (root / 'usr.sbin.b').write_text('b')
            link = root / 'force-complain/usr.sbin.a'
            link.symlink_to('../usr.sbin.a')
            (root / 'we\nird').write_text('')
            (root / 'nl').symlink_to('t\n')

            def tree():
                r = grant('pt_tree "$1"', root)
                self.assertEqual(r.returncode, 0, r.stderr)
                return r.stdout.splitlines()
            before = tree()
            self.assertEqual(len(before), 7)
            self.assertIn(f'{root}/force-complain/usr.sbin.a ../usr.sbin.a', ' '.join(before))
            self.assertTrue(any(line.endswith(f"$'{root}/we\\nird' " + 'e3b0c442' + '98fc1c149afbf4c8996fb92427ae41e4'
                                              '649b934ca495991b7852b855') for line in before))
            self.assertTrue(any(line.endswith(f"{root}/nl $'t\\n'") for line in before))
            # A retarget with the same owner, mode and link count changes the line.
            link.unlink()
            link.symlink_to('../usr.sbin.b')
            after = tree()
            self.assertEqual(len(set(before) ^ set(after)), 2)
            # A listing error stops the walk.
            (root / 'force-complain').chmod(0)
            try:
                self.assertNotEqual(grant('pt_tree "$1" > /dev/null', root).returncode, 0)
            finally:
                (root / 'force-complain').chmod(0o755)

    def test_unchanged_links_match_the_expected_state_and_a_retarget_does_not(self):
        launcher, raw = 'a' * 64, 'b' * 64
        link = 'tree l 0:0 777 1 /etc/apparmor.d/force-complain/usr.sbin.sssd /etc/apparmor.d/usr.sbin.sssd'
        with tempfile.TemporaryDirectory() as tmp:
            s0, s1 = Path(tmp) / 's0', Path(tmp) / 's1'
            s0.write_text(link + '\n')
            exact = grant('pt_expected_s1 "$@"', 'reference', s0, launcher, raw, base_copies='iii-jail').stdout
            self.assertIn(link + '\n', exact)
            s1.write_text(exact)
            self.assertEqual(grant('pt_effects_check "$@"', 'reference', s0, s1, launcher, raw, base_copies='iii-jail').returncode, 0)
            s1.write_text(exact.replace(link, link.replace('usr.sbin.sssd /etc', 'usr.sbin.sssd /tmp')))
            r = grant('pt_effects_check "$@"', 'reference', s0, s1, launcher, raw, base_copies='iii-jail')
            self.assertEqual((r.returncode, r.stderr),
                             (1, 'Platform root step effects: differ; namespace=0 profile=0 value=0 tree=2\n'))

    def test_nc9_profile_attaches_to_nothing_in_its_own_namespace(self):
        r = grant('pt_nc9_text')
        self.assertEqual(r.stdout, 'abi <abi/4.0>,\n\nprofile :pt-nc9:pt-nc9-dummy {\n}\n')

    def test_nc9_passes_only_when_the_check_sees_exactly_the_namespace_and_removal_restores_s1(self):
        launcher, raw, sha = 'a' * 64, 'b' * 64, 'c' * 64
        with tempfile.TemporaryDirectory() as tmp:
            s0, s1, nc9, after = (Path(tmp) / n for n in ('s0', 's1', 'nc9', 'after'))
            s0.write_text('value /x 1\n')
            exact = grant('pt_expected_s1 "$@"', 'reference', s0, launcher, raw, base_copies='iii-jail').stdout
            s1.write_text(exact)
            after.write_text(exact)
            # What the kernel shows with the NC9 profile loaded, in snapshot form.
            r = grant('pt_nc9_text > /dev/null; printf "namespace %q\\nprofile %q enforce %s\\n" '
                      '":pt-nc9:" ":pt-nc9:pt-nc9-dummy" "$1"', sha)
            nc9.write_text(''.join(sorted((exact + r.stdout).splitlines(True), key=lambda x: x.encode())))
            seen = grant('pt_effects_check "$@" 2>&1', 'reference', s0, nc9, launcher, raw, base_copies='iii-jail')
            self.assertEqual(seen.returncode, 1)
            message = seen.stdout.rstrip('\n')
            r = grant('pt_nc9_verdict "$@"', 1, message, s1, after, 'yes', nc9)
            self.assertEqual((r.returncode, r.stdout),
                             (0, 'Platform control NC9: new namespace profile seen=yes; removed=yes; passed=true\n'))
            nc9_counts = 'namespace=1 profile=1 value=0 tree=0'
            cases = [
                (0, 'Platform root step effects: exact (reference)', after, 'yes', 'loaded=yes; seen=no; removed=yes; check=exact'),
                (1, 'Platform root step effects: differ; namespace=0 profile=1 value=0 tree=0', after, 'yes',
                 'loaded=yes; seen=no; removed=yes; check=namespace=0 profile=1 value=0 tree=0'),
                (1, 'Platform root step effects: differ; namespace=1 profile=1 value=0 tree=1', after, 'yes',
                 'loaded=yes; seen=no; removed=yes; check=namespace=1 profile=1 value=0 tree=1'),
                (2, message, after, 'yes', f'loaded=yes; seen=no; removed=yes; check={nc9_counts}'),
                (1, message, nc9, 'yes', f'loaded=yes; seen=yes; removed=no; check={nc9_counts}'),
                # The counts alone are not enough: the profile must be seen in its namespace.
                (1, message, after, 'no', f'loaded=no; seen=no; removed=yes; check={nc9_counts}'),
                # Any other output is `other`; it is printed only behind a prefix.
                (1, message + '\n/etc/apparmor.d/x', after, 'yes', 'loaded=yes; seen=no; removed=yes; check=other'),
                (1, '::error::x', after, 'yes', 'loaded=yes; seen=no; removed=yes; check=other'),
            ]
            for status, out, state, loaded, label in cases:
                with self.subTest(label=label, out=out):
                    r = grant('pt_nc9_verdict "$@"', status, out, s1, state, loaded, nc9)
                    self.assertEqual((r.returncode, r.stdout), (1, ''))
                    lines = r.stderr.splitlines()
                    self.assertEqual(lines[0], f'Platform control NC9: new namespace profile {label}; passed=false')
                    changed = 2 if state == nc9 else 0
                    self.assertEqual(lines[1], f'Platform control NC9: check status={status}; '
                                               f'entries changed with the profile=2; after the removal={changed}')
                    self.assertEqual(lines[2:2 + len(out.splitlines())],
                                     [f'Platform control NC9 check output: {x}' for x in out.splitlines()])
                    self.assertEqual([x for x in lines if 'with the profile:' in x],
                                     ['Platform control NC9 with the profile: + namespace :pt-nc9:',
                                      'Platform control NC9 with the profile: + profile :pt-nc9:pt-nc9-dummy'])
                    self.assertTrue(all(x.startswith('Platform control NC9') for x in lines))

    def test_nc9_failure_names_entries_and_prints_the_check_output_safely(self):
        with tempfile.TemporaryDirectory() as tmp:
            s1, nc9, after = (Path(tmp) / n for n in ('s1', 'nc9', 'after'))
            sha, other = 'c' * 64, 'd' * 64
            s1.write_text(f'profile a enforce {sha}\ntree f 0:0 644 1 /etc/apparmor.d/a {sha}\nvalue /proc/sys/x 1\n')
            nc9.write_text(s1.read_text() + 'namespace :pt-nc9:\n')
            after.write_text(f'profile a complain {other}\ntree f 0:0 644 1 /etc/apparmor.d/##[error]b {other}\n'
                             'tree l 0:0 777 1 /etc/apparmor.d/a\\ b /x\\ y\nvalue /proc/sys/x 2\n')
            out = 'line 169: printf: write error: Broken pipe\n\x1b[31m##[error]Platform root step effects: exact (reference)'
            r = grant('pt_nc9_verdict "$@"', 0, out, s1, after, 'yes', nc9)
            self.assertEqual(r.returncode, 1)
            self.assertEqual(r.stderr.splitlines(), [
                'Platform control NC9: new namespace profile loaded=yes; seen=no; removed=no; check=other; passed=false',
                'Platform control NC9: check status=0; entries changed with the profile=1; after the removal=7',
                'Platform control NC9 check output: line 169: printf: write error: Broken pipe',
                'Platform control NC9 check output: ?[31m\\x23\\x23[error]Platform root step effects: exact (reference)',
                'Platform control NC9 with the profile: + namespace :pt-nc9:',
                'Platform control NC9 after the removal: - profile a',
                'Platform control NC9 after the removal: - tree /etc/apparmor.d/a',
                'Platform control NC9 after the removal: - value /proc/sys/x',
                'Platform control NC9 after the removal: + profile a',
                'Platform control NC9 after the removal: + tree /etc/apparmor.d/\\x23\\x23[error]b',
                'Platform control NC9 after the removal: + link /etc/apparmor.d/a\\ b /x\\ y',
                'Platform control NC9 after the removal: + value /proc/sys/x'])
            # Names only: never a hash or a knob's value.
            self.assertNotIn(sha, r.stderr)
            self.assertNotIn(other, r.stderr)
            self.assertNotIn('/proc/sys/x 2', r.stderr)

    def test_the_effects_check_output_is_one_line_when_sigpipe_is_ignored(self):
        # The runner (.NET) ignores SIGPIPE and its children inherit that. cmp
        # stops at NC9's first differing byte; a producer still writing the
        # expected state then printed `write error: Broken pipe` into the
        # check output (run 49639464633: check=other).
        launcher, raw, sha = 'a' * 64, 'b' * 64, 'c' * 64
        with tempfile.TemporaryDirectory() as tmp:
            s0, s1, nc9 = (Path(tmp) / n for n in ('s0', 's1', 'nc9'))
            s0.write_text(''.join(f'profile /p{i:05} enforce {sha}\n' for i in range(9000)))  # Far above a pipe.
            s1.write_text(grant('pt_expected_s1 "$@"', 'reference', s0, launcher, raw, base_copies='iii-jail').stdout)
            nc9.write_text(f'namespace :pt-nc9:\n{s1.read_text()}profile :pt-nc9:pt-nc9-dummy enforce {sha}\n')

            def run(script):
                return subprocess.run(
                    ['/bin/bash', '-c', 'set -euo pipefail; shopt -s inherit_errexit; source "$1"; shift; '
                     'pt_kind=v1; pt_base_copies=iii-jail; ' + script,
                     'test', str(GRANT), 'reference', s0, nc9, launcher, raw], env={'PATH': os.defpath},
                    capture_output=True, text=True, timeout=30, restore_signals=False,
                    preexec_fn=lambda: signal.signal(signal.SIGPIPE, signal.SIG_IGN))
            # Control: the former producer fails under the same conditions.
            old = run('expected=$(pt_expected_s1 "$1" "$2" "${@:4}"); '
                      'out=$({ cmp -s -- <(printf "%s\\n" "$expected") "$3"; } 2>&1) || :; printf "%s" "$out"')
            self.assertIn('write error', old.stdout)
            for _ in range(3):
                r = run('status=0; out=$(pt_effects_check "$@" 2>&1) || status=$?; printf "%s|%s" "$status" "$out"')
                self.assertEqual((r.returncode, r.stdout, r.stderr),
                                 (0, '1|Platform root step effects: differ; namespace=1 profile=1 value=0 tree=0', ''))

    def test_nc9_requires_its_profile_in_the_namespace_with_a_bounded_wait(self):
        with tempfile.TemporaryDirectory() as tmp:
            ns = Path(tmp) / 'pt-nc9'
            (ns / 'profiles').mkdir(parents=True)
            stub = 'n=0; sleep() { n=$((n + 1)); printf "sleep %s\\n" "$1" >&2; }; '
            # Missing: 20 checks, 19 waits of 0.1 s, then a failure.
            r = grant(stub + 'pt_nc9_loaded "$1"', ns)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (1, '', 'sleep 0.1\n' * 19))
            # Another name, or a child profile, is not NC9's profile.
            for name in ('other', 'pt-nc9-dummy//child', 'pt-nc9-dummyx'):
                with self.subTest(name=name):
                    d = ns / 'profiles' / 'x.1'
                    d.mkdir(exist_ok=True)
                    (d / 'name').write_text(name + '\n')
                    self.assertEqual(grant(stub + 'pt_nc9_loaded "$1"', ns).returncode, 1)
            # Visible at once: one check, no wait.
            (ns / 'profiles' / 'x.1' / 'name').write_text('pt-nc9-dummy\n')
            r = grant(stub + 'pt_nc9_loaded "$1"', ns)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, '1\n', ''))
            # Visible late: it appears during the first wait.
            (ns / 'profiles' / 'x.1' / 'name').unlink()
            r = subprocess.run(['/bin/bash', '-c', 'set -euo pipefail; source "$1"; shift; ns=$1; '
                                'sleep() { install -d "$ns/profiles/pt-nc9-dummy.7"; '
                                'printf "pt-nc9-dummy\\n" > "$ns/profiles/pt-nc9-dummy.7/name"; }; pt_nc9_loaded "$ns"',
                                'test', str(GRANT), str(ns)], env={'PATH': os.defpath}, capture_output=True, text=True,
                               timeout=10)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, '2\n', ''))

    def test_the_inventory_after_the_last_unit_must_equal_s1(self):
        with tempfile.TemporaryDirectory() as tmp:
            s1, s2 = Path(tmp) / 's1', Path(tmp) / 's2'
            s1.write_text('profile iii-jail unconfined ' + 'a' * 64 + '\nvalue /x 1\n')
            s2.write_text(s1.read_text())
            r = grant('pt_effects_same "$1" "$2"', s1, s2)
            self.assertEqual((r.returncode, r.stdout), (0, 'Platform effects after the last unit: unchanged\n'))
            s2.write_text(s1.read_text().replace('value /x 1', 'value /x 0'))
            r = grant('pt_effects_same "$1" "$2"', s1, s2)
            self.assertEqual(r.returncode, 1)
            self.assertEqual(r.stderr, 'Platform effects after the last unit: changed; namespace=0 profile=0 value=2 tree=0\n')

    def test_new_cgroups_and_transient_units_since_the_baseline_are_counted(self):
        with tempfile.TemporaryDirectory() as tmp:
            cg, proc, run, b0 = (Path(tmp) / n for n in ('cgroup', 'proc', 'run', 'b0'))
            for d in ('system.slice/runner.service', 'system.slice/cron.service', 'init.scope'):
                (cg / d).mkdir(parents=True)
            (run / 'transient').mkdir(parents=True)
            (run / 'transient/session-1.scope').write_text('')
            r = grant('pt_baseline "$@"', b0, cg, run)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(b0.read_text().splitlines(), [
                'cgroup /', 'cgroup /init.scope', 'cgroup /system.slice', 'cgroup /system.slice/cron.service',
                'cgroup /system.slice/runner.service', 'transient session-1.scope'])

            def task(pid, path):
                (proc / pid).mkdir(parents=True)
                (proc / pid / 'cgroup').write_text(f'0::{path}\n')
            task('1', '/init.scope')
            task('2', '/')
            task('77', '/system.slice/runner.service')
            task('78', '/system.slice/cron.service')
            r = grant('pt_new_since "$@"', b0, proc, run)
            self.assertEqual((r.returncode, r.stdout), (0, '0 0\n'))
            # A root task in a unit that did not exist, and a new transient unit.
            task('90', '/system.slice/escaped.service')
            task('91', '/system.slice/pt-root-step.service (deleted)')
            (run / 'transient/escaped.service').write_text('')
            (run / 'system.control').mkdir()
            (run / 'system.control/cron.service.d').mkdir()
            r = grant('pt_new_since "$@"', b0, proc, run)
            self.assertEqual((r.returncode, r.stdout), (0, '2 2\n'))
            # A unit that ended and was unloaded leaves nothing.
            (run / 'transient/session-1.scope').unlink()
            for n in ('90', '91'):
                (proc / n / 'cgroup').unlink()
                (proc / n).rmdir()
            r = grant('pt_new_since "$@"', b0, proc, run)
            self.assertEqual(r.stdout, '0 2\n')

    def test_a_failed_scan_names_every_new_task_and_unit(self):
        with tempfile.TemporaryDirectory() as tmp:
            cg, proc, run, b0 = (Path(tmp) / n for n in ('cgroup', 'proc', 'run', 'b0'))
            (cg / 'system.slice/runner.service').mkdir(parents=True)
            (run / 'transient').mkdir(parents=True)
            self.assertEqual(grant('pt_baseline "$@"', b0, cg, run).returncode, 0)

            def task(pid, path, comm, uid):
                (proc / pid).mkdir(parents=True)
                (proc / pid / 'cgroup').write_text(f'0::{path}\n')
                (proc / pid / 'comm').write_text(comm + '\n')
                (proc / pid / 'status').write_text(f'Name:\t{comm}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n')
                (proc / pid / 'environ').write_text('SECRET=never-read')
                (proc / pid / 'cmdline').write_text('secret-argument')
            task('77', '/system.slice/runner.service', 'Runner.Worker', 1001)
            r = grant('pt_nothing_new "the test" "$@"', b0, proc, run)
            self.assertEqual((r.returncode, r.stdout, r.stderr),
                             (0, 'Platform the test: tasks in new cgroups=0; new transient units=0\n', ''))
            task('90', '/system.slice/host agent.service', 'agent', 0)
            task('91', '/system.slice/pt-control.service (deleted)', 'iii-jail', 27002)
            # A task may rename itself; a newline must not start a log line.
            task('92', '/user.slice/session-3.scope', 'sh\n::error::x', 0)
            (run / 'transient/session-3.scope').write_text('')
            r = grant('pt_nothing_new "the test" "$@"', b0, proc, run)
            self.assertEqual(r.returncode, 1)
            self.assertEqual(r.stdout, 'Platform the test: tasks in new cgroups=3; new transient units=1\n')
            self.assertEqual(r.stderr.splitlines(), [
                r'Platform new since the baseline: task /system.slice/host\ agent.service pid=90 uids=0/0 comm=agent',
                r'Platform new since the baseline: task /system.slice/pt-control.service\ \(deleted\) pid=91 '
                r'uids=27002/27002 comm=iii-jail',
                r"Platform new since the baseline: task /user.slice/session-3.scope pid=92 uids=0/0 comm=$'sh\n::error::x'",
                'Platform new since the baseline: unit transient session-3.scope'])
            self.assertNotIn('never-read', r.stderr)
            self.assertNotIn('secret-argument', r.stderr)
            # The counts come from the same items.
            self.assertEqual(grant('pt_new_since "$@"', b0, proc, run).stdout, '3 1\n')

    def test_a_root_task_of_a_host_service_is_listed_not_counted(self):
        with tempfile.TemporaryDirectory() as tmp:
            cg, proc, run, b0 = (Path(tmp) / n for n in ('cgroup', 'proc', 'run', 'b0'))
            (cg / 'system.slice/runner.service').mkdir(parents=True)
            (run / 'transient').mkdir(parents=True)
            self.assertEqual(grant('pt_baseline "$@"', b0, cg, run).returncode, 0)

            def task(pid, path, comm, uids):
                (proc / pid).mkdir(parents=True)
                (proc / pid / 'cgroup').write_text(f'0::{path}\n')
                (proc / pid / 'comm').write_text(comm + '\n')
                (proc / pid / 'status').write_text(f'Name:\t{comm}\nUid:\t' + '\t'.join(map(str, uids)) + '\n')
            # Seen on GitHub runners: D-Bus starts timedated; the Azure agent runs its log collector.
            task('90', '/system.slice/systemd-timedated.service', 'systemd-timedat', (0, 0, 0, 0))
            task('91', '/azure.slice/azure-walinuxagent.slice/azure-walinuxagent-logcollector.slice/collect-logs.scope',
                 'python3', (0, 0, 0, 0))
            (run / 'transient/collect-logs.scope').write_text('')
            r = grant('pt_nothing_new "the test" "$@"', b0, proc, run)
            self.assertEqual((r.returncode, r.stderr), (0, ''))
            self.assertEqual(r.stdout.splitlines(), [
                'Platform the test: tasks in new cgroups=0; new transient units=0',
                'Platform host service, ignored: /system.slice/systemd-timedated.service comm=systemd-timedat',
                'Platform host service, ignored: /azure.slice/azure-walinuxagent.slice/'
                'azure-walinuxagent-logcollector.slice/collect-logs.scope comm=python3',
                'Platform host service, ignored: unit transient collect-logs.scope'])
            self.assertEqual(grant('pt_new_since "$@"', b0, proc, run).stdout, '0 0\n')
            # Each case that is not a root task of a host service stays fatal.
            fatal = {
                '92': ('/system.slice/escaped.service', (0, 1001, 0, 0)),  # one uid is not 0
                '103': ('/system.slice/setuid.service', (1001, 0, 0, 0)),  # a setuid-root binary
                '104': ('/system.slice/saved.service', (0, 0, 1001, 0)),
                '105': ('/system.slice/fs.service', (0, 0, 0, 1001)),
                '106': ('/system.slice/three.service', (0, 0, 0)),  # a short Uid line
                '107': ('/user.slice/u/system.slice/x.service', (0, 0, 0, 0)),  # not at the top
                '108': ('/system.slice/foo.service/x (deleted)', (0, 0, 0, 0)),
                '109': ('/azure.slice/a.scope (deleted)', (0, 0, 0, 0)),
                '93': ('/system.slice/other.service', (1001, 1001, 1001, 1001)),
                '94': ('/system.slice/pt-accept.service', (0, 0, 0, 0)),  # a platform unit
                '95': ('/system.slice/host.service/pt-x', (0, 0, 0, 0)),  # a platform part below
                '96': ('/azure.slice/pt-y.scope', (0, 0, 0, 0)),
                '97': ('/system.slice/cron.service (deleted)', (0, 0, 0, 0)),
                '98': ('/system.slice/session.scope', (0, 0, 0, 0)),  # not a service
                '99': ('/user.slice/user-0.slice/session-3.scope', (0, 0, 0, 0)),
                '100': ('/azure.slice', (0, 0, 0, 0)),
                '101': ('/system.slice.service', (0, 0, 0, 0)),
            }
            for pid, (path, uids) in fatal.items():
                task(pid, path, 'x', uids)
            (proc / '102').mkdir()  # no status: uids unknown
            (proc / '102' / 'cgroup').write_text('0::/system.slice/unread.service\n')
            (run / 'transient/escaped.service').write_text('')  # no ignored task has this name
            # A root task below a service: its unit is foo.service, not bar.service.
            task('110', '/system.slice/foo.service/bar.service', 'x', (0, 0, 0, 0))
            (run / 'transient/bar.service').write_text('')
            r = grant('pt_nothing_new "the test" "$@"', b0, proc, run)
            self.assertEqual(r.returncode, 1)
            self.assertEqual(r.stdout.splitlines()[0], 'Platform the test: tasks in new cgroups=18; new transient units=2')
            self.assertEqual(len(r.stdout.splitlines()), 5)
            self.assertIn('Platform host service, ignored: /system.slice/foo.service/bar.service comm=x', r.stdout)
            bad = r.stderr.splitlines()
            self.assertEqual(len(bad), 20)
            self.assertFalse([line for line in bad if 'ignored' in line or 'timedated' in line or 'collect-logs' in line])
            self.assertIn('Platform new since the baseline: unit transient escaped.service', bad)
            self.assertIn('Platform new since the baseline: unit transient bar.service', bad)
            self.assertEqual(grant('pt_new_since "$@"', b0, proc, run).stdout, '18 2\n')

    def test_ignored_host_services_are_printed_bounded_and_escaped(self):
        with tempfile.TemporaryDirectory() as tmp:
            cg, proc, run, b0 = (Path(tmp) / n for n in ('cgroup', 'proc', 'run', 'b0'))
            (cg / 'system.slice').mkdir(parents=True)
            (run / 'transient').mkdir(parents=True)
            self.assertEqual(grant('pt_baseline "$@"', b0, cg, run).returncode, 0)
            for n in range(45):
                pid = str(200 + n)
                (proc / pid).mkdir(parents=True)
                (proc / pid / 'cgroup').write_text(f'0::/azure.slice/a{n:02d}.slice/x##[error].scope\n')
                (proc / pid / 'comm').write_text('c\n')
                (proc / pid / 'status').write_text('Uid:\t0\t0\t0\t0\n')
            r = grant('pt_nothing_new "the test" "$@"', b0, proc, run)
            self.assertEqual((r.returncode, r.stderr), (0, ''))
            lines = r.stdout.splitlines()
            self.assertEqual(lines[0], 'Platform the test: tasks in new cgroups=0; new transient units=0')
            self.assertEqual(len(lines), 42)
            self.assertEqual(lines[-1], 'Platform host service, ignored: 5 more')
            self.assertNotIn('##[', r.stdout)
            self.assertIn('\\x23\\x23', lines[1])

    def test_the_scans_read_no_command_line_or_environment(self):
        text = GRANT.read_text()
        for name in ('pt_new_items', 'pt_survivor_items'):
            body = text[text.index(f'{name}() {{'):]
            body = body[:body.index('\n}\n')]
            self.assertNotIn('cmdline', body)
            self.assertNotIn('environ', body)

    def test_offender_lines_are_bounded(self):
        r = grant('seq 45 | pt_bounded "Platform x"')
        lines = r.stdout.splitlines()
        self.assertEqual(lines[:2], ['Platform x: 1', 'Platform x: 2'])
        self.assertEqual(lines[39:], ['Platform x: 40', 'Platform x: 5 more'])
        self.assertEqual(grant('seq 40 | pt_bounded "Platform x"').stdout.splitlines()[-1], 'Platform x: 40')
        # The runner parses `##[` anywhere in a line.
        self.assertEqual(grant('printf "a##[error]b\\n" | pt_bounded "Platform x"').stdout, 'Platform x: a\\x23\\x23[error]b\n')

    def test_a_survivor_is_named_with_its_uids_comm_and_cgroup(self):
        with tempfile.TemporaryDirectory() as tmp:
            proc = Path(tmp) / 'proc'

            def thread(pid, tid, uids, comm, path):
                d = proc / pid / 'task' / tid
                d.mkdir(parents=True)
                d.joinpath('status').write_text('Uid:\t' + '\t'.join(map(str, uids)) + '\n')
                d.joinpath('comm').write_text(comm + '\n')
                d.joinpath('cgroup').write_text(f'0::{path}\n')
            thread('10', '10', (0, 0, 0, 0), 'systemd', '/init.scope')
            # Matched by the saved UID only, after a setuid back to root.
            thread('20', '21', (0, 0, 27002, 0), 'fusermount3', '/system.slice/pt-accept.service')
            r = grant('pt_no_survivors "after the test" 27000 27002 "$1"', proc)
            self.assertEqual(r.returncode, 1)
            self.assertEqual(r.stdout, 'Platform survivors after the test: 1\n')
            self.assertEqual(r.stderr, 'Platform survivor: pid=20 tid=21 uids=0/0/27002/0 comm=fusermount3 '
                                       'cgroup=/system.slice/pt-accept.service\n')
            self.assertEqual(grant('pt_survivors 27002 "$1"', proc).stdout, '1\n')
            r = grant('pt_no_survivors "after the test" 27001 "$1"', proc)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, 'Platform survivors after the test: 0\n', ''))
            self.assertNotEqual(grant('pt_survivor_items ptaccept "$1"', proc).returncode, 0)

    def test_nc6_names_what_its_scan_still_finds(self):
        text = GRANT.read_text()
        body = text[text.index('pt_survivor_control() {'):]
        body = body[:body.index('\n}\n')]
        self.assertIn("pt_bounded 'Platform survivor' <<< \"$items\" >&2", body)
        self.assertEqual(body.count('pt_survivor_items "$uid"'), 1)

    def test_survivor_scan_counts_tasks_by_any_uid(self):
        own = grant('pt_survivors "$1"', os.getuid())
        self.assertEqual(own.returncode, 0, own.stderr)
        self.assertGreaterEqual(int(own.stdout), 1)
        unused = grant('pt_survivors 4000000000 3999999999')
        self.assertEqual((unused.returncode, unused.stdout), (0, '0\n'))
        self.assertNotEqual(grant('pt_survivors ptaccept').returncode, 0)


if __name__ == '__main__':
    unittest.main()


def driver_block(start, end):
    """The lines of qualify.sh from `start` up to (not including) `end`."""
    driver = DRIVER.read_text()
    first = driver.index(start)
    return driver[first:driver.index(end, first)]


class DoorRootStep(unittest.TestCase):
    """The signed door's root step (pt_kind=door): `iii-door install
    --trust-key` with a key the controller makes, one profile, the door 0711
    and its trust file 0644, signatures beside the candidate's binaries."""

    def test_expected_s1_adds_the_door_its_trust_file_and_one_profile(self):
        import hashlib
        door, trust, raw = 'a' * 64, 'e' * 64, 'b' * 64
        with tempfile.TemporaryDirectory() as tmp:
            s0 = Path(tmp) / 's0'
            s0.write_text('profile other enforce ' + 'd' * 64 + '\ntree d 0:0 755 - /etc/apparmor.d -\n')
            for role in ('reference', 'candidate'):
                with self.subTest(role=role):
                    r = grant('pt_expected_s1 "$@"', role, s0, door, trust, raw, kind='door')
                    self.assertEqual(r.returncode, 0, r.stderr)
                    added = sorted(set(r.stdout.splitlines()) - set(s0.read_text().splitlines()))
                    self.assertEqual(added, sorted([
                        'tree d 0:0 755 - /usr/local/libexec/iii -',
                        f'tree f 0:0 644 1 /usr/local/libexec/iii/iii-door.trust {trust}',
                        f'profile iii-door unconfined {raw}',
                        f'tree f 0:0 644 1 /etc/apparmor.d/iii-door {hashlib.sha256(DOOR_TEXT.encode()).hexdigest()}',
                        f'tree f 0:0 711 1 /usr/local/libexec/iii/iii-door {door}',
                    ]))
            # The trust hash and one compiled hash, both hex digests; nothing more.
            for args in ((door,), (door, trust), (door, raw, trust, raw), (door, 'x' * 64, raw), (door, trust, 'B' * 64)):
                with self.subTest(args=len(args)):
                    self.assertNotEqual(grant('pt_expected_s1 "$@"', 'candidate', s0, *args, kind='door').returncode, 0)

    @unittest.skipUnless(VECTORS.exists(), 'a tree without the signed door')
    def test_the_inline_vector_is_the_crates(self):
        for name, data in VECTOR.items():
            with self.subTest(name=name):
                self.assertEqual((VECTORS / name).read_bytes(), data)

    def test_the_signature_is_the_crates_vector_byte_for_byte(self):
        with tempfile.TemporaryDirectory() as tmp:
            vectors = Path(tmp) / 'vectors'
            vectors.mkdir()
            for name, data in VECTOR.items():
                (vectors / name).write_bytes(data)
            key = Path(tmp) / 'key'
            key.mkdir()
            (key / 'key.pem').write_bytes(VECTOR['test-only-key.pem'])
            # The id as pt_door_key derives it from the public key.
            r = grant('pt_hex_bytes "$(tr -d "\\n" < "$1")" | sha256sum | cut -c1-16', vectors / 'test-only-key.pub')
            self.assertEqual(r.stdout, '30e136a4bc5601f4\n')
            (key / 'key.id').write_text(r.stdout)
            out = Path(tmp) / 'payload.iii-sig'
            r = grant('pt_door_sign "$@"', key, vectors / 'payload', 'jail', 'x86_64', '1', out)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(out.read_bytes(), VECTOR['payload.iii-sig'])
            self.assertEqual(stat.S_IMODE(out.stat().st_mode), 0o444)
            # An existing file or link at the output stops it.
            for existing in (out, Path(tmp) / 'link.iii-sig'):
                if existing != out:
                    existing.symlink_to(Path(tmp) / 'elsewhere')
                with self.subTest(existing=existing.name):
                    r = grant('pt_door_sign "$@"', key, vectors / 'payload', 'jail', 'x86_64', '1', existing)
                    self.assertNotEqual(r.returncode, 0)
            self.assertFalse((Path(tmp) / 'elsewhere').exists())
            self.assertEqual(out.read_bytes(), VECTOR['payload.iii-sig'])
            payload = vectors / 'payload'
            for bad in (('vmm', 'riscv64', '1'), ('root', 'x86_64', '1'), ('jail', 'x86_64', '0'),
                        ('jail', 'x86_64', '01'), ('jail', 'x86_64', '4294967296')):
                with self.subTest(bad=bad):
                    r = grant('pt_door_sign "$@"', key, payload, *bad, Path(tmp) / 'bad.iii-sig')
                    self.assertNotEqual(r.returncode, 0)
                    self.assertFalse((Path(tmp) / 'bad.iii-sig').exists())

    def test_the_key_is_new_root_only_and_in_the_doors_forms(self):
        with tempfile.TemporaryDirectory() as tmp:
            key = Path(tmp) / 'door-key'
            # A group-write umask (the door refuses a group-writable key.pub).
            r = grant('umask 002; pt_door_key "$1"', key)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(stat.S_IMODE(key.stat().st_mode), 0o700)
            self.assertEqual(stat.S_IMODE((key / 'key.pem').stat().st_mode), 0o600)
            for name in ('key.pub', 'key.id'):
                self.assertEqual(stat.S_IMODE((key / name).stat().st_mode), 0o644, name)
            pub, kid = (key / 'key.pub').read_text(), (key / 'key.id').read_text()
            self.assertRegex(pub, r'\A[0-9a-f]{64}\n\Z')
            import hashlib
            self.assertEqual(kid, hashlib.sha256(bytes.fromhex(pub.strip())).hexdigest()[:16] + '\n')
            # One key per job: an existing folder stops it.
            self.assertNotEqual(grant('pt_door_key "$1"', key).returncode, 0)

    def test_the_key_folder_is_below_root_owned_folders_only(self):
        # Without SUDO_USER the door reads --trust-key only below folders that
        # root owns without group or other write; GitHub's runner images make
        # /opt 0777, so the controller takes the write bits away first.
        driver = DRIVER.read_text()
        first = driver_block('if [[ $0 == "$src/qualify.sh" ]]; then\n', '  exec /bin/bash')
        self.assertLess(first.index('  chmod go-w /opt\n'), first.index('  mkdir -m 0755 "$base"\n'))
        self.assertEqual(driver.count('chmod go-w /opt'), 1)
        door = driver_block('  pt_door_key "$base/door-key"\n', '  if [[ $role == candidate ]]')
        self.assertEqual([line for line in door.splitlines() if not line.lstrip().startswith('#')],
                         ['  pt_door_key "$base/door-key"', '  pt_root_chain "$base/door-key"',
                          '  pt_root_chain /usr/local/libexec', '  pt_root_chain /etc/apparmor.d'])
        for path in ('/', '/usr', '/usr/bin'):
            with self.subTest(path=path):
                self.assertEqual(grant('pt_root_chain "$1"', path).returncode, 0)
        with tempfile.TemporaryDirectory() as tmp:
            for path in (tmp, 'usr', '/usr/', '/usr/./bin', '/usr/../usr', '/usr//bin', '', '/no-such-pt-folder'):
                with self.subTest(path=path):
                    self.assertNotEqual(grant('pt_root_chain "$1"', path).returncode, 0)

    def test_the_trust_file_is_one_header_line_and_the_jobs_key(self):
        with tempfile.TemporaryDirectory() as tmp:
            key = Path(tmp) / 'key'
            key.mkdir()
            (key / 'key.pub').write_text('ab' * 32 + '\n')
            (key / 'key.id').write_text('0123456789abcdef\n')
            line = 'key 0123456789abcdef ' + 'ab' * 32
            trust = Path(tmp) / 'iii-door.trust'
            for text, ok in [
                (f'# Written by `iii-door install`.\n{line}\n', True),
                (f'#\n{line}\n', True),
                ('#' + 'x' * 199 + f'\n{line}\n', True),
                ('#' + 'x' * 200 + f'\n{line}\n', False),  # a longer header
                (f'{line}\n', False),  # no header
                (f'# a\n# b\n{line}\n', False),
                (f'# a\n\n{line}\n', False),
                (f'# a\n{line}', False),  # no final LF
                ('# no key\n', False),
                (f'# a\n{line}\n{line}\n', False),
                (f'# a\n{line}\npin jail ' + 'c' * 64 + '\n', False),
                (f'# a\n{line}\nkey fedcba9876543210 ' + 'cd' * 32 + '\n', False),
                (f'# a\n {line}\n', False),
                (f'# a\n{line} \n', False),
                ('# a\nkey 0123456789abcdef ' + 'AB' * 32 + '\n', False),
                (f'# \u00e9\n{line}\n', False),
                (f'# a\t b\n{line}\n', False),
                # Bytes that $( ) or read would drop.
                (f'# a\n{line}\n\n', False),
                (f'# a\n{line}\n\n\n\n', False),
                (f'# a\n{line}\n\0\n', False),
                (f'# a\n{line}\n' + '\0' * 128 + '\n', False),
                (f'#\0 a\n{line}\n', False),
                (f'# a\n\0{line}\n', False),
                (f'# a\n{line}\0\n', False),
            ]:
                with self.subTest(text=text):
                    trust.write_text(text)
                    r = grant('pt_trust_check "$@"', trust, key, kind='door')
                    self.assertEqual(r.returncode == 0, ok, r.stderr)
            # The same result in a UTF-8 locale, where [ -~] would follow collation.
            trust.write_text(f'# Written by `iii-door install`.\n{line}\n')
            for env in ({'LC_ALL': 'en_US.UTF-8'}, {'LANG': 'C.UTF-8'}):
                with self.subTest(env=env):
                    r = subprocess.run(['/bin/bash', '-c', 'set -euo pipefail; source "$1"; shift; pt_kind=door; '
                                        'pt_trust_check "$@"', 'test', str(GRANT), str(trust), str(key)],
                                       env={'PATH': os.defpath, **env}, capture_output=True, text=True, timeout=10)
                    self.assertEqual(r.returncode, 0, r.stderr)
            # A big file, a link or a FIFO stops the check before it reads.
            trust.write_text('# ' + 'x' * 600 + f'\n{line}\n')
            self.assertNotEqual(grant('pt_trust_check "$@"', trust, key, kind='door').returncode, 0)
            trust.unlink()
            trust.symlink_to('/dev/zero')
            self.assertNotEqual(grant('pt_trust_check "$@"', trust, key, kind='door').returncode, 0)
            trust.unlink()
            os.mkfifo(trust)
            self.assertNotEqual(grant('pt_trust_check "$@"', trust, key, kind='door').returncode, 0)

    def kind_block(self, role, base_kind, built, arch='x86_64'):
        block = driver_block('stage=product-kind\n', 'stage=snapshot-before\n')
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            (base / 'adapter').mkdir()
            for name in built:
                (base / 'adapter' / name).write_text('x')
            (base / 'EPOCH').write_text('7\n')
            stub = ('pt_door_key() { echo "key $1"; }; pt_root_chain() { echo "chain $1"; }; '
                    'pt_door_sign() { echo "sign $2 $3 $4 $5 $6"; }; '
                    'rm() { echo "rm $*"; }; pt_snapshot() { :; }; '
                    'role=$1 base_kind=$2 arch=$3 base=$4 r=/r '
                    'jail=/j vmm=/v door=/d trust=/t\n')
            r = subprocess.run(['/bin/bash', '-c', 'set -euo pipefail\n' + stub + block + 'echo "kind $pt_kind"',
                                'k', role, base_kind, arch, base], env={'PATH': os.defpath},
                               capture_output=True, text=True, timeout=10)
            return r.returncode, r.stdout.replace(str(base), '$base').splitlines()

    def test_the_kind_follows_the_build_and_never_goes_back_to_v1(self):
        drop = ['rm -- $base/door-key/key.pem', 'rm -f -- $base/door-key/message $base/door-key/signature']
        door = ['Platform root step: door (candidate)', 'rm -- /r/j /r/v', 'key $base/door-key', 'chain $base/door-key', 'chain /usr/local/libexec', 'chain /etc/apparmor.d',
                'sign $base/adapter/iii-jail jail x86_64 7 /r/infra/iii-jail.iii-sig',
                'sign $base/adapter/adapter vmm x86_64 7 /r/infra/sandbox-libkrun.iii-sig', *drop, 'kind door']
        self.assertEqual(self.kind_block('candidate', 'v1', ['adapter', 'iii-jail', 'iii-door']), (0, door))
        self.assertEqual(self.kind_block('candidate', 'door', ['adapter', 'iii-jail', 'iii-door']), (0, door))
        # aarch64 signs no vmm payload.
        self.assertEqual(self.kind_block('candidate', 'door', ['iii-door'], 'aarch64')[1],
                         ['Platform root step: door (candidate)', 'rm -- /r/j /r/v', 'key $base/door-key', 'chain $base/door-key', 'chain /usr/local/libexec', 'chain /etc/apparmor.d',
                          'sign $base/adapter/iii-jail jail aarch64 7 /r/infra/iii-jail.iii-sig', *drop, 'kind door'])
        self.assertEqual(self.kind_block('candidate', 'v1', ['adapter', 'iii-jail']),
                         (0, ['Platform root step: v1 (candidate)', 'rm -- /r/d /r/t', 'kind v1']))
        # The reference signs nothing (no acceptance run) and must match its base.
        self.assertEqual(self.kind_block('reference', 'door', ['iii-jail', 'iii-door']),
                         (0, ['Platform root step: door (reference)', 'rm -- /r/j /r/v', 'key $base/door-key', 'chain $base/door-key', 'chain /usr/local/libexec', 'chain /etc/apparmor.d', *drop,
                              'kind door']))
        self.assertEqual(self.kind_block('reference', 'v1', ['iii-jail']),
                         (0, ['Platform root step: v1 (reference)', 'rm -- /r/d /r/t', 'kind v1']))
        for role, base_kind, built in (('candidate', 'door', ['iii-jail']), ('reference', 'door', ['iii-jail']),
                                       ('reference', 'v1', ['iii-jail', 'iii-door'])):
            with self.subTest(role=role, base_kind=base_kind, built=built):
                code, out = self.kind_block(role, base_kind, built)
                self.assertNotEqual(code, 0)
                self.assertEqual(out, [])

    def test_the_controls_follow_the_kind(self):
        before = driver_block('stage=controls-before\n', 'stage=baseline\n')
        after = driver_block('stage=controls-after\n', 'pt_survivor_control\n')
        stub = ('pt_control() { echo "$1 $2 $3 $5"; }; pt_jail_probe() { echo "$1 $2"; }; '
                'role=$1 arch=$2 pt_kind=$3 base=/b jail=/j vmm=/v door=/d neutral=/n\n')
        for role, kind, arch, copies, want in [
            ('candidate', 'door', 'x86_64', None,
             ['NC1 denied /n unconfined', 'NC2 denied /d unconfined', 'NC2v denied /d unconfined',
              'PC3 granted /d iii-door', 'NC4 denied /n unconfined', 'NC5 no-grant /n iii-door',
              'PC3v granted /d iii-door']),
            ('reference', 'door', 'x86_64', None,
             ['NC1 denied /n unconfined', 'NC2 denied /d unconfined', 'NC2v denied /d unconfined',
              'PC3 granted /d iii-door', 'NC4 denied /n unconfined', 'NC5 no-grant /n iii-door',
              'PC3v granted /d iii-door', 'NC8 denied /infra/adapter unconfined']),
            ('reference', 'v1', 'aarch64', 'iii-jail iii-sealed-vmm',
             ['NC1 denied /n unconfined', 'NC2 denied /j unconfined', 'NC2v denied /v unconfined', 'NC7a refused',
              'PC3 granted /j iii-jail', 'NC4 denied /n unconfined', 'NC5 no-grant /n iii-jail',
              'PC3v granted /v iii-sealed-vmm', 'NC7b refused', 'NC7c works']),
            ('candidate', 'v1', 'x86_64', None,
             ['NC1 denied /n unconfined', 'NC2 denied /j unconfined', 'NC2v denied /v unconfined',
              'PC3 granted /j iii-jail', 'NC4 denied /n unconfined', 'NC5 no-grant /n iii-jail',
              'PC3v granted /v iii-sealed-vmm']),
        ]:
            with self.subTest(role=role, kind=kind, arch=arch):
                r = grant(stub + before.replace('stage=controls-before\n', '') + after, role, arch, kind,
                          kind=None, base_copies=copies)
                self.assertEqual((r.returncode, r.stdout.splitlines(), r.stderr), (0, want, ''))

    def test_acceptance_binds_the_door_and_its_trust_file(self):
        driver = DRIVER.read_text()
        self.assertIn('door=/usr/local/libexec/iii/iii-door trust=/usr/local/libexec/iii/iii-door.trust\n', driver)
        self.assertIn('  if [[ $pt_kind == door ]]; then\n    accept_props+=(-p "BindReadOnlyPaths=$door $trust")\n'
                      '  else\n    accept_props+=(-p "BindReadOnlyPaths=$jail $vmm")\n  fi\n', driver)

    def test_the_build_gives_the_door_its_epoch_and_the_release_form(self):
        build = (INFRA / 'build.sh').read_text()
        self.assertIn('export III_RELEASE_BUILD=1\n', build)
        # The same rule as the kind check of qualify.sh: a link is not a door.
        self.assertIn('  if [[ -f crates/iii-door/EPOCH && ! -L crates/iii-door/EPOCH ]]; then\n'
                      '    install "$CARGO_TARGET_DIR/$1-unknown-linux-musl/release/iii-door" /out/iii-door\n'
                      '    install -m 0644 crates/iii-door/EPOCH /out/EPOCH\n  fi\n', build)
        self.assertEqual(build.count('door "$1"\n'), 2)
        transfer = (INFRA / 'transfer.py').read_text()
        self.assertIn("DOOR = {'iii-door': (ADAPTER,), 'EPOCH': (BASE + '/',)}\n", transfer)
        self.assertIn("MAX_SIZE = {'EPOCH': 11}\n", transfer)
        self.assertIn("and 0 < s.st_size <= MAX_SIZE.get(name, 2**31)):", transfer)
        self.assertIn("if door not in ([], list(DOOR)):\n            raise ValueError('partial door artifacts')\n",
                      transfer)
