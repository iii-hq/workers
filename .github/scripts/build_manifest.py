#!/usr/bin/env python3
"""Write the content-addressed manifest that hands a build to Release Control.

`build.yml` only builds and uploads immutable bytes. This manifest is its single
hand-off: it names every GitHub release asset under `build-<worker>-<source_sha>`
and the published OCI index digest, and embeds the descriptor, the captured interface
and the evidence inventory so Release Control can assemble the Registry publish
payload later (see build_publish_payload.build_payload) without re-running
anything in a runner.

When the descriptor lists screenshots, the manifest carries them too, as
`screenshots`: each image is a release asset `<worker>-screenshot-<name>` that
Release Control registers on the version's Registry release and lists in
`POST /publish` under `<name>` (build_publish_payload.publish_screenshots). The
field is absent exactly when the descriptor has no `screenshots` (the version
inherits the previous version's), and `[]` clears them.

iii fx: for a worker with `interface.json`, `fx` says how the packaged file came
(build.yml's resolve and fx-check jobs, fx_publish.py): `check` ran, failed (then
the file of git with each grade self-declared), reused (a rerun: the file of the
archives already published) or skipped (no file: the warnings say why), its
sha256, whether it is the file of git, whether each archive carries it, and the
warnings. Absent for other workers.
"""

from __future__ import annotations

import argparse
import json
import re
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

import deployment_train
import fx_publish
import worker_screenshots

SCHEMA = "workers-build-manifest/1"
SOURCE_SHA_RE = re.compile(r"^[0-9a-f]{40}$")
IMAGE_DIGEST_RE = re.compile(r"^sha256:[0-9a-f]{64}$")
RUN_ID_RE = re.compile(r"^[1-9][0-9]*$")
BUNDLE_KINDS = {"javascript-bundle", "python-bundle"}


def _checked_sha(source_sha: str) -> str:
    if not SOURCE_SHA_RE.fullmatch(source_sha):
        raise SystemExit("source_sha must be exactly 40 lowercase hex characters")
    return source_sha


def image_tag(source_sha: str) -> str:
    """The OCI index tag: the image lives in the worker's own ghcr.io repository."""
    return f"build-{_checked_sha(source_sha)}"


def release_tag(worker: str, source_sha: str) -> str:
    """The GitHub release of one worker's bytes for one source SHA.

    One release per worker, not per SHA: GitHub caps a release at 1000 assets,
    and a Rust worker uploads 16, so a shared `build-<sha>` filled up with ~60
    workers and every later upload of that SHA failed with HTTP 422.
    """
    return f"build-{worker}-{_checked_sha(source_sha)}"


def asset_name(worker: str, name: str) -> str:
    """Each asset carries its worker (a holdover from the shared `build-<sha>` release, kept so names stay stable)."""
    if name == worker or name.startswith(f"{worker}-") or name.startswith(f"{worker}."):
        return name
    return f"{worker}-{name}"


def screenshot_asset_name(worker: str, name: str) -> str:
    """The release asset of one screenshot."""
    return f"{worker}-screenshot-{name}"


def screenshot_prepared_name(name: str) -> str:
    """Where the prepared directory carries a screenshot, relative to it."""
    return f"{deployment_train.PREPARED_SCREENSHOTS}/{name}"


def asset_url(repository: str, worker: str, source_sha: str, asset: str) -> str:
    return f"https://github.com/{repository}/releases/download/{release_tag(worker, source_sha)}/{asset}"


def _read_object(path: Path, label: str) -> dict[str, Any]:
    value = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(value, dict):
        raise SystemExit(f"{label} must be a JSON object")
    return value


def _check_identity(document: dict[str, Any], expected: dict[str, Any], label: str) -> None:
    if any(document.get(key) != value for key, value in expected.items()):
        raise SystemExit(f"{label} identity differs from the prepared release")


def plan(args: argparse.Namespace) -> int:
    """Print `prepared name, release asset name, sha256, size` rows for the upload job.

    One row per prepared artifact, then one per descriptor screenshot (its
    prepared name is `screenshots/<name>`), so both go up the same way.
    """
    descriptor = deployment_train.verify_descriptor(_read_object(args.descriptor, "deployment descriptor"))
    if descriptor["worker"] != args.worker:
        raise SystemExit("deployment descriptor belongs to another worker")
    prepared = _read_object(args.prepared, "prepared artifact inventory")
    rows = [
        (str(artifact["name"]), asset_name(args.worker, str(artifact["name"])), artifact["sha256"], artifact["size"])
        for artifact in prepared["artifacts"]
    ]
    rows.extend(
        (
            screenshot_prepared_name(entry["name"]),
            screenshot_asset_name(args.worker, entry["name"]),
            entry["sha256"],
            entry["size"],
        )
        for entry in descriptor.get("screenshots") or []
    )
    for row in rows:
        print("\t".join(str(value) for value in row))
    return 0


def _uploaded(receipt: dict[str, Any]) -> dict[str, dict[str, Any]]:
    """The receipt's rows by prepared name."""
    uploaded: dict[str, dict[str, Any]] = {}
    for row in receipt.get("assets", []):
        if not isinstance(row, dict) or not isinstance(row.get("name"), str) or row["name"] in uploaded:
            raise SystemExit("upload receipt assets must be objects with unique prepared names")
        uploaded[row["name"]] = row
    return uploaded


def _artifacts(
    descriptor: dict[str, Any], prepared: dict[str, Any], prepared_dir: Path,
    uploaded: dict[str, dict[str, Any]], repository: str,
) -> list[dict[str, Any]]:
    targets = {str(unit["id"]): unit.get("target") or unit.get("platform") for unit in descriptor["build_units"]}
    worker = str(descriptor["worker"])
    result: list[dict[str, Any]] = []
    for artifact in prepared["artifacts"]:
        name = str(artifact["name"])
        path = prepared_dir / name
        if not path.is_file() or path.stat().st_size != artifact["size"] or deployment_train.sha256(path) != artifact["sha256"]:
            raise SystemExit(f"prepared artifact bytes differ from inventory: {name}")
        if artifact["unit"] not in targets:
            raise SystemExit(f"prepared artifact {name} names unknown build unit {artifact['unit']!r}")
        asset = asset_name(worker, name)
        row = uploaded.get(name)
        if row is None:
            raise SystemExit(f"upload receipt has no entry for prepared artifact {name}")
        if row.get("asset") != asset or row.get("sha256") != artifact["sha256"] or row.get("size") != artifact["size"]:
            raise SystemExit(f"upload receipt for {name} differs from the prepared bytes")
        result.append({
            "name": asset,
            "prepared_name": name,
            "unit": artifact["unit"],
            "role": artifact["role"],
            "target": targets[artifact["unit"]],
            "sha256": artifact["sha256"],
            "size": artifact["size"],
            "url": asset_url(repository, worker, str(descriptor["source_sha"]), asset),
            "upload_state": row.get("state"),
        })
    return result


def _screenshots(
    descriptor: dict[str, Any], prepared_dir: Path, uploaded: dict[str, dict[str, Any]], repository: str,
) -> list[dict[str, Any]] | None:
    """The manifest's `screenshots`, or None when the descriptor has none (inherit).

    The prepared bytes are checked against the descriptor again, and the
    receipt must show each uploaded as its namespaced asset with those bytes.
    """
    if "screenshots" not in descriptor:
        return None
    worker = str(descriptor["worker"])
    result: list[dict[str, Any]] = []
    for entry in descriptor["screenshots"]:
        name = str(entry["name"])
        prepared_name = screenshot_prepared_name(name)
        try:
            worker_screenshots.verify_file(prepared_dir / prepared_name, entry)
        except worker_screenshots.ScreenshotError as error:
            raise SystemExit(f"prepared screenshot bytes differ from the deployment descriptor: {error}") from None
        asset = screenshot_asset_name(worker, name)
        row = uploaded.get(prepared_name)
        if row is None:
            raise SystemExit(f"upload receipt has no entry for screenshot {name}")
        if row.get("asset") != asset or row.get("sha256") != entry["sha256"] or row.get("size") != entry["size"]:
            raise SystemExit(f"upload receipt for screenshot {name} differs from the deployment descriptor")
        shot: dict[str, Any] = {"name": name, "release_asset": asset, "platform": entry["platform"]}
        if "caption" in entry:
            shot["caption"] = entry["caption"]
        shot.update(
            sha256=entry["sha256"], size=entry["size"], width=entry["width"], height=entry["height"],
            url=asset_url(repository, worker, str(descriptor["source_sha"]), asset),
        )
        result.append(shot)
    return result


def _image(descriptor: dict[str, Any], receipt: dict[str, Any]) -> dict[str, str] | None:
    image = receipt.get("image")
    if descriptor["artifact"]["kind"] != "oci-image":
        if image is not None:
            raise SystemExit("only oci-image releases publish an OCI index")
        return None
    if not isinstance(image, dict):
        raise SystemExit("image release requires the published OCI index in the upload receipt")
    repository, tag, digest = image.get("repository"), image.get("tag"), image.get("digest")
    if not isinstance(repository, str) or not repository.endswith(f"/{descriptor['worker']}"):
        raise SystemExit("OCI repository must be the worker's own ghcr.io repository")
    if tag != image_tag(str(descriptor["source_sha"])):
        raise SystemExit("OCI index tag must be the content-addressed build tag")
    if not isinstance(digest, str) or not IMAGE_DIGEST_RE.fullmatch(digest):
        raise SystemExit("OCI index digest must be sha256:<64 hex>")
    return {"repository": repository, "tag": tag, "digest": digest}


def _registry_artifacts(kind: str, artifacts: list[dict[str, Any]], image: dict[str, str] | None) -> dict[str, Any]:
    """The `--artifacts-json` document build_publish_payload.py consumes, precomputed."""
    payload_artifacts = [artifact for artifact in artifacts if artifact["role"] != "checksum"]
    if kind in {"rust-binary", "go-binary"}:
        binaries: dict[str, dict[str, str]] = {}
        for artifact in payload_artifacts:
            target = artifact["target"]
            if not isinstance(target, str) or target in binaries:
                raise SystemExit(f"binary release needs exactly one archive per target, got {target!r} twice or unset")
            binaries[target] = {"url": artifact["url"], "sha256": artifact["sha256"]}
        return {"kind": kind, "binaries": binaries}
    if kind in BUNDLE_KINDS:
        if len(payload_artifacts) != 1:
            raise SystemExit("bundle release requires exactly one prepared archive")
        return {"kind": kind, "archive_url": payload_artifacts[0]["url"], "sha256": payload_artifacts[0]["sha256"]}
    if kind == "oci-image":
        if image is None:
            raise SystemExit("image release requires a published OCI index digest")
        return {"kind": kind, "image_tag": f"{image['repository']}:{image['tag']}@{image['digest']}"}
    raise SystemExit(f"unsupported artifact kind {kind!r}")


def _interface(descriptor: dict[str, Any], snapshot: dict[str, Any], identity: dict[str, Any]) -> dict[str, Any]:
    policy = descriptor["interface_capture"]
    _check_identity(snapshot, {"contract": "deployment-interface", **identity, "interface_capture": policy}, "captured interface")
    captured = snapshot.get("interface")
    if policy == "required":
        if not isinstance(captured, dict) or set(captured) != {"functions"}:
            raise SystemExit("captured interface must contain only functions")
        if not captured["functions"]:
            raise SystemExit("required interface capture must contain a function")
        return captured
    if captured is not None:
        raise SystemExit("skipped interface capture must remain null")
    return {"functions": []}


def _fx(fx_dir: Path, source_sha: str, prepared: dict[str, Any], prepared_dir: Path) -> dict[str, Any]:
    """The manifest's `fx`, from the folder of build.yml's fx-check job."""
    status = _read_object(fx_dir / fx_publish.STATUS, "fx publication status")
    if status.get("contract") != fx_publish.CONTRACT:
        raise SystemExit("fx publication status contract mismatch")
    if status.get("source_sha") != source_sha:
        raise SystemExit("the fx publication status belongs to another commit")
    if status.get("check") not in {"ran", "failed", "reused", "skipped"}:
        raise SystemExit("fx publication status check must be ran, failed, reused or skipped")
    if status["check"] == "skipped":
        # The package ships no interface.json of the pipeline; the warning says why.
        if (fx_dir / fx_publish.INTERFACE).exists() or status.get("interface_sha256") is not None:
            raise SystemExit("a skipped fx publication has no interface.json")
        return {
            "check": "skipped",
            "interface_sha256": None,
            "same_as_git": None,
            "packed": False,
            "warnings": [str(text) for text in status.get("warnings") or []],
        }
    data = (fx_dir / fx_publish.INTERFACE).read_bytes()
    if fx_publish.sha256_bytes(data) != status.get("interface_sha256"):
        raise SystemExit("the fx interface.json differs from the sha256 of its status")
    warnings = [str(text) for text in status.get("warnings") or []]
    packed = fx_publish.packed(prepared_dir, prepared["artifacts"], data)
    if not packed:
        warnings.append(
            "the archives carry no interface.json: the deployment_train.py of the source has no --interface"
        )
    return {
        "check": status["check"],
        "interface_sha256": status["interface_sha256"],
        "same_as_git": bool(status.get("same_as_git")),
        "packed": packed,
        "warnings": warnings,
    }


def write(args: argparse.Namespace) -> int:
    tag = release_tag(args.worker, args.source_sha)
    if not RUN_ID_RE.fullmatch(args.descriptor_run_id):
        raise SystemExit("descriptor_run_id must be a positive integer")
    if not re.fullmatch(r"[^/\s]+/[^/\s]+", args.repository):
        raise SystemExit("repository must be owner/name")
    prepared_dir: Path = args.prepared_dir
    descriptor = deployment_train.verify_descriptor(
        _read_object(prepared_dir / "deployment-descriptor.json", "deployment descriptor")
    )
    identity = {"worker": args.worker, "source_sha": args.source_sha}
    _check_identity(descriptor, identity, "deployment descriptor")
    identity["descriptor_sha256"] = descriptor["descriptor_sha256"]
    prepared = _read_object(prepared_dir / "prepared-artifacts.json", "prepared artifact inventory")
    _check_identity(prepared, {"contract": "prepared-artifacts", **identity}, "prepared artifact inventory")
    snapshot = _read_object(prepared_dir / "deployment-interface.json", "captured interface")
    evidence = _read_object(prepared_dir / "deployment-evidence.json", "release evidence")
    _check_identity(evidence, {"contract": "deployment-evidence", **identity}, "release evidence")
    receipt = _read_object(args.receipt, "upload receipt")
    _check_identity(receipt, {"contract": "build-upload-receipt", "worker": args.worker, "source_sha": args.source_sha}, "upload receipt")
    release = receipt.get("release")
    if not isinstance(release, dict) or release.get("tag") != tag:
        raise SystemExit(f"upload receipt release tag differs from {tag}")

    uploaded = _uploaded(receipt)
    artifacts = _artifacts(descriptor, prepared, prepared_dir, uploaded, args.repository)
    screenshots = _screenshots(descriptor, prepared_dir, uploaded, args.repository)
    claimed = {artifact["prepared_name"] for artifact in artifacts}
    claimed.update(screenshot_prepared_name(shot["name"]) for shot in screenshots or [])
    if set(uploaded) != claimed:
        stray = sorted(set(uploaded) - claimed)
        raise SystemExit(f"upload receipt names assets the prepared release does not have: {stray}")
    image = _image(descriptor, receipt)
    kind = str(descriptor["artifact"]["kind"])
    manifest = {
        "schema": SCHEMA,
        "worker": args.worker,
        "source_sha": args.source_sha,
        "descriptor_sha256": descriptor["descriptor_sha256"],
        "descriptor_run_id": int(args.descriptor_run_id),
        "correlation_id": args.correlation_id or None,
        "repository": args.repository,
        "run_id": args.run_id,
        "run_attempt": args.run_attempt,
        "built_at": args.built_at or datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "package_manifest_version": descriptor["package_manifest_version"],
        "artifact_kind": kind,
        "interface_capture": descriptor["interface_capture"],
        "release": {"tag": tag, "url": f"https://github.com/{args.repository}/releases/tag/{tag}"},
        "artifacts": artifacts,
        "image": image,
        "registry_artifacts": _registry_artifacts(kind, artifacts, image),
        "interface": _interface(descriptor, snapshot, identity),
        "evidence": evidence,
        "descriptor": descriptor,
    }
    if screenshots is not None:
        manifest["screenshots"] = screenshots
    fx_dir = getattr(args, "fx_dir", None)
    if fx_dir is not None:
        manifest["fx"] = _fx(fx_dir, args.source_sha, prepared, prepared_dir)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    summary = {key: value for key, value in manifest.items() if key not in {"descriptor", "evidence", "interface"}}
    print(json.dumps(summary, indent=2, sort_keys=True))
    return 0


def make_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    plan_parser = sub.add_parser("plan")
    plan_parser.set_defaults(handler=plan)
    plan_parser.add_argument("--worker", required=True)
    plan_parser.add_argument("--descriptor", type=Path, required=True)
    plan_parser.add_argument("--prepared", type=Path, required=True)
    write_parser = sub.add_parser("write")
    write_parser.set_defaults(handler=write)
    write_parser.add_argument("--worker", required=True)
    write_parser.add_argument("--source-sha", required=True)
    write_parser.add_argument("--descriptor-run-id", required=True)
    write_parser.add_argument("--correlation-id", default="")
    write_parser.add_argument("--repository", required=True)
    write_parser.add_argument("--run-id", type=int, required=True)
    write_parser.add_argument("--run-attempt", type=int, required=True)
    write_parser.add_argument("--prepared-dir", type=Path, required=True)
    write_parser.add_argument("--receipt", type=Path, required=True)
    write_parser.add_argument("--built-at", default="")
    # iii fx: the folder of the fx-check job (interface.json, fx-check.json).
    write_parser.add_argument("--fx-dir", type=Path)
    write_parser.add_argument("--out", type=Path, required=True)
    return parser


if __name__ == "__main__":
    arguments = make_parser().parse_args()
    raise SystemExit(arguments.handler(arguments))
