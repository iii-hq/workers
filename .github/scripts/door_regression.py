"""F25 regression for the signed door, on a host that restricts user namespaces.

The v1 root step installed `iii-sealed-vmm`, which ran ANY descriptor it got
with the userns grant (F25a). With the door, an arbitrary program given to
the installed door must be refused, and a payload signed by a trusted key
must run with the grant. Run as the unprivileged CI user after
`door_ci_root_step.sh` (design §9: "an arbitrary binary through the installed
door is refused; a signed payload runs; check matches exec").

    python3 -I door_regression.py --launcher <this build's iii-jail> --key <trusted key.pem> \\
        --epoch <EPOCH> --work <empty folder>

Every case calls the installed door the way any local program can: no_new_privs
set, payloads in memfds made here, signatures made here with openssl. One
line per case; exit 1 when a case differs. Stdlib and openssl only.
"""

from __future__ import annotations

import argparse
import base64
import ctypes
import fcntl
import hashlib
import os
import platform
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

INSTALLED = "/usr/local/libexec/iii/iii-door"
RESTRICT = Path("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
PR_SET_NO_NEW_PRIVS = 38
MFD_EXEC = 0x10  # Linux 6.3+
SEALS = fcntl.F_SEAL_WRITE | fcntl.F_SEAL_GROW | fcntl.F_SEAL_SHRINK | fcntl.F_SEAL_SEAL
E_MACHINE = {"x86_64": 62, "aarch64": 183}
# Exit codes of the door (crates/iii-door/src/error.rs).
EXIT_CHECK, EXIT_PAYLOAD, EXIT_SIGNATURE = 3, 4, 5

# An arbitrary program. If the door ever runs it, it says so, names its
# AppArmor label and tries what the userns restriction takes away: a new user
# namespace that keeps its capabilities (here: a new mount namespace in it).
PROBE_C = r"""
#define _GNU_SOURCE
#include <fcntl.h>
#include <sched.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
static void label(char *out, size_t size) {
    const char *files[] = {"/proc/self/attr/apparmor/current", "/proc/self/attr/current"};
    for (int i = 0; i < 2; i++) {
        int fd = open(files[i], O_RDONLY);
        if (fd < 0) continue;
        ssize_t n = read(fd, out, size - 1);
        close(fd);
        if (n > 0) { out[n] = 0; out[strcspn(out, " \n")] = 0; return; }
    }
    strcpy(out, "?");
}
int main(void) {
    char name[256];
    label(name, sizeof name);
    int caps = unshare(CLONE_NEWUSER) == 0 && unshare(CLONE_NEWNS) == 0;
    printf("PROBE RAN label=%s userns-caps=%s\n", name, caps ? "yes" : "no");
    return caps ? 0 : 1;
}
"""


def native_arch() -> str:
    arch = platform.machine()
    if arch not in E_MACHINE:
        raise SystemExit(f"the door has no arch {arch}")
    return arch


def message(role: str, arch: str, epoch: int, payload: bytes) -> bytes:
    """`"iii-door/v1\\0" role "\\0" arch "\\0" epoch (u32 BE) sha256(payload)`."""
    return (b"iii-door/v1\0" + role.encode() + b"\0" + arch.encode() + b"\0"
            + epoch.to_bytes(4, "big") + hashlib.sha256(payload).digest())


def key_id(pem: Path) -> str:
    public = subprocess.run(["openssl", "pkey", "-in", str(pem), "-pubout", "-outform", "DER"],
                            check=True, capture_output=True).stdout[-32:]
    return hashlib.sha256(public).hexdigest()[:16]


def sign(pem: Path, role: str, arch: str, epoch: int, payload: bytes, work: Path) -> bytes:
    """The `.iii-sig` text for `payload`, signed with `pem` by openssl."""
    (work / "message").write_bytes(message(role, arch, epoch, payload))
    subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", str(pem), "-in", str(work / "message"),
                    "-out", str(work / "signature")], check=True)
    signature = base64.b64encode((work / "signature").read_bytes()).decode()
    return (f"iii-sig v1\nrole {role}\narch {arch}\nepoch {epoch}\nkey {key_id(pem)}\nsig {signature}\n").encode()


def memfd(name: str, data: bytes, *, sealed: bool = True) -> int:
    """A memfd holding `data`; sealed (WRITE|GROW|SHRINK|SEAL) and reopened
    read-only, as the adapter makes its payloads, unless `sealed` is false."""
    try:
        fd = os.memfd_create(name, os.MFD_CLOEXEC | os.MFD_ALLOW_SEALING | MFD_EXEC)
    except OSError:
        fd = os.memfd_create(name, os.MFD_CLOEXEC | os.MFD_ALLOW_SEALING)
    view = memoryview(data)
    while view:
        view = view[os.write(fd, view):]
    if sealed:
        fcntl.fcntl(fd, fcntl.F_ADD_SEALS, SEALS)
    reopened = os.open(f"/proc/self/fd/{fd}", os.O_RDONLY | os.O_CLOEXEC)
    os.close(fd)
    return reopened


def file_fd(path: Path) -> int:
    return os.open(path, os.O_RDONLY | os.O_CLOEXEC)


def foreign(elf: bytes) -> bytes:
    """The same ELF with the other arch's e_machine (review H3)."""
    other = next(m for a, m in E_MACHINE.items() if a != native_arch())
    return elf[:18] + other.to_bytes(2, "little") + elf[20:]


_libc = ctypes.CDLL(None, use_errno=True)


def no_new_privs() -> None:
    if _libc.prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0:
        os._exit(120)


@dataclass
class Case:
    name: str
    role: str
    payload: int
    signature: int | None
    mode: list[str]
    exit: int
    token: str | None = None
    stdout: str | None = None
    check: bool = False


def run(case: Case, door: str = INSTALLED) -> tuple[bool, str]:
    sig = "-" if case.signature is None else str(case.signature)
    if case.check:
        argv = [door, "v1", "check", case.role, str(case.payload), sig]
    else:
        argv = [door, "v1", case.role, str(case.payload), sig, "--", *case.mode]
    env = {} if case.role == "vmm" else {"PATH": "/usr/bin:/bin"}
    passed = tuple(fd for fd in (case.payload, case.signature) if fd is not None)
    done = subprocess.run(argv, env=env, pass_fds=passed, preexec_fn=no_new_privs,
                          capture_output=True, text=True, timeout=60)
    token = None
    first = done.stderr.splitlines()[0] if done.stderr else ""
    if first.startswith("iii-door: "):
        token = first.split(": ", 2)[1]
    ok = done.returncode == case.exit and (case.token is None or token == case.token)
    if case.stdout is not None:
        ok = ok and case.stdout in done.stdout
    if case.exit != 0:
        # A refused payload never ran: the probe never printed.
        ok = ok and "PROBE RAN" not in done.stdout
    seen = f"exit {done.returncode}" + (f" {token}" if token else "")
    detail = (done.stdout + done.stderr).strip().replace("\n", " | ")[:300]
    return ok, f"{seen}; {detail}" if detail else seen


def build_probe(work: Path) -> bytes:
    (work / "probe.c").write_text(PROBE_C)
    subprocess.run(["cc", "-static", "-O2", "-o", str(work / "probe"), str(work / "probe.c")], check=True)
    return (work / "probe").read_bytes()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--launcher", type=Path, required=True)
    parser.add_argument("--key", type=Path, required=True)
    parser.add_argument("--epoch", type=int, required=True)
    parser.add_argument("--work", type=Path, required=True)
    args = parser.parse_args(argv)
    arch = native_arch()
    work = args.work
    work.mkdir(parents=True, exist_ok=False)

    # Preconditions: the regression needs a host that restricts user
    # namespaces, and the installed door.
    if RESTRICT.read_text().strip() != "1":
        print(f"{RESTRICT} is not 1: this host does not need the door", file=sys.stderr)
        return 1
    if not os.access(INSTALLED, os.X_OK):
        print(f"{INSTALLED} is not installed: run the root step first", file=sys.stderr)
        return 1

    launcher = args.launcher.read_bytes()
    probe = build_probe(work)
    untrusted = work / "untrusted.pem"
    subprocess.run(["openssl", "genpkey", "-algorithm", "ed25519", "-out", str(untrusted)],
                   check=True, capture_output=True)
    trusted, epoch = args.key, args.epoch

    def sig(text: bytes) -> int:
        return memfd("sig", text)

    jail_sig = sign(trusted, "jail", arch, epoch, launcher, work)
    dirs = iter(work / f"probe-dir-{n}" for n in range(100))

    def probe_mode() -> list[str]:
        return ["probe", "--dir", str(next(dirs))]

    cases = [
        # Refused: nothing but a payload signed for this role, arch and epoch
        # by a trusted key, in a sealed memfd, gets the door's grant.
        Case("an arbitrary static binary, no signature", "jail", memfd("probe", probe), None,
             probe_mode(), EXIT_SIGNATURE, "no-signature"),
        Case("an arbitrary static binary, signed by a key the door does not trust", "jail",
             memfd("probe", probe), sig(sign(untrusted, "jail", arch, epoch, probe, work)),
             probe_mode(), EXIT_SIGNATURE, "unknown-key"),
        Case("an arbitrary static binary with the launcher's signature", "jail", memfd("probe", probe),
             sig(jail_sig), probe_mode(), EXIT_SIGNATURE, "bad-signature"),
        Case("the launcher with a signature for the other arch", "jail", memfd("iii-jail", launcher),
             sig(sign(trusted, "jail", next(a for a in E_MACHINE if a != arch), epoch, launcher, work)),
             probe_mode(), EXIT_SIGNATURE, "sig-arch"),
        Case("the launcher with a signature below the door's epoch", "jail", memfd("iii-jail", launcher),
             sig(sign(trusted, "jail", arch, 0, launcher, work)), probe_mode(), EXIT_SIGNATURE, "epoch"),
        Case("a foreign-arch ELF signed by the trusted key (H3)", "jail", memfd("foreign", foreign(probe)),
             sig(sign(trusted, "jail", arch, epoch, foreign(probe), work)), probe_mode(), EXIT_PAYLOAD,
             "not-native"),
        Case("the launcher in a memfd that is not sealed", "jail", memfd("iii-jail", launcher, sealed=False),
             sig(jail_sig), probe_mode(), EXIT_PAYLOAD, "not-sealed"),
        Case("the launcher as a regular file", "jail", file_fd(args.launcher), sig(jail_sig),
             probe_mode(), EXIT_PAYLOAD, "not-sealed"),
        Case("check: an arbitrary static binary, no signature", "jail", memfd("probe", probe), None, [],
             EXIT_CHECK, "no-signature", check=True),
        # Admitted: the signed launcher runs with the grant (its probe makes
        # every namespace it needs), and so does any payload the trusted key signs.
        Case("check: the signed launcher", "jail", memfd("iii-jail", launcher), sig(jail_sig), [], 0, check=True),
        Case("the signed launcher's probe", "jail", memfd("iii-jail", launcher), sig(jail_sig), probe_mode(), 0),
        Case("the probe signed by the trusted key", "jail", memfd("probe", probe),
             sig(sign(trusted, "jail", arch, epoch, probe, work)), probe_mode(), 0,
             stdout="PROBE RAN label=iii-door userns-caps=yes"),
    ]
    if arch == "x86_64":
        # F25a itself: the VMM role, the v1 helper's job, with an arbitrary binary.
        cases += [
            Case("F25a: an arbitrary static binary as the VMM payload", "vmm", memfd("probe", probe), None,
                 ["__sealed-vmm"], EXIT_SIGNATURE, "no-signature"),
            Case("the launcher's signature for the VMM role", "vmm", memfd("iii-jail", launcher), sig(jail_sig),
                 ["__sealed-vmm"], EXIT_SIGNATURE, "sig-role"),
        ]

    failed = 0
    # The baseline: without the door the probe gets no capable user namespace.
    direct = subprocess.run([str(work / "probe")], capture_output=True, text=True)
    ok = direct.returncode == 1 and "userns-caps=no" in direct.stdout
    failed += not ok
    print(f"{'ok ' if ok else 'BAD'} the probe run directly gets no capable user namespace: {direct.stdout.strip()}")
    for case in cases:
        ok, seen = run(case)
        failed += not ok
        expected = f"exit {case.exit}" + (f" {case.token}" if case.token else "")
        print(f"{'ok ' if ok else 'BAD'} {case.name}: expected {expected}; got {seen}")
    print(f"{len(cases) + 1 - failed} of {len(cases) + 1} cases as expected")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
