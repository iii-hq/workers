import os
import re
import shutil
import subprocess
from pathlib import Path

import pytest
import yaml


ROOT = Path(__file__).resolve().parents[3]
WORKFLOWS = ROOT / ".github" / "workflows"
# The convergent pipeline: one entrypoint that builds and uploads immutable
# bytes, one reusable build shard, and the descriptor checkpoint. Release
# Control publishes versions, channels, releases and image tags from the
# attested build manifest, so there is no publish/finalize/verify workflow.
BUILD = "build.yml"
REUSABLE = {"_deploy-build.yml", "_worker-e2e.yml"}
DEPLOY_TRAIN = {BUILD, "_deploy-build.yml", "deploy-descriptor-index.yml"}


def body(name: str) -> str:
    return (WORKFLOWS / name).read_text(encoding="utf-8")


def test_the_train_is_exactly_build_plus_the_descriptor_checkpoint():
    for name in DEPLOY_TRAIN | REUSABLE:
        assert (WORKFLOWS / name).is_file(), name
    assert {path.name for path in WORKFLOWS.glob("deploy-*.yml")} == {"deploy-descriptor-index.yml"}
    assert not (WORKFLOWS / "_deploy-registry.yml").exists()
    assert not (WORKFLOWS / "_deploy-registry-finalize.yml").exists()


def test_no_workflow_talks_to_release_control_or_the_registry():
    for name in sorted(path.name for path in WORKFLOWS.glob("*.yml")):
        text = body(name)
        assert "deployment_control_contract.py" not in text, name
        assert "RELEASE_CONTROL_API_URL" not in text, name
        assert "registry_publication.py" not in text, name
        assert "WORKERS_REGISTRY_API_KEY" not in text, name
        assert "deployment-result" not in text, name


def test_dispatch_values_are_never_rendered_into_shell_source():
    for name in DEPLOY_TRAIN:
        workflow = yaml.safe_load(body(name))
        for job in workflow["jobs"].values():
            for step in job.get("steps", []):
                command = step.get("run", "")
                assert "${{ inputs." not in command, f"{name}: {step.get('name', 'unnamed')}"


def test_new_release_workflows_pin_third_party_actions_by_sha():
    for name in DEPLOY_TRAIN | REUSABLE:
        for line in body(name).splitlines():
            if "uses:" not in line or "./.github/" in line:
                continue
            reference = line.split("uses:", 1)[1].strip().split()[0]
            assert re.search(r"@[0-9a-f]{40}$", reference), f"{name}: mutable action {reference}"


def test_deployment_train_never_reads_public_worker_manifests():
    release_files = [WORKFLOWS / name for name in DEPLOY_TRAIN | REUSABLE]
    release_files.extend(
        path for path in (ROOT / ".github" / "scripts").glob("release_*.py")
        if path.name != "deployment_compiler.py"
    )
    for path in release_files:
        assert "iii.worker.yaml" not in path.read_text(encoding="utf-8"), path


def test_build_fans_one_job_per_compiled_build_unit():
    text = body(BUILD)
    assert "descriptor_run_id" in text
    assert "deployment_train.py select-descriptor" in text
    assert "iii compose descriptor" not in text
    assert "Build pinned iii compiler" not in text
    assert "deployment_train.py frontend-metadata" in text
    assert "deployment_train.py build-frontends" in text
    assert "deployment_train.py matrix" in text
    # One profile, one matrix: the descriptor's build_units are the whole fan-out.
    assert "--profile" not in text
    assert "matrix: ${{ fromJSON(needs.resolve.outputs.matrix) }}" in text
    assert "unit: ${{ matrix.unit }}" in text
    # Versions and channels are Release Control's, never the build's.
    assert "target_version" not in text
    assert "DEPLOYMENT_CHANNEL" not in text


def test_build_captures_interface_from_prepared_bytes():
    text = body(BUILD)
    workflow = yaml.safe_load(text)
    capture_jobs = [job for job in workflow["jobs"].values() if "deployment_interface.py stage" in str(job)]
    assert len(capture_jobs) == 1
    # Signed door: sandbox-libkrun's sign job replaces each Linux unit's archive first.
    assert set(capture_jobs[0]["needs"]) == {"resolve", "build", "sign"}
    assert "deployment_interface.py verify-evidence" in text
    assert "deployment-interface.json" in text
    interface_text = str(capture_jobs[0])
    assert "worker-compose.yaml" not in interface_text


def test_descriptor_index_is_automatic_and_bound_to_the_exact_main_commit():
    text = body("deploy-descriptor-index.yml")
    workflow = yaml.safe_load(text)
    # Dispatch exists for the job-token manifest sync; without inputs it can
    # only compile the dispatched ref's head. iii fx, feat/effects only: the
    # index of a feat/effects commit serves a test version (back to [main]
    # before the branch goes to main).
    assert workflow[True] == {"push": {"branches": ["main", "feat/effects"]}, "workflow_dispatch": None}
    assert "inputs." not in text
    assert "APPROVED_COMPILER_DIGEST" not in text
    assert "Verify approved compiler bytes" not in text
    assert "ref: ${{ github.sha }}" in text
    assert "--source-sha '${{ github.sha }}'" in text
    assert "--compiler-commit" not in text
    assert "name: deployment-descriptor-index-${{ github.sha }}" in text


def test_manifest_sync_pushes_the_subject_release_control_skips_and_indexes_it():
    text = body("sync-manifest-versions.yml")
    workflow = yaml.safe_load(text)
    assert workflow[True] == {"release": {"types": ["published"]}, "workflow_dispatch": None}
    assert workflow["jobs"]["sync"]["concurrency"]["cancel-in-progress"] is False
    # Release Control's drift (api/src/services/drift.service.ts) matches this
    # subject exactly; without it every sync reads as undeployed source.
    assert "--message 'chore(release): sync package manifests to published versions'" in text
    assert "gh workflow run deploy-descriptor-index.yml --ref main" in text


def test_release_build_validates_rust_targets_and_oci_platforms():
    text = body("_deploy-build.yml")
    assert '(.target // .platform // "none") == $target' in text


def test_glibc_targets_build_in_the_container_the_matrix_names():
    # The glibc a binary needs is the build system's; the matrix pins it
    # (deployment_targets.GLIBC_BUILD_IMAGE) instead of the runner pool's image.
    build = yaml.safe_load(body(BUILD))["jobs"]["build"]
    assert build["with"]["container"] == "${{ matrix.container }}"

    reusable = yaml.safe_load(body("_deploy-build.yml"))
    assert reusable[True]["workflow_call"]["inputs"]["container"] == {
        "required": False, "type": "string", "default": "",
    }
    job = reusable["jobs"]["build"]
    assert job["container"] == "${{ inputs.container }}"
    # The bare image gets git before the checkout, or the checkout is no repository.
    prepare, checkout = job["steps"][:2]
    assert prepare["name"] == "Prepare the build container"
    assert prepare["if"] == "inputs.container != ''"
    for tool in ("sudo", "git", "python3", "jq", "build-essential", "lsb-release"):
        assert tool in prepare["run"]
    # Root in the container over the runner user's workspace: without a trust
    # that outlives the checkout's temporary HOME, `git config --local` and
    # `git rev-parse HEAD` refuse the checkout (operation b95baf87, 2026-12-14).
    assert 'git config --system --add safe.directory "$GITHUB_WORKSPACE"' in prepare["run"]
    assert checkout["uses"].startswith("actions/checkout@")
    # Rust caches restored from a runner image with a newer glibc hold build
    # scripts the container cannot run.
    cache = next(step for step in job["steps"] if step.get("name") == "Cache Rust build")
    assert cache["with"]["shared-key"].endswith(
        "${{ inputs.container != '' && format('-{0}', inputs.container) || '' }}"
    )


def test_aarch64_gnu_unit_points_capng_at_the_arm64_library():
    # capng's build.rs reads only LIBCAPNG_LIB_PATH; LIBRARY_PATH alone may not link.
    text = body("_deploy-build.yml")
    assert 'echo "LIBCAPNG_LIB_PATH=/usr/lib/aarch64-linux-gnu" >> "$GITHUB_ENV"' in text


def test_release_build_falls_back_when_optional_sccache_is_unavailable():
    workflow = yaml.safe_load(body("_deploy-build.yml"))
    steps = workflow["jobs"]["build"]["steps"]
    by_name = {step.get("name"): step for step in steps}

    assert by_name["Authorize cache access with GitHub OIDC"]["continue-on-error"] is True
    assert by_name["Install sccache"]["continue-on-error"] is True
    assert "sccache rustc -vV" in by_name["Probe optional sccache backend"]["run"]
    assert "wrapper=" in by_name["Probe optional sccache backend"]["run"]
    assert by_name["Build immutable artifact"]["env"]["RUSTC_WRAPPER"] == (
        "${{ steps.sccache.outputs.wrapper }}"
    )
    assert "RUSTC_WRAPPER" not in workflow["env"]


def test_release_build_restores_frontends_with_a_portable_copy():
    text = body("_deploy-build.yml")
    assert "shutil.copytree('.release-frontend', '.', dirs_exist_ok=True)" in text
    steps = yaml.safe_load(text)["jobs"]["build"]["steps"]
    build = next(step for step in steps if step.get("name") == "Build immutable artifact")
    assert build["env"]["SKIP_UI_BUILD"] == "1"
    assert build["env"]["SKIP_WEB_BUILD"] == "1"
    # rsync is not guaranteed on the Windows and macOS release runners: it may
    # be named only in comments, never invoked.
    for line in text.splitlines():
        if "rsync" in line:
            assert line.lstrip().startswith("#"), line


def test_bundle_caches_are_scoped_by_descriptor_lock_runtime_and_architecture():
    reusable = body("_deploy-build.yml")
    assert "deployment_train.py build-metadata" in reusable
    assert "node-version: ${{ steps.metadata.outputs.runtime_version }}" in reusable
    assert "python-version: ${{ steps.metadata.outputs.runtime_version }}" in reusable
    assert "version: ${{ steps.metadata.outputs.package_manager_version }}" in reusable
    assert "${{ runner.os }}-${{ runner.arch }}-${{ steps.metadata.outputs.lock_sha256 }}" in reusable
    assert "package_json_file: ${{ steps.metadata.outputs.source_path }}/package.json" in reusable
    assert "python-version: '3.12.13'" not in reusable
    assert "lockfile=\"$source_path" not in reusable
    assert "package-manager-cache" not in reusable


def test_macos_capacity_gate_proves_three_slots_in_the_release_pool():
    """Only Apple Silicon uses a dedicated pool. Intel builds use the standard
    GitHub-hosted macos-15-intel runner, not the retired paid Intel pool."""
    workflow = yaml.safe_load(body("macos-runner-capacity.yml"))
    jobs = workflow["jobs"]
    pools = {job.get("runs-on") for job in jobs.values()}
    assert "workers-release-macos-12core" not in pools
    arm = [job for job in jobs.values() if job.get("runs-on") == "workers-release-macos-arm-5core"]
    assert len(arm) == 3
    assert set(jobs["prove-arm-overlap"]["needs"]) == {
        "macos-arm-slot-1", "macos-arm-slot-2", "macos-arm-slot-3",
    }


def test_build_shards_do_not_persist_checkout_or_git_credentials():
    reusable = body("_deploy-build.yml")
    build = yaml.safe_load(reusable)
    checkout = next(
        step for step in build["jobs"]["build"]["steps"]
        if str(step.get("uses", "")).startswith("actions/checkout@")
    )
    assert checkout["with"]["persist-credentials"] is False
    assert "git config --global" not in reusable
    assert "git config --local" in reusable
    assert "III_CI_APP_ID" not in reusable
    assert "III_CI_APP_PRIVATE_KEY" not in reusable

    convergent = yaml.safe_load(body(BUILD))
    for job in convergent["jobs"].values():
        for step in job.get("steps", []):
            if str(step.get("uses", "")).startswith("actions/checkout@"):
                assert step["with"]["persist-credentials"] is False


def test_workflows_parse_as_yaml():
    names = DEPLOY_TRAIN | REUSABLE | {"macos-runner-capacity.yml"}
    for name in names:
        assert isinstance(yaml.safe_load(body(name)), dict), name


def test_deploy_train_workflows_never_install_python_packages() -> None:
    # The self-hosted release runners are not guaranteed to have pip on PATH:
    # a stray `pip install` under `set -euo pipefail` killed ten workers in the
    # first nightly batch. The deploy train is jq/python-stdlib only; pyyaml is
    # legitimately installed solely by deploy-descriptor-index.yml.
    for name in sorted((DEPLOY_TRAIN | REUSABLE) - {"_worker-e2e.yml", "deploy-descriptor-index.yml"}):
        assert "pip install" not in body(name), name


def test_build_workflow_only_builds_and_uploads_immutable_bytes():
    text = body(BUILD)
    workflow = yaml.safe_load(text)
    assert set(workflow[True]) == {"workflow_dispatch", "workflow_call"}
    for event in ("workflow_dispatch", "workflow_call"):
        inputs = workflow[True][event]["inputs"]
        assert set(inputs) == {"worker", "source_sha", "descriptor_run_id", "correlation_id"}, event
        assert inputs["correlation_id"]["required"] is False
    # No Release Control identity, authorization or result reporting.
    assert "deployment_control_contract.py" not in text
    assert "RELEASE_CONTROL_API_URL" not in text
    assert "fromJSON(inputs.identity)" not in text
    assert "target_version" not in text
    # No version or channel publication: Release Control owns those.
    assert "registry_publication.py" not in text
    assert "assign-channel" not in text
    assert "_deploy-registry" not in text
    assert "--clobber" not in text
    assert "--latest" not in text
    assert workflow["concurrency"] == {
        "group": "build-${{ inputs.worker }}-${{ inputs.source_sha }}",
        "cancel-in-progress": False,
    }
    assert list(workflow["jobs"]) == ["resolve", "fx-check", "build", "sign", "assemble", "upload", "manifest"]
    assert workflow["jobs"]["build"]["uses"] == "./.github/workflows/_deploy-build.yml"
    assert set(workflow["jobs"]["build"]["needs"]) == {"resolve", "fx-check"}
    assert workflow["jobs"]["build"]["with"]["prepared_sha"] == "${{ inputs.source_sha }}"
    assert workflow["jobs"]["build"]["strategy"]["matrix"] == "${{ fromJSON(needs.resolve.outputs.matrix) }}"
    assert set(workflow["jobs"]["sign"]["needs"]) == {"resolve", "build"}
    assert workflow["jobs"]["sign"]["environment"] == "iii-door-signing"
    assert set(workflow["jobs"]["assemble"]["needs"]) == {"resolve", "build", "sign"}
    assert set(workflow["jobs"]["upload"]["needs"]) == {"resolve", "assemble"}
    assert set(workflow["jobs"]["manifest"]["needs"]) == {"resolve", "assemble", "upload"}
    # Content-addressed surfaces only.
    assert "BUILD_TAG: build-${{ inputs.source_sha }}" in text
    # One GitHub release per worker and SHA (a release holds at most 1000 assets).
    assert "RELEASE_TAG: build-${{ inputs.worker }}-${{ inputs.source_sha }}" in text
    assert 'gh release create "$RELEASE_TAG" --target "$SOURCE_SHA" --prerelease' in text
    assert 'gh release upload "$RELEASE_TAG"' in text
    assert '--arg tag "$RELEASE_TAG"' in text
    assert 'gh release create "$BUILD_TAG"' not in text and 'gh release upload "$BUILD_TAG"' not in text
    assert 'docker buildx imagetools create --tag "$base:$BUILD_TAG"' in text
    assert 'sudo skopeo login --authfile "$authfile"' in text
    assert "--password-stdin" in text
    assert '--password "$GH_TOKEN"' not in text
    assert 'sudo skopeo inspect --authfile "$authfile"' in text
    assert 'sudo skopeo copy --authfile "$authfile"' in text
    assert "immutable assets are never overwritten" in text
    assert "immutable images are never overwritten" in text
    assert "deployment_train.py select-descriptor" in text
    assert "run-tooling/.github/scripts/deployment_interface.py stage" in text
    assert '"$tooling/deployment_interface.py" snapshot' in text
    assert '"$tooling/deployment_interface.py" build-evidence' in text
    assert "deployment_interface.py verify-evidence" in text
    assert "build_manifest.py plan" in text
    assert "build_manifest.py write" in text


def test_build_uploads_screenshots_through_the_same_asset_plan():
    text = body(BUILD)
    # The plan reads the descriptor's screenshots; the upload loop and its
    # identical-bytes rule then treat them like every other asset.
    assert "--worker \"$WORKER\" --descriptor deploy-prepared/deployment-descriptor.json" in text
    assert text.count("build_manifest.py plan") == 1
    assert text.count("gh release upload") == 1
    # assemble runs the source SHA's own deployment_train.py: an option an
    # older source does not know would fail every rebuild of it.
    assemble = yaml.safe_load(text)["jobs"]["assemble"]["steps"]
    step = next(step for step in assemble if step.get("name") == "Assemble immutable release")
    assert "--source-root" not in step["run"]
    assert "python3 .github/scripts/deployment_train.py assemble" in step["run"]


def test_build_workflow_checks_out_the_exact_source_sha_without_credentials():
    workflow = yaml.safe_load(body(BUILD))
    for job_name, job in workflow["jobs"].items():
        for step in job.get("steps", []):
            if str(step.get("uses", "")).startswith("actions/checkout@"):
                assert step["with"]["persist-credentials"] is False, job_name
                assert "ref" in step["with"], job_name
    resolve_checkout = workflow["jobs"]["resolve"]["steps"][0]
    assert resolve_checkout["with"]["ref"] == "${{ inputs.source_sha }}"
    assert 'test "$(git rev-parse HEAD)" = "$SOURCE_SHA"' in body(BUILD)
    assert "[[ \"$SOURCE_SHA\" =~ ^[0-9a-f]{40}$ ]]" in body(BUILD)


def test_build_workflow_permissions_are_minimal_per_job():
    workflow = yaml.safe_load(body(BUILD))
    assert workflow["permissions"] == {}
    jobs = workflow["jobs"]
    assert jobs["resolve"]["permissions"] == {"actions": "read", "contents": "read"}
    assert jobs["build"]["permissions"] == {"actions": "read", "contents": "read", "id-token": "write"}
    assert jobs["assemble"]["permissions"] == {"actions": "read", "contents": "read"}
    # The signed door's sign job: reads the source through the API, and artifacts.
    assert jobs["sign"]["permissions"] == {"actions": "read", "contents": "read"}
    assert jobs["upload"]["permissions"] == {"actions": "read", "contents": "write", "packages": "write"}
    assert jobs["fx-check"]["permissions"] == {"contents": "read"}
    assert jobs["manifest"]["permissions"] == {
        "actions": "read", "attestations": "write", "contents": "read", "id-token": "write",
    }
    for name, job in jobs.items():
        if name != "upload":
            assert job["permissions"].get("contents") != "write", name
            assert "packages" not in job["permissions"], name
        if name != "manifest":
            assert "attestations" not in job["permissions"], name


def test_build_manifest_is_attested_and_only_written_after_every_upload_succeeds():
    workflow = yaml.safe_load(body(BUILD))
    manifest = workflow["jobs"]["manifest"]
    # Not after a failure or a cancel; a skipped fx-check (no interface.json) is no failure.
    assert manifest["if"] == "${{ !cancelled() && !failure() }}"
    assert "always()" not in str(manifest)
    steps = manifest["steps"]
    attest, again = [step for step in steps if str(step.get("uses", "")).startswith("actions/attest-build-provenance@")]
    assert attest["with"] == again["with"] == {"subject-path": "manifest.json"}
    assert attest["uses"] == again["uses"]
    # Only the first try may fail softly; the retry runs only after it failed
    # and its own failure fails the job, so no manifest goes out unattested.
    assert attest["continue-on-error"] is True and attest["id"] == "attest"
    assert again["if"] == "steps.attest.outcome == 'failure'"
    assert "continue-on-error" not in again
    upload = next(step for step in steps if str(step.get("uses", "")).startswith("actions/upload-artifact@"))
    assert upload["with"]["name"] == "build-manifest"
    assert upload["with"]["path"] == "manifest.json"
    assert upload["with"]["if-no-files-found"] == "error"
    assert upload["with"]["retention-days"] == 90
    assert steps.index(attest) < steps.index(again) < steps.index(upload)
    for name in ("resolve", "assemble", "upload"):
        assert "always()" not in str(workflow["jobs"][name]), name


def test_a_release_the_gate_skips_never_enters_the_group_of_the_sync() -> None:
    workflow = yaml.safe_load(body("sync-manifest-versions.yml"))
    # The group is on the sync job only: a skipped run cannot replace a pending valid sync.
    assert "concurrency" not in workflow
    assert workflow["jobs"]["gate"]["outputs"] == {"skip": "${{ steps.gate.outputs.skip }}"}
    assert "concurrency" not in workflow["jobs"]["gate"]
    sync = workflow["jobs"]["sync"]
    assert sync["needs"] == "gate"
    assert sync["if"] == "needs.gate.outputs.skip != 'true'"
    assert sync["concurrency"]["group"] == (
        "${{ needs.gate.outputs.skip == 'true' && format('sync-manifest-versions-skipped-{0}', github.run_id)"
        " || 'sync-manifest-versions' }}"
    )
    assert all("if" not in step for step in sync["steps"])


@pytest.mark.parametrize(
    ("tag", "skips"),
    [
        ("state/v0.5.4-fx.1", True),  # a test version of feat/effects
        ("state/v0.5.4-preview", True),
        ("state/v0.5.4", False),
        ("state/v0.5.4-rc.2", False),
        ("sandbox-libkrun/v0.6.0-alpha", False),
        ("build-state-" + "a" * 40, False),  # build.yml's content-addressed release
        ("", False),  # a dispatch
    ],
)
def test_manifest_sync_writes_nothing_into_main_for_a_release_outside_its_grammar(
    tmp_path: Path, tag: str, skips: bool
) -> None:
    workflow = yaml.safe_load(body("sync-manifest-versions.yml"))
    checkout, gate = workflow["jobs"]["gate"]["steps"]
    assert checkout["with"]["ref"] == "main"
    assert gate["id"] == "gate"
    assert gate["env"] == {"TAG": "${{ github.event.release.tag_name }}"}
    # main's own scripts decide, as the checkout of main holds them.
    scripts = tmp_path / ".github" / "scripts"
    scripts.mkdir(parents=True)
    for name in ("manifest_version.py", "_lib.py"):
        shutil.copy(ROOT / ".github" / "scripts" / name, scripts / name)
    output = tmp_path / "github-output"
    output.touch()

    done = subprocess.run(
        ["bash", "-c", gate["run"]], cwd=tmp_path, capture_output=True, text=True,
        env={"PATH": os.environ["PATH"], "TAG": tag, "GITHUB_OUTPUT": str(output)},
    )

    assert done.returncode == 0, done.stderr
    assert output.read_text() == ("skip=true\n" if skips else "")
