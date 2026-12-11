import argparse
import json
from pathlib import Path

import pytest

import deployment_interface
from deployment_train import normalized_tar


def write_prepared_inputs(
    tmp_path: Path,
    *,
    worker: str = "web",
    interface_capture: str = "required",
) -> tuple[Path, Path]:
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(
        json.dumps({
            "worker": worker,
            "source_sha": "a" * 40,
            "descriptor_sha256": "b" * 64,
            "interface_capture": interface_capture,
        }),
        encoding="utf-8",
    )
    artifact = tmp_path / f"{worker}.bin"
    artifact.write_bytes(b"immutable prepared worker")
    prepared_path = tmp_path / "prepared-artifacts.json"
    prepared_path.write_text(
        json.dumps({
            "contract": "prepared-artifacts",
            "worker": worker,
            "source_sha": "a" * 40,
            "descriptor_sha256": "b" * 64,
            "artifacts": [{
                "unit": "linux",
                "name": artifact.name,
                "role": "binary",
                "size": artifact.stat().st_size,
                "sha256": deployment_interface.sha256(artifact),
            }],
        }),
        encoding="utf-8",
    )
    return descriptor_path, prepared_path


def snapshot_args(
    descriptor: Path,
    prepared: Path,
    interface: Path | None,
    out: Path,
) -> argparse.Namespace:
    return argparse.Namespace(
        descriptor=descriptor,
        prepared=prepared,
        interface=interface,
        out=out,
    )


def write_archive_prepared_inputs(
    tmp_path: Path,
    *,
    selected: dict,
    member_name: str,
    member_bytes: bytes,
    unit: str,
    role: str,
) -> tuple[Path, Path]:
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(selected), encoding="utf-8")
    member = tmp_path / "archive-member"
    member.write_bytes(member_bytes)
    member.chmod(0o755)
    archive = tmp_path / f"{selected['worker']}-{unit}.tar.gz"
    normalized_tar([(member, member_name)], archive)
    prepared_path = tmp_path / "prepared-artifacts.json"
    prepared_path.write_text(
        json.dumps({
            "contract": "prepared-artifacts",
            "worker": selected["worker"],
            "source_sha": selected["source_sha"],
            "descriptor_sha256": selected["descriptor_sha256"],
            "artifacts": [{
                "unit": unit,
                "name": archive.name,
                "role": role,
                "size": archive.stat().st_size,
                "sha256": deployment_interface.sha256(archive),
            }],
        }),
        encoding="utf-8",
    )
    return descriptor_path, prepared_path


def test_required_rust_capture_stages_only_prepared_bytes_with_absolute_paths(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    selected = {
        "worker": "smoke",
        "source_sha": "a" * 40,
        "descriptor_sha256": "b" * 64,
        "interface_capture": "required",
        "source": {
            "path": "source-must-not-be-read",
            "package_manifest": "Cargo.toml",
        },
        "artifact": {
            "kind": "rust-binary",
            "binary": "smoke",
            "targets": ["x86_64-unknown-linux-gnu"],
            "toolchain": {"name": "rust", "version": "1.97.1"},
        },
        "runtime": {
            "exec": ["smoke", "--capture-interface"],
            "environment": {},
            "resources": {},
        },
        "build_units": [{
            "id": "rust-x86_64-unknown-linux-gnu",
            "kind": "rust-binary",
            "target": "x86_64-unknown-linux-gnu",
        }],
    }
    descriptor, prepared = write_archive_prepared_inputs(
        tmp_path,
        selected=selected,
        member_name="smoke",
        member_bytes=b"prepared executable",
        unit="rust-x86_64-unknown-linux-gnu",
        role="binary",
    )
    monkeypatch.chdir(tmp_path)
    stage_path = Path("interface") / "stage.json"

    assert deployment_interface.stage(argparse.Namespace(
        descriptor=descriptor,
        prepared=prepared,
        source_root=None,
        out=stage_path,
        github_output=None,
    )) == 0

    stage = json.loads(stage_path.read_text(encoding="utf-8"))
    runtime = Path(stage["cwd"])
    executable = Path(stage["command"][0])
    assert stage["interface_capture"] == "required"
    assert stage["kind"] == "rust-binary"
    assert runtime.is_absolute()
    assert executable.is_absolute()
    assert executable.is_relative_to(runtime)
    assert stage["command"][1:] == ["--capture-interface"]
    assert executable.read_bytes() == b"prepared executable"
    assert not (tmp_path / "source-must-not-be-read").exists()


@pytest.mark.parametrize(
    ("kind", "member_name", "start", "runtime", "package_manager"),
    [
        (
            "javascript-bundle",
            "dist/index.mjs",
            "node dist/index.mjs",
            {"name": "node", "version": "22.20.0"},
            {"name": "pnpm", "version": "11.13.1"},
        ),
        (
            "python-bundle",
            "worker.py",
            "python worker.py",
            {"name": "python", "version": "3.12.13"},
            {"name": "uv", "version": "0.8.15"},
        ),
    ],
)
def test_required_bundle_capture_stages_prepared_archive(
    tmp_path: Path,
    kind: str,
    member_name: str,
    start: str,
    runtime: dict[str, str],
    package_manager: dict[str, str],
) -> None:
    selected = {
        "worker": "bundle",
        "source_sha": "a" * 40,
        "descriptor_sha256": "b" * 64,
        "interface_capture": "required",
        "source": {
            "path": "source-must-not-be-read",
            "package_manifest": "package.json" if kind == "javascript-bundle" else "pyproject.toml",
        },
        "artifact": {
            "kind": kind,
            "runtime": runtime,
            "package_manager": package_manager,
        },
        "runtime": {
            "install": "echo install prepared dependencies",
            "start": start,
            "environment": {"BUNDLE_SETTING": "prepared"},
            "resources": {},
        },
        "build_units": [{"id": "bundle", "kind": kind}],
    }
    descriptor, prepared = write_archive_prepared_inputs(
        tmp_path,
        selected=selected,
        member_name=member_name,
        member_bytes=b"prepared bundle",
        unit="bundle",
        role="bundle",
    )
    stage_path = tmp_path / "interface" / "stage.json"

    assert deployment_interface.stage(argparse.Namespace(
        descriptor=descriptor,
        prepared=prepared,
        source_root=None,
        out=stage_path,
        github_output=None,
    )) == 0

    stage = json.loads(stage_path.read_text(encoding="utf-8"))
    assert stage["kind"] == kind
    assert stage["command"] == ["sh", "-c", start]
    assert stage["prepare"] == [["sh", "-c", "echo install prepared dependencies"]]
    assert stage["runtime_name"] == runtime["name"]
    assert stage["runtime_version"] == runtime["version"]
    assert stage["package_manager_name"] == package_manager["name"]
    assert stage["package_manager_version"] == package_manager["version"]
    assert (Path(stage["cwd"]) / member_name).read_bytes() == b"prepared bundle"
    assert not (tmp_path / "source-must-not-be-read").exists()


def test_required_capture_needs_present_non_empty_interface(tmp_path: Path) -> None:
    descriptor, prepared = write_prepared_inputs(tmp_path)
    snapshot = tmp_path / "deployment-interface.json"

    with pytest.raises(SystemExit, match="needs collected interface bytes"):
        deployment_interface.snapshot(
            snapshot_args(descriptor, prepared, None, snapshot)
        )

    collected = tmp_path / "collected-interface.json"
    collected.write_text('{"functions":[]}', encoding="utf-8")
    with pytest.raises(SystemExit, match="must contain a function"):
        deployment_interface.snapshot(
            snapshot_args(descriptor, prepared, collected, snapshot)
        )

    collected.write_text(
        json.dumps({
            "functions": [{"name": "web::fetch"}],
        }),
        encoding="utf-8",
    )
    assert deployment_interface.snapshot(
        snapshot_args(descriptor, prepared, collected, snapshot)
    ) == 0
    captured = json.loads(snapshot.read_text(encoding="utf-8"))
    assert captured["interface_capture"] == "required"
    assert captured["prepared_sha256"] == deployment_interface.sha256(prepared)
    assert captured["interface"]["functions"] == [{"name": "web::fetch"}]


def test_required_capture_compares_canonical_published_surface(tmp_path: Path) -> None:
    descriptor, prepared = write_prepared_inputs(tmp_path)
    collected = tmp_path / "collected-interface.json"
    collected.write_text(
        json.dumps({
            "functions": [
                {"name": "web::z", "request_schema": {}, "response_schema": {}},
                {"name": "web::a", "request_schema": {}, "response_schema": {}},
            ],
        }),
        encoding="utf-8",
    )
    snapshot = tmp_path / "deployment-interface.json"
    deployment_interface.snapshot(
        snapshot_args(descriptor, prepared, collected, snapshot)
    )
    published = tmp_path / "published-interface.json"
    published.write_text(
        json.dumps({
            "functions": list(reversed(json.loads(collected.read_text())["functions"])),
        }),
        encoding="utf-8",
    )

    assert deployment_interface.compare(argparse.Namespace(
        descriptor=descriptor,
        expected=snapshot,
        actual=published,
    )) == 0

    published.write_text(
        '{"functions":[{"name":"web::different"}]}',
        encoding="utf-8",
    )
    with pytest.raises(SystemExit, match="differs"):
        deployment_interface.compare(argparse.Namespace(
            descriptor=descriptor,
            expected=snapshot,
            actual=published,
        ))


def test_required_interface_of_one_event_source_is_valid(tmp_path: Path) -> None:
    descriptor, prepared = write_prepared_inputs(tmp_path)
    collected = tmp_path / "event-source.json"
    collected.write_text(
        json.dumps({
            "functions": [{
                "name": "web::on-event",
                "request_schema": {"type": "object"},
                "response_schema": {"type": "object"},
                "args_format": {"type": "object"},
                "private": True,
                "observable": True,
            }],
        }),
        encoding="utf-8",
    )
    snapshot = tmp_path / "deployment-interface.json"

    assert deployment_interface.snapshot(
        snapshot_args(descriptor, prepared, collected, snapshot)
    ) == 0
    captured = json.loads(snapshot.read_text(encoding="utf-8"))
    [function] = captured["interface"]["functions"]
    assert function["name"] == "web::on-event"
    assert function["private"] is True


def test_interface_with_fields_beside_functions_is_rejected(tmp_path: Path) -> None:
    descriptor, prepared = write_prepared_inputs(tmp_path)
    collected = tmp_path / "collected-interface.json"
    collected.write_text(
        json.dumps({"functions": [{"name": "web::fetch"}], "types": []}),
        encoding="utf-8",
    )

    with pytest.raises(SystemExit, match="only functions"):
        deployment_interface.snapshot(
            snapshot_args(descriptor, prepared, collected, tmp_path / "deployment-interface.json")
        )


@pytest.mark.parametrize("worker", ["acp", "lsp"])
def test_skipped_capture_records_explicit_null_interface(
    tmp_path: Path, worker: str
) -> None:
    descriptor, prepared = write_prepared_inputs(
        tmp_path,
        worker=worker,
        interface_capture="skipped",
    )
    snapshot = tmp_path / "deployment-interface.json"

    assert deployment_interface.snapshot(
        snapshot_args(descriptor, prepared, None, snapshot)
    ) == 0
    captured = json.loads(snapshot.read_text(encoding="utf-8"))
    assert captured["interface_capture"] == "skipped"
    assert captured["interface"] is None


def test_evidence_verification_rejects_missing_interface_artifact(tmp_path: Path) -> None:
    descriptor, prepared = write_prepared_inputs(tmp_path)
    collected = tmp_path / "collected-interface.json"
    collected.write_text(
        '{"functions":[{"name":"web::fetch"}]}',
        encoding="utf-8",
    )
    snapshot = tmp_path / "deployment-interface.json"
    deployment_interface.snapshot(
        snapshot_args(descriptor, prepared, collected, snapshot)
    )
    evidence = tmp_path / "deployment-evidence.json"
    deployment_interface.build_evidence(argparse.Namespace(
        descriptor=descriptor,
        prepared=prepared,
        interface=snapshot,
        out=evidence,
    ))
    snapshot.unlink()

    with pytest.raises(SystemExit, match="release evidence file is missing"):
        deployment_interface.verify_evidence(argparse.Namespace(
            descriptor=descriptor,
            evidence=evidence,
        ))


def test_evidence_verification_rejects_required_empty_interface(tmp_path: Path) -> None:
    descriptor, prepared = write_prepared_inputs(tmp_path)
    snapshot = tmp_path / "deployment-interface.json"
    snapshot.write_text(
        json.dumps({
            "contract": "deployment-interface",
            "worker": "web",
            "source_sha": "a" * 40,
            "descriptor_sha256": "b" * 64,
            "prepared_sha256": deployment_interface.sha256(prepared),
            "interface_capture": "required",
            "interface": {"functions": []},
        }),
        encoding="utf-8",
    )
    evidence = tmp_path / "deployment-evidence.json"
    deployment_interface.build_evidence(argparse.Namespace(
        descriptor=descriptor,
        prepared=prepared,
        interface=snapshot,
        out=evidence,
    ))

    with pytest.raises(SystemExit, match="required release interface is empty"):
        deployment_interface.verify_evidence(argparse.Namespace(
            descriptor=descriptor,
            evidence=evidence,
        ))


def test_evidence_inventory_covers_interface_and_prepared_bytes_and_detects_tamper(
    tmp_path: Path,
) -> None:
    descriptor, prepared = write_prepared_inputs(tmp_path)
    collected = tmp_path / "collected-interface.json"
    collected.write_text(
        '{"functions":[{"name":"web::fetch"}]}',
        encoding="utf-8",
    )
    snapshot = tmp_path / "deployment-interface.json"
    deployment_interface.snapshot(
        snapshot_args(descriptor, prepared, collected, snapshot)
    )
    evidence = tmp_path / "deployment-evidence.json"
    deployment_interface.build_evidence(argparse.Namespace(
        descriptor=descriptor,
        prepared=prepared,
        interface=snapshot,
        out=evidence,
    ))

    assert deployment_interface.verify_evidence(argparse.Namespace(
        descriptor=descriptor,
        evidence=evidence,
    )) == 0
    roles = {
        artifact["role"]
        for artifact in json.loads(evidence.read_text(encoding="utf-8"))["artifacts"]
    }
    assert {"binary", "descriptor", "prepared-inventory", "interface"}.issubset(roles)

    snapshot.write_text("{}", encoding="utf-8")
    with pytest.raises(SystemExit, match="bytes differ"):
        deployment_interface.verify_evidence(argparse.Namespace(
            descriptor=descriptor,
            evidence=evidence,
        ))


def test_run_worker_applies_descriptor_environment_and_engine_url(tmp_path: Path) -> None:
    metadata = tmp_path / "stage.json"
    metadata.write_text(
        json.dumps({
            "contract": "deployment-interface-stage",
            "interface_capture": "required",
            "kind": "javascript-bundle",
            "cwd": str(tmp_path),
            "prepare": [],
            "command": [
                "python3",
                "-c",
                "import os; assert os.environ['WORKER_SETTING'] == 'prepared'; "
                "assert os.environ['III_URL'] == 'ws://127.0.0.1:1234'",
            ],
            "environment": {"WORKER_SETTING": "prepared"},
        }),
        encoding="utf-8",
    )

    assert deployment_interface.run_worker(argparse.Namespace(
        metadata=metadata,
        engine_url="ws://127.0.0.1:1234",
        log=tmp_path / "worker.log",
    )) == 0


def _binary_selection(source_path: str) -> dict:
    return {
        "worker": "smoke",
        "source_sha": "a" * 40,
        "descriptor_sha256": "b" * 64,
        "interface_capture": "required",
        "source": {"path": source_path, "package_manifest": "Cargo.toml"},
        "artifact": {
            "kind": "rust-binary",
            "binary": "smoke",
            "targets": ["x86_64-unknown-linux-gnu"],
            "toolchain": {"name": "rust", "version": "1.97.1"},
        },
        "runtime": {"exec": ["smoke"], "environment": {}, "resources": {}},
        "build_units": [{
            "id": "rust-x86_64-unknown-linux-gnu",
            "kind": "rust-binary",
            "target": "x86_64-unknown-linux-gnu",
        }],
    }


@pytest.mark.parametrize("committed", [True, False])
def test_required_capture_stages_the_committed_interface_file(
    tmp_path: Path, committed: bool
) -> None:
    """iii fx: the stage names the worker's committed `interface.json`, so
    `run-worker` gives it to the SDK; `None` when the source has no file."""
    descriptor, prepared = write_archive_prepared_inputs(
        tmp_path,
        selected=_binary_selection("workers/smoke"),
        member_name="smoke",
        member_bytes=b"prepared executable",
        unit="rust-x86_64-unknown-linux-gnu",
        role="binary",
    )
    worker_dir = tmp_path / "source" / "workers" / "smoke"
    worker_dir.mkdir(parents=True)
    if committed:
        (worker_dir / "interface.json").write_text('{"worker": "smoke"}\n', encoding="utf-8")
    stage_path = tmp_path / "interface" / "stage.json"

    assert deployment_interface.stage(argparse.Namespace(
        descriptor=descriptor,
        prepared=prepared,
        source_root=tmp_path / "source",
        out=stage_path,
        github_output=None,
    )) == 0

    stage = json.loads(stage_path.read_text(encoding="utf-8"))
    expected = str((worker_dir / "interface.json").resolve()) if committed else None
    assert stage["interface_file"] == expected


def test_oci_capture_stages_no_interface_file(tmp_path: Path) -> None:
    """An OCI image runs in a container: the host path means nothing there."""
    selected = {
        **_binary_selection("smoke"),
        "artifact": {"kind": "oci-image"},
        "build_units": [{"id": "oci-amd64", "kind": "oci-image", "platform": "linux/amd64"}],
    }
    descriptor, prepared = write_archive_prepared_inputs(
        tmp_path,
        selected=selected,
        member_name="index.json",
        member_bytes=b"{}",
        unit="oci-amd64",
        role="oci-platform",
    )
    (tmp_path / "source" / "smoke").mkdir(parents=True)
    (tmp_path / "source" / "smoke" / "interface.json").write_text("{}\n", encoding="utf-8")
    stage_path = tmp_path / "interface" / "stage.json"

    assert deployment_interface.stage(argparse.Namespace(
        descriptor=descriptor,
        prepared=prepared,
        source_root=tmp_path / "source",
        out=stage_path,
        github_output=None,
    )) == 0

    assert json.loads(stage_path.read_text(encoding="utf-8"))["interface_file"] is None


@pytest.mark.parametrize("named", ["present", "missing", None])
def test_run_worker_names_the_interface_file_only_when_it_exists(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, named: str | None
) -> None:
    """iii fx: `III_INTERFACE` names the committed `interface.json`, so the
    SDK sends each function's effects. No file: the variable is not set."""
    monkeypatch.delenv("III_INTERFACE", raising=False)
    interface_file = tmp_path / "interface.json"
    if named == "present":
        interface_file.write_text("{}\n", encoding="utf-8")
    check = (
        f"assert os.environ['III_INTERFACE'] == {str(interface_file)!r}"
        if named == "present"
        else "assert 'III_INTERFACE' not in os.environ"
    )
    metadata = tmp_path / "stage.json"
    metadata.write_text(
        json.dumps({
            "contract": "deployment-interface-stage",
            "interface_capture": "required",
            "kind": "rust-binary",
            "cwd": str(tmp_path),
            "prepare": [],
            "command": ["python3", "-c", f"import os; {check}"],
            "environment": {},
            "interface_file": None if named is None else str(interface_file),
        }),
        encoding="utf-8",
    )

    assert deployment_interface.run_worker(argparse.Namespace(
        metadata=metadata,
        engine_url="ws://127.0.0.1:1234",
        log=tmp_path / "worker.log",
    )) == 0, (tmp_path / "worker.log").read_text(encoding="utf-8")


def test_required_capture_refuses_a_linked_interface_file(tmp_path: Path) -> None:
    descriptor, prepared = write_archive_prepared_inputs(
        tmp_path,
        selected=_binary_selection("smoke"),
        member_name="smoke",
        member_bytes=b"prepared executable",
        unit="rust-x86_64-unknown-linux-gnu",
        role="binary",
    )
    (tmp_path / "source" / "smoke").mkdir(parents=True)
    (tmp_path / "elsewhere.json").write_text("{}\n", encoding="utf-8")
    (tmp_path / "source" / "smoke" / "interface.json").symlink_to(tmp_path / "elsewhere.json")

    with pytest.raises(SystemExit, match="interface.json must be a regular file"):
        deployment_interface.stage(argparse.Namespace(
            descriptor=descriptor,
            prepared=prepared,
            source_root=tmp_path / "source",
            out=tmp_path / "interface" / "stage.json",
            github_output=None,
        ))


# iii fx: the capture registers the effects of the pipeline's interface.json.

PIPELINE = '{"worker": "smoke", "functions": [{"id": "smoke::get", "grade": "confirmed"}]}\n'


def _packed_binary(tmp_path: Path, packed: bytes | None) -> tuple[Path, Path]:
    descriptor_path = tmp_path / "deployment-descriptor.json"
    descriptor_path.write_text(json.dumps(_binary_selection("smoke")), encoding="utf-8")
    members = []
    binary = tmp_path / "member-smoke"
    binary.write_bytes(b"prepared executable")
    members.append((binary, "smoke"))
    if packed is not None:
        (tmp_path / "member-interface.json").write_bytes(packed)
        members.append((tmp_path / "member-interface.json", "interface.json"))
    archive = tmp_path / "smoke-x86_64-unknown-linux-gnu.tar.gz"
    normalized_tar(members, archive, executables={"smoke"})
    prepared_path = tmp_path / "prepared-artifacts.json"
    prepared_path.write_text(json.dumps({
        "contract": "prepared-artifacts",
        "worker": "smoke",
        "source_sha": "a" * 40,
        "descriptor_sha256": "b" * 64,
        "artifacts": [{
            "unit": "rust-x86_64-unknown-linux-gnu",
            "name": archive.name,
            "role": "binary",
            "size": archive.stat().st_size,
            "sha256": deployment_interface.sha256(archive),
        }],
    }), encoding="utf-8")
    return descriptor_path, prepared_path


@pytest.mark.parametrize("packed", [True, False])
def test_capture_runs_the_worker_with_the_pipeline_interface(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, packed: bool
) -> None:
    descriptor, prepared = _packed_binary(tmp_path, PIPELINE.encode() if packed else None)
    # The committed file differs: the capture takes the pipeline's.
    (tmp_path / "source" / "smoke").mkdir(parents=True)
    (tmp_path / "source" / "smoke" / "interface.json").write_text('{"functions": []}\n', encoding="utf-8")
    pipeline = tmp_path / "build-fx" / "interface.json"
    pipeline.parent.mkdir()
    pipeline.write_text(PIPELINE, encoding="utf-8")
    stage_path = tmp_path / "interface" / "stage.json"

    assert deployment_interface.stage(argparse.Namespace(
        descriptor=descriptor, prepared=prepared, source_root=tmp_path / "source",
        out=stage_path, github_output=None, interface=pipeline,
    )) == 0

    stage = json.loads(stage_path.read_text(encoding="utf-8"))
    assert stage["interface_file"] == str(pipeline.resolve())

    # run-worker gives that file to the SDK as III_INTERFACE.
    monkeypatch.delenv("III_INTERFACE", raising=False)
    check = f"import os; assert os.environ['III_INTERFACE'] == {str(pipeline.resolve())!r}"
    stage["command"] = ["python3", "-c", check]
    stage_path.write_text(json.dumps(stage), encoding="utf-8")
    assert deployment_interface.run_worker(argparse.Namespace(
        metadata=stage_path, engine_url="ws://127.0.0.1:1234", log=tmp_path / "worker.log",
    )) == 0, (tmp_path / "worker.log").read_text(encoding="utf-8")


def test_capture_refuses_an_archive_whose_interface_is_not_the_pipeline_file(tmp_path: Path) -> None:
    descriptor, prepared = _packed_binary(tmp_path, b'{"functions": []}\n')
    pipeline = tmp_path / "interface.json"
    pipeline.write_text(PIPELINE, encoding="utf-8")

    with pytest.raises(SystemExit, match="differs from the pipeline"):
        deployment_interface.stage(argparse.Namespace(
            descriptor=descriptor, prepared=prepared, source_root=None,
            out=tmp_path / "interface" / "stage.json", github_output=None, interface=pipeline,
        ))


def test_oci_capture_refuses_the_pipeline_interface(tmp_path: Path) -> None:
    selected = {
        **_binary_selection("smoke"),
        "artifact": {"kind": "oci-image"},
        "build_units": [{"id": "oci-amd64", "kind": "oci-image", "platform": "linux/amd64"}],
    }
    descriptor, prepared = write_archive_prepared_inputs(
        tmp_path, selected=selected, member_name="index.json", member_bytes=b"{}",
        unit="oci-amd64", role="oci-platform",
    )
    pipeline = tmp_path / "interface.json"
    pipeline.write_text(PIPELINE, encoding="utf-8")

    with pytest.raises(SystemExit, match="OCI"):
        deployment_interface.stage(argparse.Namespace(
            descriptor=descriptor, prepared=prepared, source_root=None,
            out=tmp_path / "interface" / "stage.json", github_output=None, interface=pipeline,
        ))
