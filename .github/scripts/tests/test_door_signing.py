"""The signed door's release signing in build.yml (design §7, §12).

The sign job runs inline shell only, so these tests run that shell: each step
script of the workflow file, with fake inputs, stock openssl, jq, tar and
gzip, and a fake `gh`. The signature of the crate's test vector must come out
byte for byte, and the rebuilt archive must be deployment_train's normalized
tar.
"""

from __future__ import annotations

import base64
import gzip
import hashlib
import json
import os
import shutil
import stat
import subprocess
import tarfile
from pathlib import Path

import pytest
import yaml
from deployment_train import normalized_tar

ROOT = Path(__file__).resolve().parents[3]
WORKFLOWS = ROOT / ".github" / "workflows"
VECTORS = ROOT / "sandbox-libkrun" / "crates" / "iii-door" / "tests" / "vectors"
SHA = "c" * 40
DESCRIPTOR = "d" * 64
REPOSITORY = "iii-hq/workers"

pytestmark = pytest.mark.skipif(
    any(shutil.which(tool) is None for tool in ("openssl", "jq", "tar", "gzip", "od")),
    reason="needs openssl, jq, tar, gzip and od",
)


def workflow(name: str) -> dict:
    return yaml.safe_load((WORKFLOWS / name).read_text(encoding="utf-8"))


def step(job: dict, name: str) -> dict:
    return next(s for s in job["steps"] if s.get("name") == name)


def sign_job() -> dict:
    return workflow("build.yml")["jobs"]["sign"]


def run_step(script: str, env: dict[str, str], cwd: Path, path: Path | None = None) -> subprocess.CompletedProcess:
    """The step as the runner starts it: `bash --noprofile --norc -eo pipefail`."""
    search = os.environ["PATH"] if path is None else f"{path}:{os.environ['PATH']}"
    return subprocess.run(
        ["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", script],
        cwd=cwd, env={"PATH": search, "HOME": str(cwd), **env}, capture_output=True, text=True,
    )


def outputs(path: Path) -> dict[str, str]:
    return dict(line.split("=", 1) for line in path.read_text().splitlines())


def elf(machine: int, body: bytes = b"") -> bytes:
    """A 64-byte ELF64 LSB PIE header for `machine`, then `body`."""
    header = b"\x7fELF" + bytes([2, 1, 1]) + bytes(9) + (3).to_bytes(2, "little") + machine.to_bytes(2, "little")
    header += (1).to_bytes(4, "little")
    return header + bytes(64 - len(header)) + body


def vector(name: str) -> bytes:
    return (VECTORS / name).read_bytes()


def key_hex(name: str) -> str:
    return vector(name).decode().removesuffix("\n")


KEY_ID = "30e136a4bc5601f4"  # the crate's test-only key (tests/vectors)
RELEASE_MARKER = b"iii-door-build:release:v1"
DEV_MARKER = b"iii-door-build:dev-self-sign:v1"


# ── structure ────────────────────────────────────────────────────────────────


def test_the_sign_job_is_gated_minimal_and_runs_no_repository_code() -> None:
    build = workflow("build.yml")
    job = build["jobs"]["sign"]
    assert set(job["needs"]) == {"resolve", "build"}
    assert job["if"] == "${{ !cancelled() && !failure() && needs.resolve.outputs.door_sign == 'true' }}"
    assert job["environment"] == "iii-door-signing"
    assert job["permissions"] == {"actions": "read", "contents": "read"}
    assert job["strategy"]["matrix"] == "${{ fromJSON(needs.resolve.outputs.door_matrix) }}"
    # No checkout, no repository script, no build tool, no built binary run:
    # the actions are the two pinned artifact actions.
    uses = [s["uses"].split("@")[0] for s in job["steps"] if "uses" in s]
    assert uses == ["actions/download-artifact", "actions/download-artifact", "actions/upload-artifact"]
    scripts = "\n".join(s.get("run", "") for s in job["steps"])
    for word in ("python", ".github/", "cargo", "./", "source ", "bash ", "sh "):
        assert word not in scripts, word
    for name in ("sandbox-libkrun", "iii-jail", "iii-door"):
        for line in scripts.splitlines():
            assert not line.strip().startswith(f'"$door/{name}"'), line


def test_only_the_signing_step_sees_the_secret() -> None:
    text = (WORKFLOWS / "build.yml").read_text(encoding="utf-8")
    assert text.count("secrets.") == 1
    assert "${{ secrets.IIIDOOR_SIGNING_KEY }}" in text
    sign = step(sign_job(), "Sign the payloads with the release key")
    assert sign["env"]["IIIDOOR_SIGNING_KEY"] == "${{ secrets.IIIDOOR_SIGNING_KEY }}"
    assert "set +x" in sign["run"] and "umask 077" in sign["run"]
    assert "secrets." not in (WORKFLOWS / "_deploy-build.yml").read_text(encoding="utf-8")


def test_assemble_packs_the_signed_archive_in_place_of_the_built_one() -> None:
    jobs = workflow("build.yml")["jobs"]
    assert set(jobs["assemble"]["needs"]) == {"resolve", "build", "sign"}
    assert jobs["assemble"]["if"] == "${{ !cancelled() && !failure() }}"
    assemble = next(s for s in jobs["assemble"]["steps"] if s.get("with", {}).get("pattern"))
    upload = sign_job()["steps"][-1]
    assert upload["with"]["name"] == "release-build-${{ inputs.worker }}-${{ matrix.unit }}"
    assert upload["with"]["overwrite"] is True
    assert assemble["with"]["pattern"] == "release-build-${{ inputs.worker }}-*"
    # The raw payloads never match assemble's pattern.
    unit = workflow("_deploy-build.yml")["jobs"]["build"]
    raw = next(s for s in unit["steps"] if s.get("with", {}).get("name", "").startswith("release-door-"))
    assert raw["if"] == "inputs.door_payloads"
    assert not raw["with"]["name"].startswith("release-build-")
    assert jobs["build"]["with"]["door_payloads"] == (
        "${{ needs.resolve.outputs.door_sign == 'true' && endsWith(matrix.target, '-unknown-linux-gnu') }}"
    )


# ── resolve: which units ─────────────────────────────────────────────────────


MATRIX = {"include": [
    {"unit": "sandbox-libkrun-aarch64-apple-darwin", "kind": "rust-binary", "target": "aarch64-apple-darwin", "runner": "m"},
    {"unit": "sandbox-libkrun-x86_64-unknown-linux-gnu", "kind": "rust-binary", "target": "x86_64-unknown-linux-gnu", "runner": "l"},
    {"unit": "sandbox-libkrun-aarch64-unknown-linux-gnu", "kind": "rust-binary", "target": "aarch64-unknown-linux-gnu", "runner": "l"},
]}


@pytest.mark.parametrize(
    ("worker", "has_door", "units"),
    [
        ("sandbox-libkrun", True, ["sandbox-libkrun-x86_64-unknown-linux-gnu", "sandbox-libkrun-aarch64-unknown-linux-gnu"]),
        ("sandbox-libkrun", False, []),  # a source before the door
        ("state", True, []),
    ],
)
def test_resolve_selects_the_linux_units_of_a_source_with_the_door(
    tmp_path: Path, worker: str, has_door: bool, units: list[str]
) -> None:
    if has_door:
        (tmp_path / "sandbox-libkrun/crates/iii-door").mkdir(parents=True)
        (tmp_path / "sandbox-libkrun/crates/iii-door/EPOCH").write_text("1\n")
    out = tmp_path / "out"
    out.touch()
    script = step(workflow("build.yml")["jobs"]["resolve"], "Select the units the door's sign job signs")["run"]

    done = run_step(script, {"WORKER": worker, "MATRIX": json.dumps(MATRIX), "GITHUB_OUTPUT": str(out)}, tmp_path)

    assert done.returncode == 0, done.stderr
    result = outputs(out)
    assert result["sign"] == ("true" if units else "false")
    assert [row["unit"] for row in json.loads(result["matrix"])["include"]] == units
    assert all(set(row) == {"unit", "target"} for row in json.loads(result["matrix"])["include"])


# ── the build unit's raw payloads ────────────────────────────────────────────


def test_the_build_unit_stages_the_raw_payloads_and_the_native_abi_line(tmp_path: Path) -> None:
    machine = os.uname().machine
    if machine not in ("x86_64", "aarch64"):
        pytest.skip("needs an x86_64 or aarch64 host")
    target = f"{machine}-unknown-linux-gnu"
    musl = tmp_path / f"sandbox-libkrun/target/{machine}-unknown-linux-musl/release"
    musl.mkdir(parents=True)
    (tmp_path / f"sandbox-libkrun/target/{target}/release").mkdir(parents=True)
    (tmp_path / f"sandbox-libkrun/target/{target}/release/sandbox-libkrun").write_bytes(b"adapter")
    (musl / "iii-jail").write_bytes(b"launcher")
    (musl / "iii-door").write_text("#!/bin/sh\n[ \"$1\" = --abi ] && echo 'iii-door 1 rev 1 epoch-min 1 keys -'\n")
    (musl / "iii-door").chmod(0o755)
    script = step(workflow("_deploy-build.yml")["jobs"]["build"], "Stage the door's payloads for the sign job")["run"]

    done = run_step(script, {"TARGET": target}, tmp_path)

    assert done.returncode == 0, done.stderr
    staged = tmp_path / "release-door"
    assert sorted(p.name for p in staged.iterdir()) == ["iii-door", "iii-door.abi", "iii-jail", "sandbox-libkrun"]
    assert (staged / "sandbox-libkrun").read_bytes() == b"adapter"
    assert (staged / "iii-door.abi").read_text() == "iii-door 1 rev 1 epoch-min 1 keys -\n"

    other = "aarch64" if machine == "x86_64" else "x86_64"
    shutil.rmtree(staged)
    shutil.move(str(musl.parent), tmp_path / f"sandbox-libkrun/target/{other}-unknown-linux-musl")
    shutil.move(str(tmp_path / f"sandbox-libkrun/target/{target}"), tmp_path / f"sandbox-libkrun/target/{other}-unknown-linux-gnu")
    done = run_step(script, {"TARGET": f"{other}-unknown-linux-gnu"}, tmp_path)
    assert done.returncode == 0, done.stderr
    # A cross build cannot run its door: no --abi line.
    assert sorted(p.name for p in staged.iterdir()) == ["iii-door", "iii-jail", "sandbox-libkrun"]


# ── sign: the source commit ──────────────────────────────────────────────────


FAKE_GH = r"""#!/bin/bash
# A fake `gh api`: each URL is a file of $FAKE_GH; --jq runs jq -r on it.
set -euo pipefail
[[ $1 == api ]]; shift
filter=''
while (( $# )); do
  case $1 in -H) shift 2;; --jq) filter=$2; shift 2;; *) url=$1; shift;; esac
done
file=$FAKE_GH/$(printf '%s' "$url" | tr '/?=&.' '_____')
[[ -f $file ]] || { echo "gh: Not Found (HTTP 404): $url" >&2; exit 1; }
if [[ -n $filter ]]; then jq -r "$filter" "$file"; else cat "$file"; fi
"""


def fake_gh(tmp_path: Path, responses: dict[str, str]) -> Path:
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    (bin_dir / "gh").write_text(FAKE_GH)
    (bin_dir / "gh").chmod(0o755)
    store = tmp_path / "gh"
    store.mkdir()
    for url, body in responses.items():
        name = url
        for char in "/?=&.":
            name = name.replace(char, "_")
        (store / name).write_text(body)
    return bin_dir


def source_responses(
    status: str = "behind", epoch: str = "1\n", keys: list[dict] | None = None, public: str | None = None
) -> dict[str, str]:
    door = "sandbox-libkrun/crates/iii-door"
    public = key_hex("test-only-key.pub") if public is None else public
    if keys is None:
        keys = [{"type": "file", "name": ".gitkeep"}, {"type": "file", "name": f"release-{KEY_ID}.pub"}]
    return {
        f"repos/{REPOSITORY}/compare/main...{SHA}": json.dumps({"status": status}),
        f"repos/{REPOSITORY}/contents/{door}/EPOCH?ref={SHA}": epoch,
        f"repos/{REPOSITORY}/contents/{door}/keys?ref={SHA}": json.dumps(keys),
        f"repos/{REPOSITORY}/contents/{door}/keys/release-{KEY_ID}.pub?ref={SHA}": public + "\n",
    }


def run_source(tmp_path: Path, responses: dict[str, str], ref: str = "refs/heads/main") -> subprocess.CompletedProcess:
    path = fake_gh(tmp_path, responses)
    out = tmp_path / "out"
    out.touch()
    script = step(sign_job(), "Check the source commit and read its epoch and release key")["run"]
    env = {
        "WORKER": "sandbox-libkrun", "SOURCE_SHA": SHA, "UNIT": "sandbox-libkrun-x86_64-unknown-linux-gnu",
        "GITHUB_REF": ref, "GITHUB_REPOSITORY": REPOSITORY, "GITHUB_OUTPUT": str(out),
        "FAKE_GH": str(tmp_path / "gh"), "GH_TOKEN": "x",
    }
    return run_step(script, env, tmp_path, path)


@pytest.mark.parametrize("status", ["behind", "identical"])
def test_the_source_on_main_gives_its_epoch_and_its_one_release_key(tmp_path: Path, status: str) -> None:
    done = run_source(tmp_path, source_responses(status=status, epoch="7\n"))

    assert done.returncode == 0, done.stderr
    assert outputs(tmp_path / "out") == {"epoch": "7", "key_id": KEY_ID, "public": key_hex("test-only-key.pub")}


@pytest.mark.parametrize(
    ("change", "message"),
    [
        ({"status": "ahead"}, "is not on main"),
        ({"status": "diverged"}, "is not on main"),
        ({"epoch": "0\n"}, "EPOCH is not a decimal u32"),
        ({"epoch": "01\n"}, "EPOCH is not a decimal u32"),
        ({"epoch": "4294967296\n"}, "EPOCH is not a decimal u32"),
        ({"keys": [{"type": "file", "name": ".gitkeep"}]}, "exactly one release-<id>.pub"),
        ({"keys": [{"type": "file", "name": f"release-{KEY_ID}.pub"}, {"type": "file", "name": "release-0000000000000000.pub"}]},
         "exactly one release-<id>.pub"),
        ({"keys": [{"type": "symlink", "name": f"release-{KEY_ID}.pub"}]}, "exactly one release-<id>.pub"),
        ({"keys": [{"type": "file", "name": f"release-{KEY_ID}.pub"}, {"type": "dir", "name": ".gitkeep"}]},
         "exactly one release-<id>.pub"),
        ({"public": "00" * 32}, "is not the key of that id"),
    ],
)
def test_the_sign_job_refuses_a_source_off_main_or_with_bad_door_files(
    tmp_path: Path, change: dict, message: str
) -> None:
    done = run_source(tmp_path, source_responses(**change))

    assert done.returncode != 0
    assert message in done.stdout + done.stderr
    assert (tmp_path / "out").read_text() == ""


def test_the_sign_job_refuses_a_run_that_is_not_of_main(tmp_path: Path) -> None:
    done = run_source(tmp_path, source_responses(), ref="refs/heads/feat/x")

    assert done.returncode != 0
    assert "signs only from a run of main" in done.stdout


# ── sign: the build's outputs ────────────────────────────────────────────────


ARCHES = {"x86_64": 62, "aarch64": 183}


def build_outputs(tmp_path: Path, arch: str, *, abi: str | None = "default", members: list[str] | None = None,
                  adapter: bytes | None = None, machine: int | None = None) -> dict[str, str]:
    """The two artifacts a build unit uploads, as the sign job downloads them."""
    target = f"{arch}-unknown-linux-gnu"
    unit = f"sandbox-libkrun-{target}"
    machine = ARCHES[arch] if machine is None else machine
    door, build, sources = tmp_path / "door", tmp_path / "build", tmp_path / "sources"
    for folder in (door, build, sources):
        folder.mkdir(exist_ok=True)
    raw = elf(machine, b"adapter " + arch.encode() + b"\0" + RELEASE_MARKER + b"\0")
    (door / "sandbox-libkrun").write_bytes(raw)
    (door / "iii-jail").write_bytes(elf(machine, b"launcher"))
    (door / "iii-door").write_bytes(elf(machine, b"door keys " + KEY_ID.encode()))
    if abi == "default":
        abi = f"iii-door 1 rev 1 epoch-min 1 keys {KEY_ID}\n"
    if abi is not None:
        (door / "iii-door.abi").write_text(abi)
    (sources / "sandbox-libkrun").write_bytes(raw if adapter is None else adapter)
    (sources / "sandbox-libkrun").chmod(0o755)
    (sources / "extra").write_bytes(b"x")
    entries = [(sources / name, name) for name in (members or ["sandbox-libkrun"])]
    archive = build / f"{unit}.tar.gz"
    normalized_tar(entries, archive, executables={"sandbox-libkrun"})
    sidecar = build / f"{unit}.sha256"
    sidecar.write_text(f"{hashlib.sha256(archive.read_bytes()).hexdigest()}  {archive.name}\n")
    result = {
        "contract": "release-build-result", "worker": "sandbox-libkrun", "source_sha": SHA,
        "descriptor_sha256": DESCRIPTOR, "unit": unit,
        "artifacts": [
            {"name": archive.name, "role": "binary", "sha256": hashlib.sha256(archive.read_bytes()).hexdigest(),
             "size": archive.stat().st_size},
            {"name": sidecar.name, "role": "checksum", "sha256": hashlib.sha256(sidecar.read_bytes()).hexdigest(),
             "size": sidecar.stat().st_size},
        ],
    }
    (build / "build-result.json").write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    return {
        "WORKER": "sandbox-libkrun", "SOURCE_SHA": SHA, "UNIT": unit, "TARGET": target,
        "DESCRIPTOR_SHA256": DESCRIPTOR, "RUNNER_TEMP": str(tmp_path), "EPOCH": "1", "KEY_ID": KEY_ID,
    }


def run_check(tmp_path: Path, env: dict[str, str]) -> subprocess.CompletedProcess:
    out = tmp_path / "out"
    out.touch()
    script = step(sign_job(), "Check the build's outputs")["run"]
    return run_step(script, {**env, "GITHUB_OUTPUT": str(out)}, tmp_path)


@pytest.mark.parametrize(("arch", "abi"), [("x86_64", "default"), ("aarch64", "default"), ("aarch64", None)])
def test_the_build_outputs_of_each_linux_arch_pass(tmp_path: Path, arch: str, abi: str | None) -> None:
    done = run_check(tmp_path, build_outputs(tmp_path, arch, abi=abi))

    assert done.returncode == 0, done.stdout + done.stderr
    assert outputs(tmp_path / "out") == {"arch": arch}


@pytest.mark.parametrize(
    ("kwargs", "message"),
    [
        ({"members": ["sandbox-libkrun", "extra"]}, "must hold exactly the regular file sandbox-libkrun"),
        ({"members": ["extra"]}, "must hold exactly the regular file sandbox-libkrun"),
        ({"adapter": b"other bytes"}, "the raw adapter differs"),
        ({"machine": 3}, "is not an ELF executable for"),
        ({"abi": None}, "the built door's --abi is not"),  # x86_64: the build ran it
        ({"abi": "iii-door 1 rev 1 epoch-min 1 keys -\n"}, "the built door's --abi is not"),
        ({"abi": f"iii-door 1 rev 1 epoch-min 1 keys {KEY_ID},ffffffffffffffff\n"}, "the built door's --abi is not"),
        ({"abi": f"iii-door 1 rev 1 epoch-min 2 keys {KEY_ID}\n"}, "the built door's --abi is not"),
        ({"abi": f"iii-door 1 rev 1 epoch-min 1 keys {KEY_ID}\nx\n"}, "the built door's --abi is not"),
    ],
)
def test_the_sign_job_refuses_build_outputs_it_did_not_expect(tmp_path: Path, kwargs: dict, message: str) -> None:
    done = run_check(tmp_path, build_outputs(tmp_path, "x86_64", **kwargs))

    assert done.returncode != 0
    assert message in done.stdout


def test_the_sign_job_refuses_a_build_result_of_another_unit_or_commit(tmp_path: Path) -> None:
    env = build_outputs(tmp_path, "x86_64")
    result = json.loads((tmp_path / "build/build-result.json").read_text())
    for field, value in (("unit", "other"), ("source_sha", "e" * 40), ("descriptor_sha256", "f" * 64)):
        changed = {**result, field: value}
        (tmp_path / "build/build-result.json").write_text(json.dumps(changed))
        done = run_check(tmp_path, env)
        assert done.returncode != 0 and "unexpected build-result.json" in done.stdout, field


@pytest.mark.parametrize(
    "markers",
    [b"", DEV_MARKER, RELEASE_MARKER + b"\0" + DEV_MARKER, b"iii-door-build:release:v2"],
)
def test_the_sign_job_refuses_an_adapter_that_is_not_a_release_build(tmp_path: Path, markers: bytes) -> None:
    raw = elf(62, b"adapter\0" + markers + b"\0")
    env = build_outputs(tmp_path, "x86_64", adapter=raw)
    (tmp_path / "door/sandbox-libkrun").write_bytes(raw)

    done = run_check(tmp_path, env)

    assert done.returncode != 0
    assert "the adapter is not a release build" in done.stdout


def test_the_sign_job_refuses_a_door_without_the_key(tmp_path: Path) -> None:
    env = build_outputs(tmp_path, "aarch64", abi=None)
    (tmp_path / "door/iii-door").write_bytes(elf(183, b"no key"))

    done = run_check(tmp_path, env)

    assert done.returncode != 0 and f"lacks key {KEY_ID}" in done.stdout


# ── sign: the signatures ─────────────────────────────────────────────────────


def run_sign(tmp_path: Path, arch: str, payloads: dict[str, bytes], *, seed: str | None = None,
             public: str | None = None, epoch: str = "1") -> subprocess.CompletedProcess:
    door = tmp_path / "door"
    door.mkdir(exist_ok=True)
    for name, data in payloads.items():
        (door / name).write_bytes(data)
    script = step(sign_job(), "Sign the payloads with the release key")["run"]
    env = {
        "IIIDOOR_SIGNING_KEY": key_hex("test-only-key") if seed is None else seed,
        "EPOCH": epoch, "KEY_ID": KEY_ID,
        "PUBLIC": key_hex("test-only-key.pub") if public is None else public,
        "ARCH": arch, "PAYLOADS": str(door), "SIGNED": str(tmp_path / "stage"), "RUNNER_TEMP": str(tmp_path),
    }
    return run_step(script, env, tmp_path)


def test_the_launcher_signature_is_the_crates_test_vector_byte_for_byte(tmp_path: Path) -> None:
    # The vector: role jail, arch x86_64, epoch 1, the test-only key.
    done = run_sign(tmp_path, "x86_64", {"iii-jail": vector("payload"), "sandbox-libkrun": b"adapter"})

    assert done.returncode == 0, done.stderr
    signed = tmp_path / "stage"
    assert (signed / "iii-jail.iii-sig").read_bytes() == vector("payload.iii-sig")
    assert sorted(p.name for p in signed.iterdir()) == ["iii-jail.iii-sig", "sandbox-libkrun.iii-sig"]
    for path in signed.iterdir():
        assert stat.S_IMODE(path.stat().st_mode) == 0o644
    # The key never stays on disk.
    assert not list(tmp_path.glob("door-key.*"))


def verify(tmp_path: Path, message: bytes, signature: bytes) -> bool:
    public = bytes.fromhex("302a300506032b6570032100" + key_hex("test-only-key.pub"))
    (tmp_path / "v.pub").write_bytes(public)
    (tmp_path / "v.msg").write_bytes(message)
    (tmp_path / "v.sig").write_bytes(signature)
    done = subprocess.run(
        ["openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER", "-inkey", str(tmp_path / "v.pub"),
         "-in", str(tmp_path / "v.msg"), "-sigfile", str(tmp_path / "v.sig")],
        capture_output=True,
    )
    return done.returncode == 0


@pytest.mark.parametrize(("arch", "roles"), [("x86_64", ["jail", "vmm"]), ("aarch64", ["jail"])])
def test_each_signature_signs_the_message_of_its_role_arch_and_epoch(tmp_path: Path, arch: str, roles: list[str]) -> None:
    payloads = {"sandbox-libkrun": b"the adapter", "iii-jail": b"the launcher"}
    done = run_sign(tmp_path, arch, payloads, epoch="4294967295")

    assert done.returncode == 0, done.stderr
    files = {"vmm": "sandbox-libkrun", "jail": "iii-jail"}
    assert sorted(p.name for p in (tmp_path / "stage").iterdir()) == sorted(f"{files[r]}.iii-sig" for r in roles)
    for role in roles:
        text = (tmp_path / "stage" / f"{files[role]}.iii-sig").read_text()
        lines = text.split("\n")
        assert lines[:5] == ["iii-sig v1", f"role {role}", f"arch {arch}", "epoch 4294967295", f"key {KEY_ID}"]
        assert lines[6:] == [""] and lines[5].startswith("sig ") and len(lines[5]) == 4 + 88
        signature = base64.b64decode(lines[5][4:], validate=True)
        message = (b"iii-door/v1\0" + role.encode() + b"\0" + arch.encode() + b"\0"
                   + (4294967295).to_bytes(4, "big") + hashlib.sha256(payloads[files[role]]).digest())
        assert verify(tmp_path, message, signature)
        assert not verify(tmp_path, message.replace(arch.encode(), b"x" * len(arch)), signature)


@pytest.mark.parametrize(
    ("seed", "public", "message"),
    [
        ("", None, "IIIDOOR_SIGNING_KEY is not 64 lowercase hex"),
        ("AB" * 32, None, "IIIDOOR_SIGNING_KEY is not 64 lowercase hex"),
        ("ab" * 32, None, "the signing key is not keys/release-"),
        (None, "00" * 32, "the signing key is not keys/release-"),
    ],
)
def test_the_sign_job_refuses_a_key_that_is_not_the_committed_one(
    tmp_path: Path, seed: str | None, public: str | None, message: str
) -> None:
    done = run_sign(tmp_path, "aarch64", {"iii-jail": b"launcher"}, seed=seed, public=public)

    assert done.returncode != 0
    assert message in done.stdout
    assert not (tmp_path / "stage").exists() or not list((tmp_path / "stage").iterdir())
    assert not list(tmp_path.glob("door-key.*"))


# ── sign: the archive ────────────────────────────────────────────────────────


def tar_bytes(archive: Path) -> bytes:
    with gzip.open(archive) as handle:
        return handle.read()


@pytest.mark.parametrize("arch", ["x86_64", "aarch64"])
def test_check_sign_and_rebuild_give_the_normalized_archive_with_the_signatures(tmp_path: Path, arch: str) -> None:
    env = build_outputs(tmp_path, arch)
    assert run_check(tmp_path, env).returncode == 0
    done = run_sign(tmp_path, arch, {})
    assert done.returncode == 0, done.stderr
    script = step(sign_job(), "Rebuild the archive with the signatures beside the binary")["run"]

    done = run_step(script, env, tmp_path)

    assert done.returncode == 0, done.stderr
    out = tmp_path / "signed"
    unit = env["UNIT"]
    archive = out / f"{unit}.tar.gz"
    assert sorted(p.name for p in out.iterdir()) == sorted([archive.name, f"{unit}.sha256", "build-result.json"])
    # The same tar bytes as deployment_train.normalized_tar of the same files.
    entries = [(tmp_path / "door/sandbox-libkrun", "sandbox-libkrun")]
    entries += [(path, path.name) for path in sorted((tmp_path / "stage").glob("*.iii-sig"))]
    normalized_tar(entries, tmp_path / "expected.tar.gz", executables={"sandbox-libkrun"})
    assert tar_bytes(archive) == tar_bytes(tmp_path / "expected.tar.gz")
    with tarfile.open(archive) as members:
        names = [(m.name, m.mode, m.uid, m.gid, m.uname, m.gname, m.mtime) for m in members.getmembers()]
    expected = [("iii-jail.iii-sig", 0o644), ("sandbox-libkrun", 0o755)]
    if arch == "x86_64":
        expected.append(("sandbox-libkrun.iii-sig", 0o644))
    assert names == [(name, mode, 0, 0, "", "", 0) for name, mode in expected]
    header = archive.read_bytes()[:10]
    assert header[4:8] == bytes(4)  # gzip mtime 0
    assert header[3] & 0x08 == 0  # no file name
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    assert (out / f"{unit}.sha256").read_text() == f"{digest}  {archive.name}\n"
    result = json.loads((out / "build-result.json").read_text())
    sidecar = out / f"{unit}.sha256"
    assert result == {
        "contract": "release-build-result", "worker": "sandbox-libkrun", "source_sha": SHA,
        "descriptor_sha256": DESCRIPTOR, "unit": unit,
        "artifacts": [
            {"name": archive.name, "role": "binary", "sha256": digest, "size": archive.stat().st_size},
            {"name": sidecar.name, "role": "checksum", "sha256": hashlib.sha256(sidecar.read_bytes()).hexdigest(),
             "size": sidecar.stat().st_size},
        ],
    }

    # A rerun gives the same bytes (Ed25519 and the archive are deterministic).
    first = archive.read_bytes()
    shutil.rmtree(out)
    shutil.rmtree(tmp_path / "stage")
    assert run_sign(tmp_path, arch, {}).returncode == 0
    assert run_step(script, env, tmp_path).returncode == 0
    assert archive.read_bytes() == first


def test_the_rebuild_refuses_an_unexpected_file_beside_the_signatures(tmp_path: Path) -> None:
    env = build_outputs(tmp_path, "aarch64")
    assert run_sign(tmp_path, "aarch64", {}).returncode == 0
    (tmp_path / "stage" / "extra").write_bytes(b"x")
    script = step(sign_job(), "Rebuild the archive with the signatures beside the binary")["run"]

    done = run_step(script, env, tmp_path)

    assert done.returncode != 0
    assert not (tmp_path / "signed").exists()


def test_the_assembled_signed_archive_unpacks_as_a_prepared_archive(tmp_path: Path) -> None:
    """deployment_interface's extractor (the interface capture) takes the new members."""
    import deployment_interface

    env = build_outputs(tmp_path, "x86_64")
    assert run_check(tmp_path, env).returncode == 0
    assert run_sign(tmp_path, "x86_64", {}).returncode == 0
    script = step(sign_job(), "Rebuild the archive with the signatures beside the binary")["run"]
    assert run_step(script, env, tmp_path).returncode == 0

    deployment_interface.extract_regular_tar(tmp_path / "signed" / f"{env['UNIT']}.tar.gz", tmp_path / "x")

    assert sorted(p.name for p in (tmp_path / "x").iterdir()) == [
        "iii-jail.iii-sig", "sandbox-libkrun", "sandbox-libkrun.iii-sig",
    ]
    assert os.access(tmp_path / "x/sandbox-libkrun", os.X_OK)
    assert not os.access(tmp_path / "x/iii-jail.iii-sig", os.X_OK)
