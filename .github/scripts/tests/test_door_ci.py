"""The signed door in the CI test lanes: door_ci.sh, door_regression.py and
the lanes that call them (design §7, §9 F25)."""

from __future__ import annotations

import os
import platform
import shutil
import stat
import subprocess
import tomllib
from pathlib import Path

import door_regression
import pytest
import yaml

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / ".github" / "scripts" / "door_ci.sh"
VECTORS = ROOT / "sandbox-libkrun" / "crates" / "iii-door" / "tests" / "vectors"
WORKFLOWS = ROOT / ".github" / "workflows"

needs_openssl = pytest.mark.skipif(shutil.which("openssl") is None, reason="needs openssl")


def workflow(name: str) -> dict:
    return yaml.safe_load((WORKFLOWS / name).read_text(encoding="utf-8"))


def run_script(tmp_path: Path, *args: str) -> subprocess.CompletedProcess:
    env = {"PATH": os.environ["PATH"], "RUNNER_TEMP": str(tmp_path), "HOME": str(tmp_path)}
    return subprocess.run(["bash", str(SCRIPT), *args], env=env, capture_output=True, text=True)


def musl_dir(tmp_path: Path) -> Path:
    musl = tmp_path / "musl"
    musl.mkdir()
    shutil.copy(VECTORS / "payload", musl / "iii-jail")
    return musl


def with_test_key(tmp_path: Path) -> None:
    key = tmp_path / "door-ci-key"
    key.mkdir(mode=0o700)
    shutil.copy(VECTORS / "test-only-key.pem", key / "key.pem")


# ── door_ci.sh sign ──────────────────────────────────────────────────────────


@needs_openssl
def test_sign_writes_the_launcher_signature_beside_each_binary(tmp_path: Path) -> None:
    if platform.machine() != "x86_64":
        pytest.skip("the vector is for x86_64")
    with_test_key(tmp_path)
    musl = musl_dir(tmp_path)
    deps, debug = tmp_path / "debug" / "deps", tmp_path / "debug"
    deps.mkdir(parents=True)
    (debug / "sandbox-libkrun").write_bytes(b"the adapter bytes")

    done = run_script(tmp_path, "sign", str(musl), str(deps), str(debug / "sandbox-libkrun"))

    assert done.returncode == 0, done.stderr
    # Role jail, x86_64, epoch 1 (EPOCH), the test-only key: the crate's vector.
    for folder in (deps, debug):
        assert (folder / "iii-jail.iii-sig").read_bytes() == (VECTORS / "payload.iii-sig").read_bytes()
        assert stat.S_IMODE((folder / "iii-jail.iii-sig").stat().st_mode) == 0o644
    vmm = (debug / "sandbox-libkrun.iii-sig").read_text().splitlines()
    assert vmm[:5] == ["iii-sig v1", "role vmm", "arch x86_64", "epoch 1", "key 30e136a4bc5601f4"]
    assert not (deps / "sandbox-libkrun.iii-sig").exists()
    assert sorted(p.name for p in debug.iterdir()) == ["deps", "iii-jail.iii-sig", "sandbox-libkrun", "sandbox-libkrun.iii-sig"]


@needs_openssl
@pytest.mark.parametrize(
    ("args", "message"),
    [
        (["sign", "musl"], "usage:"),
        (["sign", "musl", "missing"], "is not a folder or a file"),
        (["other", "musl", "x"], "usage:"),
        (["install", "musl", "--other"], "usage:"),
    ],
)
def test_the_script_refuses_bad_arguments(tmp_path: Path, args: list[str], message: str) -> None:
    with_test_key(tmp_path)
    musl_dir(tmp_path)
    args = [str(tmp_path / a) if a in ("musl", "missing") else a for a in args]

    done = run_script(tmp_path, *args)

    assert done.returncode != 0
    assert message in done.stderr


def test_sign_needs_the_key_of_install(tmp_path: Path) -> None:
    done = run_script(tmp_path, "sign", str(musl_dir(tmp_path)), str(tmp_path))

    assert done.returncode != 0
    assert "run" in done.stderr and "install" in done.stderr


def test_install_makes_one_key_per_job(tmp_path: Path) -> None:
    with_test_key(tmp_path)

    done = run_script(tmp_path, "install", str(musl_dir(tmp_path)))

    assert done.returncode != 0
    assert "already exists: one install per job" in done.stderr


def test_install_writes_the_key_files_in_the_formats_the_door_reads() -> None:
    text = SCRIPT.read_text(encoding="utf-8")
    assert "openssl genpkey -algorithm ed25519" in text
    assert 'sudo "$musl/iii-door" install --trust-key "$key/key.pub"' in text
    assert "--trust-dev-key" not in text
    assert "(umask 077 && mkdir \"$key\"" in text


@needs_openssl
def test_the_key_formats_match_the_crates_vectors(tmp_path: Path) -> None:
    pem = VECTORS / "test-only-key.pem"
    script = 'raw_hex() { tail -c 32 | od -An -v -tx1 | tr -d " \\n"; echo; }\n'
    public = subprocess.run(
        ["bash", "-c", script + f'openssl pkey -in "{pem}" -pubout -outform DER | raw_hex'],
        capture_output=True, check=True,
    ).stdout
    seed = subprocess.run(
        ["bash", "-c", script + f'openssl pkey -in "{pem}" -outform DER | raw_hex'],
        capture_output=True, check=True,
    ).stdout
    assert public == (VECTORS / "test-only-key.pub").read_bytes()
    assert seed == (VECTORS / "test-only-key").read_bytes()
    assert 'raw_hex() { tail -c 32 | od -An -v -tx1 | tr -d \' \\n\'; echo; }' in SCRIPT.read_text()


# ── door_regression.py ───────────────────────────────────────────────────────


def test_the_regression_builds_the_signed_message_of_the_design() -> None:
    message = door_regression.message("jail", "x86_64", 1, (VECTORS / "payload").read_bytes())
    assert message.hex() == (VECTORS / "payload.message.hex").read_text().strip()


@needs_openssl
def test_the_regression_signs_as_the_vector(tmp_path: Path) -> None:
    text = door_regression.sign(VECTORS / "test-only-key.pem", "jail", "x86_64", 1,
                                (VECTORS / "payload").read_bytes(), tmp_path)
    assert text == (VECTORS / "payload.iii-sig").read_bytes()


@pytest.mark.skipif(not hasattr(os, "memfd_create"), reason="needs memfd_create")
@pytest.mark.parametrize("sealed", [True, False])
def test_the_regression_memfds_are_read_only_and_sealed_as_asked(sealed: bool) -> None:
    import fcntl

    fd = door_regression.memfd("x", b"payload bytes", sealed=sealed)
    try:
        assert os.pread(fd, 100, 0) == b"payload bytes"
        assert fcntl.fcntl(fd, fcntl.F_GETFL) & os.O_ACCMODE == os.O_RDONLY
        seals = fcntl.fcntl(fd, fcntl.F_GET_SEALS)
        assert (seals & door_regression.SEALS == door_regression.SEALS) is sealed
    finally:
        os.close(fd)


def test_a_foreign_elf_differs_only_in_its_machine() -> None:
    if platform.machine() not in door_regression.E_MACHINE:
        pytest.skip("needs x86_64 or aarch64")
    elf = b"\x7fELF" + bytes(14) + door_regression.E_MACHINE[platform.machine()].to_bytes(2, "little") + bytes(44)
    other = door_regression.foreign(elf)
    assert len(other) == len(elf) and other[:18] == elf[:18] and other[20:] == elf[20:]
    assert int.from_bytes(other[18:20], "little") in set(door_regression.E_MACHINE.values()) - {
        door_regression.E_MACHINE[platform.machine()]
    }


def test_the_regression_cases_refuse_every_unsigned_route_and_run_the_signed_ones() -> None:
    text = (ROOT / ".github" / "scripts" / "door_regression.py").read_text()
    for token in ("no-signature", "unknown-key", "bad-signature", "sig-arch", "epoch", "not-native",
                  "not-sealed", "sig-role"):
        assert f'"{token}"' in text, token
    assert 'stdout="PROBE RAN label=iii-door userns-caps=yes"' in text
    assert 'RESTRICT.read_text().strip() != "1"' in text


# ── the lanes ────────────────────────────────────────────────────────────────


def steps_text(job: dict) -> str:
    return "\n".join(s.get("run", "") for s in job["steps"])


@pytest.mark.parametrize(
    ("file", "job", "musl"),
    [
        ("ci.yml", "sandbox-libkrun-vm-linux", "x86_64"),
        ("ci.yml", "sandbox-libkrun-jail-arm", "aarch64"),
        ("_fx-check.yml", "fx-check-jail", "aarch64"),
    ],
)
def test_each_lane_installs_the_door_with_an_ephemeral_key(file: str, job: str, musl: str) -> None:
    text = steps_text(workflow(file)["jobs"][job])
    assert "iii-jail install" not in text
    assert "/usr/local/libexec/iii/iii-jail" not in text
    assert f"door_ci.sh install target/{musl}-unknown-linux-musl/release" in text
    assert f"door_ci.sh sign target/{musl}-unknown-linux-musl/release" in text
    assert text.index("door_ci.sh install") < text.index("door_ci.sh sign")
    assert "IIIDOOR_SIGNING_KEY" not in str(workflow(file)["jobs"][job])


@pytest.mark.parametrize(("job", "musl"), [("sandbox-libkrun-vm-linux", "x86_64"), ("sandbox-libkrun-jail-arm", "aarch64")])
def test_the_linux_lanes_prove_the_f25_regression_after_the_root_step(job: str, musl: str) -> None:
    text = steps_text(workflow("ci.yml")["jobs"][job])
    assert (f"python3 -I ../.github/scripts/door_regression.py --launcher target/{musl}-unknown-linux-musl/release/iii-jail"
            in text)
    assert text.index("door_ci.sh install") < text.index("door_regression.py")
    # The dev builds of the live tests self-sign with the same ephemeral key.
    assert f"door_ci.sh install target/{musl}-unknown-linux-musl/release --dev-key" in text


def test_the_fx_check_jail_lane_runs_a_release_adapter_with_a_signature_file() -> None:
    job = workflow("_fx-check.yml")["jobs"]["fx-check-jail"]
    build = next(s for s in job["steps"] if s.get("name") == "Build the sandbox adapter and the jail launcher")
    assert build["env"]["III_RELEASE_BUILD"] == "1"
    text = steps_text(job)
    # No dev key: only the signature file beside the release adapter admits the launcher.
    assert "--dev-key" not in text
    assert "door_ci.sh sign target/aarch64-unknown-linux-musl/release target/release/sandbox-libkrun" in text



def test_the_vm_lane_runs_the_installed_door_with_the_signed_adapter() -> None:
    job = workflow("ci.yml")["jobs"]["sandbox-libkrun-vm-linux"]
    names = [s.get("name") for s in job["steps"]]
    door = names.index("Door runs the signed VMM through its namespace step")
    build = names.index("Build the adapter")
    assert names.index("Door root step (ephemeral key)") < build < door
    built = job["steps"][build]["run"]
    sign = "door_ci.sh sign target/x86_64-unknown-linux-musl/release target/debug/sandbox-libkrun"
    assert sign in built
    assert built.index("cargo build --locked --features embed-init,embed-libkrunfw") < built.index(sign)
    # The door refuses a payload over 256 MiB: the dev profile strips the
    # adapter's debug info, so a plain debug build is the payload a developer gets.
    cargo = tomllib.loads((ROOT / "sandbox-libkrun/Cargo.toml").read_text(encoding="utf-8"))
    adapter = cargo.get("profile", {}).get("dev", {}).get("package", {}).get("sandbox-libkrun", {})
    assert adapter.get("strip") == "debuginfo", "sandbox-libkrun/Cargo.toml: no dev strip for the adapter"
    run = job["steps"][door]["run"]
    assert "SEALED_TEST_ADAPTER=$PWD/target/debug/sandbox-libkrun" in run
    assert "--features embed-init,embed-libkrunfw,integration-vm --lib" in run
    assert ("--ignored --exact cli::sealed_vm::linux::tests::the_installed_door_runs_the_vmm_through_its_namespace_step"
            in run)
