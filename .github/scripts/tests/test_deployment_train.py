import argparse
import hashlib
import json
import re
import struct
import subprocess
import tarfile
import zipfile
from pathlib import Path

import pytest

import deployment_targets
import deployment_train
from deployment_train import (
    build,
    build_frontends,
    build_oci_layout,
    frontend_metadata,
    glibc_versions,
    matrix,
    normalized_tar,
    normalized_zip,
    select_descriptor,
    verify_prepared,
)

from _test_helpers import GIT_HERMETIC_ENV
from _screenshot_images import png, webp
import worker_screenshots


def seal_descriptor(value: dict) -> dict:
    value.pop("descriptor_sha256", None)
    value["descriptor_sha256"] = hashlib.sha256(deployment_train.canonical_bytes(value)).hexdigest()
    return value


def descriptor(worker: str, source_sha: str, package_manifest_version: str) -> dict:
    return seal_descriptor({
        "contract": "deployment-descriptor",
        "worker": worker,
        "package_manifest_version": package_manifest_version,
        "source_sha": source_sha,
        "deployment_spec_sha256": "1" * 64,
        "public_manifest_sha256": "2" * 64,
        "registry_projection_sha256": "3" * 64,
        "compiler_digest": "4" * 64,
        "source": {"path": worker, "package_manifest": "package.json"},
        "artifact": {
            "kind": "javascript-bundle",
            "workspace_root": ".",
            "runtime": {"name": "node", "version": "22.20.0"},
            "package_manager": {"name": "pnpm", "version": "11.13.1"},
            "lockfile": "pnpm-lock.yaml",
            "install_command": ["true"],
            "build_command": ["true"],
            "include": ["dist/index.mjs"],
        },
        "runtime": {"environment": {}, "resources": {}, "install": "", "start": "node dist/index.mjs"},
        "interface_capture": "required",
        "publish": True,
        "build_units": [{"id": "bundle", "kind": "javascript-bundle"}],
        "registry_projection": {
            "worker_name": worker,
            "type": "bundle",
            "description": "Smoke",
            "license": "Apache-2.0",
            "tags": [],
            "dependencies": [],
            "config": {},
            "experimental": False,
            "readme": "",
        },
    })


def test_verify_descriptor_accepts_json_stringify_integral_float_digest() -> None:
    selected = descriptor("security-scan", "a" * 40, "0.1.3")
    selected["registry_projection"]["config"] = {
        "defaults": {"max_cost_usd": 2.0, "ratio": 0.5},
    }
    selected = seal_descriptor(selected)

    assert deployment_train.verify_descriptor(selected) == selected
    assert b'"max_cost_usd":2' in deployment_train.canonical_bytes(selected)


def rust_descriptor(worker: str, source_sha: str, targets: list[str]) -> dict:
    selected = descriptor(worker, source_sha, "1.0.0-rc.1")
    selected["source"] = {"path": worker, "package_manifest": "Cargo.toml"}
    selected["artifact"] = {
        "kind": "rust-binary",
        "binary": worker,
        "targets": targets,
        "toolchain": {"name": "rust", "version": "1.97.1"},
    }
    selected["runtime"] = {"environment": {}, "resources": {}, "exec": [worker]}
    selected["registry_projection"]["type"] = "binary"
    selected["build_units"] = [
        {"id": f"{worker}-{target}", "kind": "rust-binary", "target": target}
        for target in targets
    ]
    return seal_descriptor(selected)


def test_verify_prepared_checks_inventory_without_executing_worker(tmp_path: Path) -> None:
    selected = descriptor("smoke", "a" * 40, "0.1.0")
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(selected), encoding="utf-8")
    artifact = tmp_path / "smoke.tar.gz"
    artifact.write_bytes(b"prepared bytes")
    inventory = {
        "contract": "prepared-artifacts",
        "worker": "smoke",
        "source_sha": "a" * 40,
        "descriptor_sha256": selected["descriptor_sha256"],
        "artifacts": [{
            "unit": "bundle",
            "name": artifact.name,
            "role": "bundle",
            "sha256": hashlib.sha256(artifact.read_bytes()).hexdigest(),
            "size": artifact.stat().st_size,
        }],
    }
    prepared_path = tmp_path / "prepared-artifacts.json"
    prepared_path.write_text(json.dumps(inventory), encoding="utf-8")

    assert verify_prepared(argparse.Namespace(
        descriptor=descriptor_path,
        prepared=prepared_path,
    )) == 0

    artifact.write_bytes(b"tampered")
    with pytest.raises(SystemExit, match="bytes differ"):
        verify_prepared(argparse.Namespace(descriptor=descriptor_path, prepared=prepared_path))


def test_select_descriptor_preserves_compiler_bytes(tmp_path: Path) -> None:
    source_sha = "a" * 40
    compiler_digest = "b" * 64
    descriptor_dir = tmp_path / "descriptors"
    descriptor_dir.mkdir()
    selected = descriptor("smoke", source_sha, "1.0.0-rc.1")
    digest = selected["descriptor_sha256"]
    descriptor_bytes = (json.dumps(selected, indent=4) + "\n").encode()
    (descriptor_dir / "smoke.json").write_bytes(descriptor_bytes)
    (tmp_path / "deployment-descriptor-index.json").write_text(json.dumps({
        "contract": "deployment-descriptor-index",
        "source_sha": source_sha,
        "compiler": {
            "repository": "iii-hq/workers",
            "commit": "d" * 40,
            "digest": compiler_digest,
        },
        "workers": {"smoke": {
            "path": "descriptors/smoke.json",
            "digest": digest,
            "package_manifest_version": "1.0.0-rc.1",
            "publish": True,
            "deployment_spec_sha256": selected["deployment_spec_sha256"],
            "public_manifest_sha256": selected["public_manifest_sha256"],
            "registry_projection_sha256": selected["registry_projection_sha256"],
        }},
    }), encoding="utf-8")
    output = tmp_path / "selected.json"

    select_descriptor(argparse.Namespace(
        index_dir=tmp_path,
        worker="smoke",
        source_sha=source_sha,
        compiler_digest=compiler_digest,
        descriptor_sha256=digest,
        out=output,
    ))

    assert output.read_bytes() == descriptor_bytes


def test_normalized_tar_preflights_every_include_before_creating_archive(tmp_path: Path) -> None:
    source = tmp_path / "source.txt"
    source.write_text("ok", encoding="utf-8")
    directory = tmp_path / "directory"
    directory.mkdir()
    destination = tmp_path / "artifact.tar.gz"

    with pytest.raises(SystemExit, match="not a regular file"):
        normalized_tar([(source, "source.txt"), (directory, "directory")], destination)

    assert not destination.exists()


def test_normalized_tar_rejects_symlink_includes(tmp_path: Path) -> None:
    source = tmp_path / "source.txt"
    source.write_text("ok", encoding="utf-8")
    link = tmp_path / "link.txt"
    link.symlink_to(source)

    with pytest.raises(SystemExit, match="not a regular file"):
        normalized_tar([(link, "link.txt")], tmp_path / "artifact.tar.gz")


def test_normalized_zip_rejects_symlink_includes(tmp_path: Path) -> None:
    source = tmp_path / "source.exe"
    source.write_bytes(b"binary")
    link = tmp_path / "link.exe"
    link.symlink_to(source)

    with pytest.raises(SystemExit, match="not a regular file"):
        normalized_zip([(link, "worker.exe")], tmp_path / "artifact.zip")


@pytest.mark.parametrize(
    ("target", "archive_name", "member_name"),
    [
        ("x86_64-unknown-linux-gnu", "smoke-x86_64-unknown-linux-gnu.tar.gz", "smoke"),
        ("x86_64-pc-windows-msvc", "smoke-x86_64-pc-windows-msvc.zip", "smoke.exe"),
    ],
)
def test_rust_build_uses_deterministic_target_native_archive(
    tmp_path: Path,
    monkeypatch,
    target: str,
    archive_name: str,
    member_name: str,
) -> None:
    source_sha = "a" * 40
    worker_dir = tmp_path / "smoke"
    worker_dir.mkdir()
    (worker_dir / "Cargo.toml").write_text("[package]\nname='smoke'\nversion='0.1.0'\n", encoding="utf-8")
    binary = worker_dir / "target" / target / "release" / member_name
    binary.parent.mkdir(parents=True)
    binary.write_bytes(b"immutable executable\n")
    binary.chmod(0o755)
    selected = rust_descriptor("smoke", source_sha, [target])
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(selected), encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")
    commands = []
    environments = []

    def fake_run(*command, cwd=None, env=None):
        commands.append((command, cwd))
        environments.append(env)

    monkeypatch.setattr(deployment_train, "run", fake_run)

    outputs = []
    for output_name in ("first", "second"):
        output = tmp_path / output_name
        build(argparse.Namespace(descriptor=descriptor_path, unit=f"smoke-{target}", out=output))
        outputs.append(output)

    first_archive = outputs[0] / archive_name
    second_archive = outputs[1] / archive_name
    assert first_archive.read_bytes() == second_archive.read_bytes()
    checksum_name = archive_name.removesuffix(".tar.gz").removesuffix(".zip") + ".sha256"
    assert (outputs[0] / checksum_name).read_text(encoding="utf-8") == (
        f"{deployment_train.sha256(first_archive)}  {archive_name}\n"
    )
    assert commands == [
        (("cargo", "build", "--release", "--target", target, "--manifest-path", "smoke/Cargo.toml"), None),
        (("cargo", "build", "--release", "--target", target, "--manifest-path", "smoke/Cargo.toml"), None),
    ]
    # A release build: the signed door's dev self-sign stays out of it.
    assert [env["III_RELEASE_BUILD"] for env in environments] == ["1", "1"]

    if archive_name.endswith(".zip"):
        with zipfile.ZipFile(first_archive) as archive:
            assert archive.namelist() == [member_name]
            info = archive.getinfo(member_name)
            assert info.date_time == (1980, 1, 1, 0, 0, 0)
            assert (info.external_attr >> 16) & 0o777 == 0o755
            assert archive.read(member_name) == binary.read_bytes()
    else:
        with tarfile.open(first_archive, mode="r:gz") as archive:
            member = archive.getmember(member_name)
            assert member.mtime == 0
            assert member.uid == member.gid == 0
            assert member.mode == 0o755
            extracted = archive.extractfile(member)
            assert extracted is not None and extracted.read() == binary.read_bytes()


@pytest.mark.parametrize(
    ("target", "archive_name", "binary_name", "library", "module"),
    [
        ("x86_64-unknown-linux-gnu", "smoke-x86_64-unknown-linux-gnu.tar.gz", "smoke", "libggml.so.0", "libggml-cpu-x64.so"),
        ("x86_64-pc-windows-msvc", "smoke-x86_64-pc-windows-msvc.zip", "smoke.exe", "ggml.dll", "ggml-cpu-x64.dll"),
    ],
)
def test_rust_companions_ship_beside_the_binary_as_plain_files(
    tmp_path: Path, monkeypatch, target: str, archive_name: str, binary_name: str, library: str, module: str
) -> None:
    source_sha = "a" * 40
    release = tmp_path / "smoke" / "target" / target / "release"
    release.mkdir(parents=True)
    (tmp_path / "smoke" / "Cargo.toml").write_text("[package]\nname='smoke'\n", encoding="utf-8")
    for name in (binary_name, library, module):
        (release / name).write_bytes(name.encode())
        (release / name).chmod(0o755)
    # The unversioned link name the build leaves beside the real library.
    (release / "libggml.so").symlink_to(library)
    selected = rust_descriptor("smoke", source_sha, [target])
    selected["artifact"]["companions"] = ["libggml.so.0", "libggml.so", "libggml-cpu-*.so", "*.dll", "absent-*.so"]
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(seal_descriptor(selected)), encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")
    monkeypatch.setattr(deployment_train, "run", lambda *command, cwd=None, env=None: None)

    build(argparse.Namespace(descriptor=descriptor_path, unit=f"smoke-{target}", out=tmp_path / "out"))

    archive_path = tmp_path / "out" / archive_name
    if archive_name.endswith(".zip"):
        with zipfile.ZipFile(archive_path) as archive:
            assert archive.namelist() == sorted([binary_name, library, module])
            modes = {info.filename: (info.external_attr >> 16) & 0o777 for info in archive.infolist()}
    else:
        with tarfile.open(archive_path, mode="r:gz") as archive:
            assert archive.getnames() == sorted([binary_name, library, module])
            modes = {member.name: member.mode for member in archive.getmembers()}
    # Only the binary is executable: the installer runs the first executable.
    assert modes == {binary_name: 0o755, library: 0o644, module: 0o644}


def test_rust_prebuild_features_and_entitlements_drive_the_build(tmp_path: Path, monkeypatch) -> None:
    source_sha = "a" * 40
    target = "aarch64-apple-darwin"
    release = tmp_path / "smoke" / "target" / target / "release"
    release.mkdir(parents=True)
    (tmp_path / "smoke" / "Cargo.toml").write_text("[package]\nname='smoke'\n", encoding="utf-8")
    (release / "smoke").write_bytes(b"smoke")
    (tmp_path / "smoke" / "entitlements.plist").write_text(
        "<plist><dict><key>com.apple.security.hypervisor</key><true/></dict></plist>", encoding="utf-8"
    )
    selected = rust_descriptor("smoke", source_sha, [target])
    selected["artifact"].update(
        features=["embed-init", "embed-libkrunfw"],
        prebuild=["scripts/build-init.sh"],
        macos_entitlements="entitlements.plist",
    )
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(seal_descriptor(selected)), encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    calls = []
    signed = (
        "CodeDirectory v=20500 size=9 flags=0x10002(adhoc,runtime) hashes=1+7\n"
        '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>'
        "<key>com.apple.security.hypervisor</key><true/></dict></plist>"
    )
    codesign_report = [signed]

    def fake_check_output(command, **kwargs):
        if command[:2] == ["git", "rev-parse"]:
            return source_sha + "\n"
        assert command[:6] == ["codesign", "-d", "--verbose=1", "--entitlements", "-", "--xml"]
        return codesign_report[0]

    monkeypatch.setattr(deployment_train.subprocess, "check_output", fake_check_output)
    monkeypatch.setattr(deployment_train, "run", lambda *command, **kwargs: calls.append((command, kwargs)))
    args = argparse.Namespace(descriptor=descriptor_path, unit=f"smoke-{target}", out=tmp_path / "out")

    build(args)

    source_dir = Path("smoke")
    prebuild, cargo, codesign = calls
    assert prebuild[0] == ("scripts/build-init.sh",)
    assert prebuild[1]["cwd"] == source_dir and prebuild[1]["env"]["BUILD_TARGET"] == target
    assert cargo[0][:2] == ("cargo", "build") and cargo[0][-2:] == ("--features", "embed-init,embed-libkrunfw")
    # The prebuild (iii-init, iii-jail, iii-door) and cargo both see the release flag.
    assert prebuild[1]["env"]["III_RELEASE_BUILD"] == "1" and cargo[1]["env"]["III_RELEASE_BUILD"] == "1"
    assert codesign[0] == (
        "codesign", "--sign", "-", "--options", "runtime", "--entitlements", str(source_dir / "entitlements.plist"),
        "--force", str(source_dir / "target" / target / "release" / "smoke"),
    )

    codesign_report[0] = ""
    with pytest.raises(SystemExit, match="hypervisor"):
        build(args)
    # Signed without the hardened runtime (an ad hoc or linker signature).
    codesign_report[0] = signed.replace("flags=0x10002(adhoc,runtime)", "flags=0x20002(adhoc,linker-signed)")
    with pytest.raises(SystemExit, match="hardened runtime"):
        build(args)
    # Only the CodeDirectory line counts, not a path that looks like flags.
    codesign_report[0] = "Executable=/x/flags=0x10000 y/smoke\n" + codesign_report[0]
    with pytest.raises(SystemExit, match="hardened runtime"):
        build(args)
    # An entitlement beyond the file's undoes the runtime.
    extra = "<key>com.apple.security.cs.allow-dyld-environment-variables</key><true/></dict>"
    codesign_report[0] = signed.replace("</dict>", extra)
    with pytest.raises(SystemExit, match="exactly the entitlements"):
        build(args)
    # The same key with another value or type: the adapter's run-time check refuses it, so the release does.
    for value in ("<false/>", "<integer>1</integer>", "<string>true</string>"):
        codesign_report[0] = signed.replace("<true/>", value)
        with pytest.raises(SystemExit, match="exactly the entitlements"):
            build(args)
    # The plist as codesign prints it (line breaks, indents) passes.
    codesign_report[0] = signed.replace("<dict>", "<dict>\n\t").replace("<true/>", "\n\t<true/>\n")
    build(args)


def test_the_libkrun_entitlements_are_the_hypervisor_only() -> None:
    """sandbox-libkrun links its guest kernel on macOS: no library-validation waiver."""
    plist = (Path(__file__).resolve().parents[3] / "sandbox-libkrun" / "entitlements.plist").read_text()
    assert re.findall(r"<key>([^<]+)</key>", plist) == ["com.apple.security.hypervisor"]


def elf_needing(*versions: str, wide: bool = True) -> bytes:
    """A minimal little-endian ELF whose .gnu.version_r asks libc.so.6 for `versions`."""
    strings = b"\0libc.so.6\0"
    names = []
    for version in versions:
        names.append(len(strings))
        strings += version.encode() + b"\0"
    # One Verneed (16 bytes) followed by its Vernaux entries (16 bytes each).
    verneed = struct.pack("<HHIII", 1, len(names), 1, 16, 0) + b"".join(
        struct.pack("<IHHII", 0, 0, 0, name, 16 if index < len(names) - 1 else 0)
        for index, name in enumerate(names)
    )
    header_size, entry_size = (64, 64) if wide else (52, 40)
    strings_at = header_size + len(verneed)
    sections_at = strings_at + len(strings)

    def section(kind: int, offset: int, size: int, link: int, info: int) -> bytes:
        return struct.pack("<IIQQQQIIQQ" if wide else "<IIIIIIIIII", 0, kind, 0, 0, offset, size, link, info, 0, 0)

    header = bytearray(header_size)
    header[:7] = b"\x7fELF" + bytes([2 if wide else 1, 1, 1])
    struct.pack_into("<Q" if wide else "<I", header, 0x28 if wide else 0x20, sections_at)
    struct.pack_into("<HH", header, 0x3A if wide else 0x2E, entry_size, 3)
    return bytes(header) + verneed + strings + b"".join([
        section(0, 0, 0, 0, 0),
        section(0x6FFFFFFE, header_size, len(verneed), 2, 1),  # SHT_GNU_verneed, strings in section 2
        section(3, strings_at, len(strings), 0, 0),
    ])


def test_glibc_versions_reads_what_an_elf_asks_of_glibc(tmp_path: Path) -> None:
    wide = tmp_path / "wide"
    wide.write_bytes(elf_needing("GLIBC_2.2.5", "GLIBC_2.39", "GLIBC_PRIVATE"))
    narrow = tmp_path / "narrow"
    narrow.write_bytes(elf_needing("GLIBC_2.4", "GLIBC_2.43", wide=False))
    script = tmp_path / "script"
    script.write_text("#!/bin/sh\n", encoding="utf-8")

    assert glibc_versions(wide) == {(2, 2), (2, 39)}
    assert glibc_versions(narrow) == {(2, 4), (2, 43)}
    assert glibc_versions(script) == set()


@pytest.mark.parametrize("target", sorted(deployment_targets.GLIBC_TARGETS))
def test_build_refuses_a_glibc_target_binary_newer_than_the_build_image(
    tmp_path: Path, monkeypatch, target: str
) -> None:
    # iii-directory 1.4.0 was built on Ubuntu 26.04 and asked for GLIBC_2.43:
    # it did not start on Ubuntu 24.04 or Debian.
    source_sha = "a" * 40
    release = tmp_path / "smoke" / "target" / target / "release"
    release.mkdir(parents=True)
    (tmp_path / "smoke" / "Cargo.toml").write_text("[package]\nname='smoke'\n", encoding="utf-8")
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(rust_descriptor("smoke", source_sha, [target])), encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")
    monkeypatch.setattr(deployment_train, "run", lambda *command, **kwargs: None)
    args = argparse.Namespace(descriptor=descriptor_path, unit=f"smoke-{target}", out=tmp_path / "out")

    (release / "smoke").write_bytes(elf_needing("GLIBC_2.34", "GLIBC_2.43"))
    with pytest.raises(SystemExit, match=r"needs GLIBC_2\.43, newer than glibc 2\.39"):
        build(args)
    assert not (tmp_path / "out" / f"smoke-{target}.tar.gz").exists()

    (release / "smoke").write_bytes(elf_needing("GLIBC_2.34", "GLIBC_2.39"))
    build(args)
    assert (tmp_path / "out" / f"smoke-{target}.tar.gz").is_file()


def test_build_leaves_musl_binaries_to_their_own_libc(tmp_path: Path, monkeypatch) -> None:
    source_sha = "a" * 40
    target = "x86_64-unknown-linux-musl"
    release = tmp_path / "smoke" / "target" / target / "release"
    release.mkdir(parents=True)
    (tmp_path / "smoke" / "Cargo.toml").write_text("[package]\nname='smoke'\n", encoding="utf-8")
    (release / "smoke").write_bytes(elf_needing("GLIBC_2.43"))
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(rust_descriptor("smoke", source_sha, [target])), encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")
    monkeypatch.setattr(deployment_train, "run", lambda *command, **kwargs: None)

    build(argparse.Namespace(descriptor=descriptor_path, unit=f"smoke-{target}", out=tmp_path / "out"))

    assert (tmp_path / "out" / f"smoke-{target}.tar.gz").is_file()


def test_matrix_builds_every_glibc_target_in_the_pinned_image(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    # The container goes with the target, not the pool: a Hetzner runner builds in it too.
    monkeypatch.setenv("RELEASE_LINUX_BUILD_RUNNER", "hetzner-8cpu-once")
    selected = rust_descriptor("smoke", "a" * 40, [
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "armv7-unknown-linux-gnueabihf",
        "x86_64-unknown-linux-musl",
        "aarch64-apple-darwin",
        "x86_64-pc-windows-msvc",
    ])
    path = tmp_path / "deployment-descriptor.json"
    path.write_text(json.dumps(selected), encoding="utf-8")

    assert matrix(argparse.Namespace(descriptor=path)) == 0

    rows = json.loads(capsys.readouterr().out)["include"]
    image = deployment_targets.GLIBC_BUILD_IMAGE
    assert image.startswith("ubuntu:24.04@sha256:")
    assert {row["target"]: row["container"] for row in rows} == {
        "x86_64-unknown-linux-gnu": image,
        "aarch64-unknown-linux-gnu": image,
        "armv7-unknown-linux-gnueabihf": image,
        "x86_64-unknown-linux-musl": "",
        "aarch64-apple-darwin": "",
        "x86_64-pc-windows-msvc": "",
    }


def test_javascript_bundle_preserves_compiler_owned_include_path(tmp_path: Path, monkeypatch) -> None:
    source_sha = "a" * 40
    source = tmp_path / "worker"
    bundle = source / "dist" / "bundle" / "index.mjs"
    bundle.parent.mkdir(parents=True)
    bundle.write_text("export default true;\n", encoding="utf-8")
    (tmp_path / "pnpm-lock.yaml").write_text("lockfileVersion: '9.0'\n", encoding="utf-8")
    selected = descriptor("worker", source_sha, "1.0.0-rc.1")
    selected["source"] = {"path": "worker", "package_manifest": "package.json"}
    selected["artifact"] = {
        "kind": "javascript-bundle",
        "workspace_root": ".",
        "runtime": {"name": "node", "version": "22.20.0"},
        "package_manager": {"name": "pnpm", "version": "11.13.1"},
        "lockfile": "pnpm-lock.yaml",
        "install_command": ["true"],
        "build_command": ["true"],
        "include": ["dist/bundle/index.mjs"],
    }
    selected["runtime"] = {"environment": {}, "resources": {}, "install": "", "start": "node dist/bundle/index.mjs"}
    seal_descriptor(selected)
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(selected), encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")
    monkeypatch.setattr(deployment_train, "run", lambda *args, **kwargs: None)

    output = tmp_path / "output"
    build(argparse.Namespace(descriptor=descriptor_path, unit="bundle", out=output))

    with tarfile.open(output / "worker.tar.gz", mode="r:gz") as archive:
        assert archive.getnames() == ["dist/bundle/index.mjs"]
        extracted = archive.extractfile("dist/bundle/index.mjs")
        assert extracted is not None and extracted.read() == bundle.read_bytes()


def test_oci_build_uses_reproducible_exporter_and_reports_index_digest(tmp_path: Path, monkeypatch) -> None:
    context = tmp_path / "context"
    context.mkdir()
    dockerfile = context / "Dockerfile"
    dockerfile.write_text("FROM scratch\n", encoding="utf-8")
    destination = tmp_path / "layout"
    calls = []

    def fake_run(*command: str, cwd: Path | None = None) -> None:
        calls.append((command, cwd))
        destination.mkdir()
        (destination / "index.json").write_bytes(b'{"manifests":[]}')

    monkeypatch.setattr(deployment_train, "run", fake_run)
    digest = build_oci_layout(
        context=context,
        dockerfile=dockerfile,
        platforms=["linux/amd64", "linux/arm64"],
        destination=destination,
    )

    assert digest == "sha256:" + deployment_train.sha256(destination / "index.json")
    assert calls == [(('docker', 'buildx', 'build',
                       '--provenance=false', '--build-arg', 'SOURCE_DATE_EPOCH=0',
                       '--platform', 'linux/amd64,linux/arm64', '--file', str(dockerfile),
                       '--output', f'type=oci,tar=false,dest={destination},rewrite-timestamp=true',
                       str(context)), None)]


def test_descriptor_frontends_install_once_and_build_each_explicit_output(tmp_path: Path, monkeypatch) -> None:
    (tmp_path / "pnpm-lock.yaml").write_text("lockfileVersion: '9.0'\n", encoding="utf-8")
    for source in ("one/ui", "two/ui"):
        (tmp_path / source).mkdir(parents=True)
    selected = descriptor("smoke", "a" * 40, "1.0.0-rc.1")
    selected["artifact"] = {
        "kind": "rust-binary",
        "binary": "smoke",
        "targets": ["x86_64-unknown-linux-gnu"],
        "toolchain": {"name": "rust", "version": "1.97.1"},
        "frontends": [
                {
                    "workspace_root": ".",
                    "source_path": source,
                    "runtime": {"name": "node", "version": "22"},
                    "package_manager": {"name": "pnpm", "version": "11.13.1"},
                    "lockfile": "pnpm-lock.yaml",
                    "install_command": ["pnpm", "install", "--frozen-lockfile"],
                    "build_command": ["pnpm", "run", "build"],
                    "outputs": ["dist"],
                }
                for source in ("one/ui", "two/ui")
        ],
    }
    selected["source"] = {"path": "smoke", "package_manifest": "Cargo.toml"}
    selected["runtime"] = {"environment": {}, "resources": {}, "exec": ["smoke"]}
    selected["registry_projection"]["type"] = "binary"
    selected["build_units"] = [{"id": "rust", "kind": "rust-binary", "target": "x86_64-unknown-linux-gnu"}]
    seal_descriptor(selected)
    descriptor_path = tmp_path / "descriptor.json"
    descriptor_path.write_text(json.dumps(selected), encoding="utf-8")
    github_output = tmp_path / "github-output"
    monkeypatch.chdir(tmp_path)

    frontend_metadata(argparse.Namespace(descriptor=descriptor_path, github_output=github_output))
    outputs = dict(line.split("=", 1) for line in github_output.read_text().splitlines())
    assert outputs["count"] == "2"
    assert outputs["runtime_version"] == "22"
    assert outputs["package_manager_version"] == "11.13.1"
    assert len(outputs["lock_sha256"]) == 64

    calls = []

    def fake_run(*command: str, cwd: Path | None = None) -> None:
        calls.append((command, cwd))
        if command == ("pnpm", "run", "build"):
            assert cwd is not None
            (cwd / "dist").mkdir()
            (cwd / "dist" / "index.js").write_text(cwd.as_posix(), encoding="utf-8")

    monkeypatch.setattr(deployment_train, "run", fake_run)
    output_dir = tmp_path / "frontend-output"
    build_frontends(argparse.Namespace(descriptor=descriptor_path, out=output_dir))

    assert [command for command, _cwd in calls].count(("pnpm", "install", "--frozen-lockfile")) == 1
    assert [command for command, _cwd in calls].count(("pnpm", "run", "build")) == 2
    assert (output_dir / "one/ui/dist/index.js").is_file()
    assert (output_dir / "two/ui/dist/index.js").is_file()


def test_matrix_is_exactly_the_descriptor_build_units_windows_included(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    # Every deployment builds Windows, so the msvc triples ride the same matrix
    # as the unix targets and land on GitHub-hosted Windows capacity.
    selected = rust_descriptor("smoke", "a" * 40, [
        "x86_64-unknown-linux-gnu",
        "x86_64-pc-windows-msvc",
        "aarch64-pc-windows-msvc",
    ])
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(selected), encoding="utf-8")

    assert matrix(argparse.Namespace(descriptor=descriptor_path)) == 0

    assert json.loads(capsys.readouterr().out) == {"include": [
        {
            "unit": "smoke-x86_64-unknown-linux-gnu",
            "kind": "rust-binary",
            "target": "x86_64-unknown-linux-gnu",
            "runner": "workers-release-linux-8core",
            "container": deployment_targets.GLIBC_BUILD_IMAGE,
        },
        {
            "unit": "smoke-x86_64-pc-windows-msvc",
            "kind": "rust-binary",
            "target": "x86_64-pc-windows-msvc",
            "runner": "windows-latest",
            "container": "",
        },
        {
            "unit": "smoke-aarch64-pc-windows-msvc",
            "kind": "rust-binary",
            "target": "aarch64-pc-windows-msvc",
            "runner": "windows-latest",
            "container": "",
        },
    ]}


def test_matrix_sends_the_linux_builds_to_the_pool_the_variable_names(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("RELEASE_LINUX_BUILD_RUNNER", "hetzner-8cpu-once")
    selected = rust_descriptor("smoke", "a" * 40, ["x86_64-unknown-linux-musl", "x86_64-pc-windows-msvc"])
    path = tmp_path / "deployment-descriptor.json"
    path.write_text(json.dumps(selected), encoding="utf-8")

    assert matrix(argparse.Namespace(descriptor=path)) == 0

    rows = json.loads(capsys.readouterr().out)["include"]
    assert {row["target"]: row["runner"] for row in rows} == {
        "x86_64-unknown-linux-musl": "hetzner-8cpu-once",
        "x86_64-pc-windows-msvc": "windows-latest",
    }


def test_matrix_keeps_the_signed_door_workers_on_the_github_hosted_pool(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    # The release key signs these Linux bytes: no other pool builds them.
    monkeypatch.setenv("RELEASE_LINUX_BUILD_RUNNER", "hetzner-8cpu-once")
    targets = ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin"]
    pools = {}
    for worker in ("sandbox-libkrun", "smoke"):
        path = tmp_path / f"{worker}.json"
        path.write_text(json.dumps(rust_descriptor(worker, "a" * 40, targets)), encoding="utf-8")
        assert matrix(argparse.Namespace(descriptor=path)) == 0
        pools[worker] = {row["target"]: row["runner"] for row in json.loads(capsys.readouterr().out)["include"]}

    assert deployment_train.GITHUB_HOSTED_WORKERS == {"sandbox-libkrun"}
    assert pools["sandbox-libkrun"] == {
        "x86_64-unknown-linux-gnu": "workers-release-linux-8core",
        "aarch64-unknown-linux-gnu": "workers-release-linux-8core",
        "aarch64-apple-darwin": "workers-release-macos-arm-5core",
    }
    assert pools["smoke"] == {
        "x86_64-unknown-linux-gnu": "hetzner-8cpu-once",
        "aarch64-unknown-linux-gnu": "hetzner-8cpu-once",
        "aarch64-apple-darwin": "workers-release-macos-arm-5core",
    }


def test_matrix_of_a_bundle_is_its_single_untargeted_unit(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    selected = descriptor("smoke", "a" * 40, "0.1.0")
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(selected), encoding="utf-8")

    assert matrix(argparse.Namespace(descriptor=descriptor_path)) == 0

    assert json.loads(capsys.readouterr().out) == {"include": [{
        "unit": "bundle",
        "kind": "javascript-bundle",
        "target": "none",
        "runner": "workers-release-linux-8core",
        "container": "",
    }]}


def _init_release_repo(tmp_path: Path, tags: list[str]) -> str:
    """Initialises a tmp git repo with one commit plus annotated release tags
    and returns the HEAD SHA, following the conftest tmp_git_repo_with_tag
    pattern (the worker/tag names differ per finalize scenario)."""
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=tmp_path, check=True, env=GIT_HERMETIC_ENV)
    subprocess.run(["git", "config", "user.email", "test@example.com"], cwd=tmp_path, check=True, env=GIT_HERMETIC_ENV)
    subprocess.run(["git", "config", "user.name", "Test"], cwd=tmp_path, check=True, env=GIT_HERMETIC_ENV)
    (tmp_path / "README.md").write_text("hello\n")
    subprocess.run(["git", "add", "."], cwd=tmp_path, check=True, env=GIT_HERMETIC_ENV)
    subprocess.run(["git", "commit", "-q", "-m", "init"], cwd=tmp_path, check=True, env=GIT_HERMETIC_ENV)
    for tag in tags:
        subprocess.run(
            ["git", "tag", "-a", tag, "-m", f"Release {tag}"],
            cwd=tmp_path, check=True, env=GIT_HERMETIC_ENV,
        )
    return subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=tmp_path, text=True, env=GIT_HERMETIC_ENV
    ).strip()




def test_matrix_schedules_intel_and_arm_macos_on_native_runners(tmp_path: Path, capsys) -> None:
    targets = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
    selected = rust_descriptor("state", "a" * 40, targets)
    path = tmp_path / "deployment-descriptor.json"
    path.write_text(json.dumps(selected), encoding="utf-8")

    assert matrix(argparse.Namespace(descriptor=path)) == 0
    rows = json.loads(capsys.readouterr().out)["include"]
    assert {row["target"]: row["runner"] for row in rows} == {
        "aarch64-apple-darwin": "workers-release-macos-arm-5core",
        "x86_64-apple-darwin": "macos-15-intel",
    }
    assert {row["unit"] for row in rows} == {f"state-{target}" for target in targets}


def screenshot_source(root: Path) -> list[dict]:
    """A source checkout `root` with `smoke/screenshots/` and the descriptor entries it compiles to."""
    folder = root / "smoke" / "screenshots"
    folder.mkdir(parents=True)
    (folder / "board.png").write_bytes(png(400, 800, 1))
    (folder / "ticket.webp").write_bytes(webp(1080, 2424, 2))
    (folder / "screenshots.yaml").write_text(
        "- file: board.png\n  platform: iphone\n  caption: The board\n- file: ticket.webp\n  platform: android\n"
    )
    return worker_screenshots.collect(root / "smoke", root=root, kind="javascript-bundle", worker="smoke")


def assemble_bundle(tmp_path: Path, selected: dict, source_root: Path) -> Path:
    """Run `assemble` over one built bundle unit; returns the prepared directory."""
    unit = tmp_path / "release-builds" / "release-build-smoke-bundle"
    unit.mkdir(parents=True)
    archive = unit / "smoke.tar.gz"
    archive.write_bytes(b"bundle bytes")
    checksum = deployment_train.checksum_sidecar(archive)
    (unit / "build-result.json").write_text(json.dumps({
        "contract": "release-build-result", "worker": "smoke", "source_sha": "a" * 40,
        "descriptor_sha256": selected["descriptor_sha256"], "unit": "bundle",
        "artifacts": [
            {"name": path.name, "role": role, "sha256": deployment_train.sha256(path), "size": path.stat().st_size}
            for path, role in ((archive, "bundle"), (checksum, "checksum"))
        ],
    }))
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(selected))
    out = tmp_path / "deploy-prepared"
    assert deployment_train.assemble(argparse.Namespace(
        descriptor=descriptor_path, artifacts_dir=tmp_path / "release-builds", source_root=source_root, out=out,
    )) == 0
    return out


def verify(prepared: Path) -> int:
    return verify_prepared(argparse.Namespace(
        descriptor=prepared / "deployment-descriptor.json", prepared=prepared / "prepared-artifacts.json",
    ))


def test_assemble_carries_the_descriptor_screenshots_checked_byte_for_byte(tmp_path: Path) -> None:
    source = tmp_path / "source"
    selected = descriptor("smoke", "a" * 40, "0.1.0")
    selected["screenshots"] = screenshot_source(source)
    selected = seal_descriptor(selected)

    prepared = assemble_bundle(tmp_path, selected, source)

    folder = prepared / "screenshots"
    assert sorted(path.name for path in folder.iterdir()) == ["android-1.webp", "iphone-1.png"]
    assert (folder / "iphone-1.png").read_bytes() == (source / "smoke/screenshots/board.png").read_bytes()
    assert (folder / "android-1.webp").read_bytes() == (source / "smoke/screenshots/ticket.webp").read_bytes()
    # The artifact inventory is unchanged: screenshots are the descriptor's, not artifacts.
    inventory = json.loads((prepared / "prepared-artifacts.json").read_text())
    assert [artifact["name"] for artifact in inventory["artifacts"]] == ["smoke.sha256", "smoke.tar.gz"]
    assert verify(prepared) == 0

    (folder / "stray.png").write_bytes(png(400, 400, 7))
    with pytest.raises(SystemExit, match=r"unknown=\['stray.png'\]"):
        verify(prepared)
    (folder / "stray.png").unlink()
    (folder / "iphone-1.png").write_bytes(png(400, 800, 3))
    with pytest.raises(SystemExit, match="prepared screenshot bytes differ from the deployment descriptor"):
        verify(prepared)
    (folder / "iphone-1.png").unlink()
    with pytest.raises(SystemExit, match=r"missing=\['iphone-1.png'\]"):
        verify(prepared)


def test_assemble_refuses_a_source_image_that_is_not_the_compiled_one(tmp_path: Path) -> None:
    source = tmp_path / "source"
    selected = descriptor("smoke", "a" * 40, "0.1.0")
    selected["screenshots"] = screenshot_source(source)
    selected = seal_descriptor(selected)
    (source / "smoke/screenshots/ticket.webp").write_bytes(webp(1080, 2424, 3))
    with pytest.raises(SystemExit, match="screenshot android-1.webp differs from the deployment descriptor"):
        assemble_bundle(tmp_path, selected, source)


def test_a_prepared_release_without_listed_screenshots_carries_none(tmp_path: Path) -> None:
    for name, extra in (("absent", {}), ("cleared", {"screenshots": []})):
        selected = seal_descriptor({**descriptor("smoke", "a" * 40, "0.1.0"), **extra})
        prepared = assemble_bundle(tmp_path / name, selected, tmp_path / name)
        assert not (prepared / "screenshots").exists()
        assert verify(prepared) == 0
        (prepared / "screenshots").mkdir()
        with pytest.raises(SystemExit, match="carries screenshots the deployment descriptor does not list"):
            verify(prepared)


def test_verify_descriptor_accepts_screenshots_only_in_their_compiled_shape(tmp_path: Path) -> None:
    entries = screenshot_source(tmp_path)
    selected = seal_descriptor({**descriptor("smoke", "a" * 40, "0.1.0"), "screenshots": entries})
    assert deployment_train.verify_descriptor(selected) == selected
    assert deployment_train.verify_descriptor(seal_descriptor({**selected, "screenshots": []}))["screenshots"] == []

    with pytest.raises(SystemExit, match=r"unknown=\['screenshot'\]"):
        deployment_train.verify_descriptor(seal_descriptor({**descriptor("smoke", "a" * 40, "0.1.0"), "screenshot": []}))
    escaped = [{**entries[0], "path": "other/screenshots/board.png"}, entries[1]]
    with pytest.raises(SystemExit, match="deployment descriptor screenshots: screenshots\\[0\\].path"):
        deployment_train.verify_descriptor(seal_descriptor({**selected, "screenshots": escaped}))
    image = descriptor("smoke", "a" * 40, "0.1.0")
    image["artifact"] = {"kind": "oci-image", "context": ".", "dockerfile": "Dockerfile", "platforms": ["linux/amd64"]}
    with pytest.raises(SystemExit, match="oci-image releases cannot carry screenshots"):
        deployment_train.verify_descriptor(seal_descriptor({**image, "screenshots": entries}))
    assert deployment_train.verify_descriptor(seal_descriptor({**image, "screenshots": []}))["screenshots"] == []
    # The registry hides `iii` (GET /w/iii answers 404): only `[]`.
    hidden = descriptor("iii", "a" * 40, "0.1.0")
    with pytest.raises(SystemExit, match="the registry hides the iii worker"):
        deployment_train.verify_descriptor(seal_descriptor({**hidden, "screenshots": entries}))
    assert deployment_train.verify_descriptor(seal_descriptor({**hidden, "screenshots": []}))["screenshots"] == []


# ── iii fx: the pipeline's interface.json beside the binary ─────────────────

FX_INTERFACE = '{\n  "worker": "smoke",\n  "functions": [\n    {"id": "smoke::get", "grade": "confirmed"}\n  ]\n}\n'


def _fx_interface(tmp_path: Path) -> Path:
    path = tmp_path / "fx" / "interface.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(FX_INTERFACE, encoding="utf-8")
    return path


def _archive_members(path: Path) -> dict[str, tuple[bytes, int]]:
    if path.name.endswith(".zip"):
        with zipfile.ZipFile(path) as archive:
            return {
                info.filename: (archive.read(info), (info.external_attr >> 16) & 0o777)
                for info in archive.infolist()
            }
    with tarfile.open(path, mode="r:gz") as archive:
        out = {}
        for member in archive.getmembers():
            extracted = archive.extractfile(member)
            assert extracted is not None
            out[member.name] = (extracted.read(), member.mode)
        return out


def test_build_packs_the_interface_beside_the_binary_in_each_archive_with_the_same_bytes(
    tmp_path: Path, monkeypatch
) -> None:
    source_sha = "a" * 40
    targets = {
        "x86_64-unknown-linux-gnu": ("smoke-x86_64-unknown-linux-gnu.tar.gz", "smoke"),
        "aarch64-apple-darwin": ("smoke-aarch64-apple-darwin.tar.gz", "smoke"),
        "x86_64-pc-windows-msvc": ("smoke-x86_64-pc-windows-msvc.zip", "smoke.exe"),
    }
    (tmp_path / "smoke").mkdir()
    (tmp_path / "smoke" / "Cargo.toml").write_text("[package]\nname='smoke'\n", encoding="utf-8")
    for target, (_, member) in targets.items():
        binary = tmp_path / "smoke" / "target" / target / "release" / member
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b"immutable executable\n")
        binary.chmod(0o755)
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(rust_descriptor("smoke", source_sha, list(targets))), encoding="utf-8")
    interface = _fx_interface(tmp_path)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")
    monkeypatch.setattr(deployment_train, "run", lambda *command, **kwargs: None)

    for target, (archive_name, member) in targets.items():
        out = tmp_path / "out" / target
        build(argparse.Namespace(descriptor=descriptor_path, unit=f"smoke-{target}", out=out, interface=interface))
        members = _archive_members(out / archive_name)
        assert sorted(members) == sorted([member, "interface.json"])
        assert members["interface.json"] == (interface.read_bytes(), 0o644)
        assert members[member][1] == 0o755
        result = json.loads((out / "build-result.json").read_text(encoding="utf-8"))
        assert result["artifacts"][0]["sha256"] == deployment_train.sha256(out / archive_name)


def test_go_build_packs_the_interface_beside_the_binary(tmp_path: Path, monkeypatch) -> None:
    source_sha = "a" * 40
    target = "x86_64-unknown-linux-gnu"
    selected = rust_descriptor("smoke", source_sha, [target])
    selected["artifact"] = {"kind": "go-binary", "binary": "smoke", "targets": [target],
                            "toolchain": {"name": "go", "version": "1.25.0"}}
    selected["build_units"] = [{"id": f"smoke-{target}", "kind": "go-binary", "target": target}]
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(seal_descriptor(selected)), encoding="utf-8")
    (tmp_path / "smoke").mkdir()
    interface = _fx_interface(tmp_path)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")

    def fake_go(*command, cwd=None, env=None):
        Path(command[command.index("-o") + 1]).write_bytes(b"go executable")

    monkeypatch.setattr(deployment_train, "run", fake_go)

    build(argparse.Namespace(descriptor=descriptor_path, unit=f"smoke-{target}", out=tmp_path / "out", interface=interface))

    members = _archive_members(tmp_path / "out" / f"smoke-{target}.tar.gz")
    assert members == {"smoke": (b"go executable", 0o755), "interface.json": (interface.read_bytes(), 0o644)}


def test_bundle_build_ships_the_pipeline_interface_in_place_of_the_committed_one(
    tmp_path: Path, monkeypatch
) -> None:
    source_sha = "a" * 40
    worker = tmp_path / "worker"
    (worker / "dist").mkdir(parents=True)
    (worker / "dist" / "index.mjs").write_text("export default true;\n", encoding="utf-8")
    (worker / "interface.json").write_text('{"functions": []}\n', encoding="utf-8")
    (tmp_path / "pnpm-lock.yaml").write_text("lockfileVersion: '9.0'\n", encoding="utf-8")
    selected = descriptor("worker", source_sha, "1.0.0")
    selected["source"] = {"path": "worker", "package_manifest": "package.json"}
    selected["artifact"]["include"] = ["dist/index.mjs", "interface.json"]
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(seal_descriptor(selected)), encoding="utf-8")
    interface = _fx_interface(tmp_path)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")
    monkeypatch.setattr(deployment_train, "run", lambda *args, **kwargs: None)

    build(argparse.Namespace(descriptor=descriptor_path, unit="bundle", out=tmp_path / "out", interface=interface))

    members = _archive_members(tmp_path / "out" / "worker.tar.gz")
    assert sorted(members) == ["dist/index.mjs", "interface.json"]
    assert members["interface.json"][0] == interface.read_bytes()


@pytest.mark.parametrize("alias", ["./interface.json", "interface.json/.", ".//interface.json"])
def test_bundle_build_drops_any_spelling_of_the_committed_interface(tmp_path: Path, monkeypatch, alias) -> None:
    source_sha = "a" * 40
    worker = tmp_path / "worker"
    (worker / "dist").mkdir(parents=True)
    (worker / "dist" / "index.mjs").write_text("export default true;\n", encoding="utf-8")
    (worker / "interface.json").write_text('{"functions": []}\n', encoding="utf-8")
    (tmp_path / "pnpm-lock.yaml").write_text("lockfileVersion: '9.0'\n", encoding="utf-8")
    selected = descriptor("worker", source_sha, "1.0.0")
    selected["source"] = {"path": "worker", "package_manifest": "package.json"}
    selected["artifact"]["include"] = ["dist/index.mjs", alias]
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(seal_descriptor(selected)), encoding="utf-8")
    interface = _fx_interface(tmp_path)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")
    monkeypatch.setattr(deployment_train, "run", lambda *args, **kwargs: None)

    build(argparse.Namespace(descriptor=descriptor_path, unit="bundle", out=tmp_path / "out", interface=interface))

    archive = tmp_path / "out" / "worker.tar.gz"
    assert _archive_members(archive) == {
        "dist/index.mjs": (b"export default true;\n", 0o644), "interface.json": (interface.read_bytes(), 0o644),
    }
    # The capture extracts it as the worker sees it: the pipeline's bytes.
    with tarfile.open(archive, mode="r:gz") as handle:
        handle.extractall(tmp_path / "extracted", filter="data")
    assert (tmp_path / "extracted" / "interface.json").read_bytes() == interface.read_bytes()


def test_build_without_interface_keeps_the_entries_as_they_are() -> None:
    entries = [(Path("dist/index.mjs"), "dist/index.mjs"), (Path("interface.json"), "./interface.json")]
    assert deployment_train._with_interface(entries, None) is entries


def test_build_without_interface_packs_no_interface(tmp_path: Path, monkeypatch) -> None:
    source_sha = "a" * 40
    target = "x86_64-unknown-linux-gnu"
    binary = tmp_path / "smoke" / "target" / target / "release" / "smoke"
    binary.parent.mkdir(parents=True)
    binary.write_bytes(b"bin")
    (tmp_path / "smoke" / "interface.json").write_text(FX_INTERFACE, encoding="utf-8")
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(rust_descriptor("smoke", source_sha, [target])), encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")
    monkeypatch.setattr(deployment_train, "run", lambda *command, **kwargs: None)

    build(argparse.Namespace(descriptor=descriptor_path, unit=f"smoke-{target}", out=tmp_path / "out", interface=None))

    assert sorted(_archive_members(tmp_path / "out" / f"smoke-{target}.tar.gz")) == ["smoke"]


@pytest.mark.parametrize(
    ("text", "match"),
    [("not json", "not JSON"), ('{"worker": "smoke"}', "functions"), (None, "not a file")],
)
def test_build_refuses_an_interface_that_is_not_one(tmp_path: Path, monkeypatch, text, match) -> None:
    source_sha = "a" * 40
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(
        json.dumps(rust_descriptor("smoke", source_sha, ["x86_64-unknown-linux-gnu"])), encoding="utf-8"
    )
    interface = tmp_path / "interface.json"
    if text is not None:
        interface.write_text(text, encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")

    with pytest.raises(SystemExit, match=match):
        build(argparse.Namespace(
            descriptor=descriptor_path, unit="smoke-x86_64-unknown-linux-gnu", out=tmp_path / "out", interface=interface,
        ))


def test_oci_build_refuses_an_interface(tmp_path: Path, monkeypatch) -> None:
    source_sha = "a" * 40
    selected = descriptor("smoke", source_sha, "1.0.0")
    selected["artifact"] = {"kind": "oci-image", "context": ".", "dockerfile": "Dockerfile"}
    selected["build_units"] = [{"id": "oci-amd64", "kind": "oci-image", "platform": "linux/amd64"}]
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(seal_descriptor(selected)), encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(deployment_train.subprocess, "check_output", lambda *args, **kwargs: source_sha + "\n")

    with pytest.raises(SystemExit, match="OCI"):
        build(argparse.Namespace(
            descriptor=descriptor_path, unit="oci-amd64", out=tmp_path / "out", interface=_fx_interface(tmp_path),
        ))


def test_build_help_names_the_interface_option_that_the_workflow_detects() -> None:
    """`_deploy-build.yml` passes --interface only when `build --help` names it."""
    script = Path(deployment_train.__file__)
    shown = subprocess.run(
        ["python3", str(script), "build", "--help"], check=True, capture_output=True, text=True
    ).stdout
    assert "--interface" in shown
