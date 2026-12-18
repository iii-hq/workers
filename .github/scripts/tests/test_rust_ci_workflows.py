from __future__ import annotations

from pathlib import Path
import re
import tomllib

import yaml

import deployment_targets


GITHUB = Path(__file__).parents[2]
REPOSITORY = GITHUB.parent
WORKFLOWS = GITHUB / "workflows"
RUST_CACHE_ACTION = "Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6"


def workflow(name: str) -> dict:
    value = yaml.load((WORKFLOWS / name).read_text(), Loader=yaml.BaseLoader)
    assert isinstance(value, dict)
    return value


def named_step(steps: list[dict], name: str) -> dict:
    return next(step for step in steps if step.get("name") == name)


def test_rust_toolchain_is_pinned_to_the_last_verified_stable() -> None:
    toolchain = tomllib.loads((REPOSITORY / "rust-toolchain.toml").read_text())
    assert toolchain["toolchain"]["channel"] == "1.97.1"

    bodies = "\n".join(path.read_text() for path in WORKFLOWS.glob("*.yml"))
    workflow_toolchains = re.findall(r"dtolnay/rust-toolchain@([^\s]+)", bodies)
    assert workflow_toolchains
    assert set(workflow_toolchains) == {"6c977a6ca4077a0ceb28ffbe03f59d46e9ac8772"}
    assert "toolchain: 1.97.1" in bodies
    assert "toolchain: ${{ steps.metadata.outputs.toolchain_version }}" in (
        WORKFLOWS / "_deploy-build.yml"
    ).read_text()


def test_all_external_actions_are_pinned_by_commit_sha() -> None:
    for path in sorted(WORKFLOWS.glob("*.yml")):
        for line_number, line in enumerate(path.read_text().splitlines(), start=1):
            match = re.search(r"\buses:\s*([^\s#]+)", line)
            if not match or match.group(1).startswith("./"):
                continue
            reference = match.group(1)
            assert re.fullmatch(r"[^@]+@[0-9a-f]{40}", reference), (
                f"{path.name}:{line_number}: mutable action reference {reference}"
            )
            # An all-zero placeholder resolves to no commit: the job cannot start.
            assert not reference.endswith("@" + "0" * 40), (
                f"{path.name}:{line_number}: placeholder action reference {reference}"
            )


def test_prs_restore_rust_caches_and_main_pushes_publish_them() -> None:
    ci = workflow("ci.yml")
    assert ci["on"]["push"]["branches"] == ["main"]

    rust_cache = next(
        step for step in ci["jobs"]["rust"]["steps"]
        if step.get("uses") == RUST_CACHE_ACTION
    )
    crate_cache = next(
        step for step in ci["jobs"]["crates"]["steps"]
        if step.get("uses") == RUST_CACHE_ACTION
    )
    expected = "${{ github.event_name == 'push' }}"
    assert rust_cache["with"]["save-if"] == expected
    assert crate_cache["with"]["save-if"] == expected
    assert "github.event_name == 'pull_request'" in ci["jobs"]["interface-smoke"]["if"]
    assert ci["jobs"]["harness-integration"]["with"]["runner"] == "ubuntu-latest"
    assert ci["jobs"]["harness-integration"]["with"]["save-cache"] == expected


def test_rust_job_shares_a_read_only_sccache_on_prs() -> None:
    rust = workflow("ci.yml")["jobs"]["rust"]
    env = rust["env"]
    assert env["SCCACHE_GHA_ENABLED"] == "true"
    # Only the trusted push after merge may publish compile cache entries.
    assert env["SCCACHE_GHA_RW_MODE"] == (
        "${{ github.event_name == 'push' && 'READ_WRITE' || 'READ_ONLY' }}"
    )

    steps = rust["steps"]
    names = [step.get("name") for step in steps]
    install = named_step(steps, "Install sccache")
    assert install["continue-on-error"] == "true"
    enable = named_step(steps, "Enable sccache")["run"]
    assert "CARGO_INCREMENTAL=0" in enable
    assert "sccache rustc -vV" in enable
    assert "RUSTC_WRAPPER=sccache" in enable
    rust_cache = next(
        index for index, step in enumerate(steps) if step.get("uses") == RUST_CACHE_ACTION
    )
    # rust-cache hashes CARGO_* variables into its key: enable sccache after it.
    assert rust_cache < names.index("Enable sccache")
    assert names[-1] == "sccache stats"
    assert "sccache --show-stats" in steps[-1]["run"]

    # Release builds keep their own S3 cache and never read the CI one.
    deploy = (WORKFLOWS / "_deploy-build.yml").read_text()
    assert "SCCACHE_GHA" not in deploy


def test_harness_integration_builds_once_then_fans_out_on_standard_runners() -> None:
    reusable = workflow("_harness-integration.yml")
    assert reusable["on"]["workflow_call"]["inputs"]["runner"]["default"] == (
        "ubuntu-latest"
    )
    assert reusable["on"]["workflow_call"]["inputs"]["execution-runner"]["default"] == (
        "ubuntu-latest"
    )
    assert reusable["jobs"]["build"]["runs-on"] == "${{ inputs.runner }}"
    for job_name in ("validate", "integration", "playwright", "coverage"):
        assert reusable["jobs"][job_name]["runs-on"] == "${{ inputs.execution-runner }}"

    build_steps = reusable["jobs"]["build"]["steps"]
    assert "integration-build" in named_step(build_steps, "Build integration stack once")["run"]
    assert named_step(build_steps, "Upload stack bundle")["with"]["if-no-files-found"] == "error"
    for job_name in ("integration", "playwright"):
        job = reusable["jobs"][job_name]
        assert job["needs"] == ["validate", "build"]
        assert named_step(job["steps"], "Download stack bundle")

    integration_run = named_step(
        reusable["jobs"]["integration"]["steps"], "Run integration scenarios"
    )["run"]
    assert "integration-run" in integration_run
    assert "cargo build" not in integration_run

    playwright_steps = reusable["jobs"]["playwright"]["steps"]
    playwright_body = "\n".join(str(step.get("run", "")) for step in playwright_steps)
    assert "cargo build" not in playwright_body


def test_harness_benchmark_is_manual_and_keeps_cold_caches_isolated() -> None:
    benchmark = workflow("harness-integration-benchmark.yml")
    inputs = benchmark["on"]["workflow_dispatch"]["inputs"]
    assert inputs["runner"]["options"] == [
        "workers-ci-linux-8core",
        "ubuntu-latest",
    ]
    assert inputs["cache-mode"]["options"] == ["warm", "cold"]

    call = benchmark["jobs"]["integration"]
    assert call["uses"] == "./.github/workflows/_harness-integration.yml"
    assert call["with"]["runner"] == "${{ inputs.runner }}"
    assert call["with"]["save-cache"] == "${{ inputs.cache-mode == 'warm' }}"
    assert "github.run_id" in call["with"]["cache-key-suffix"]

    reusable_body = (WORKFLOWS / "_harness-integration.yml").read_text()
    assert "format('-{0}', inputs.cache-key-suffix)" in reusable_body


def test_actionlint_knows_the_repository_runner_pool_labels() -> None:
    config = yaml.load(
        (GITHUB / "actionlint.yaml").read_text(), Loader=yaml.BaseLoader
    )
    assert config["self-hosted-runner"]["labels"] == [
        "general",
        "workers-ci-linux-8core",
        "workers-release-linux-8core",
        "workers-release-macos-arm-5core",
    ]


def test_runner_pool_contract_is_documented() -> None:
    runner_docs = (REPOSITORY / "docs/architecture/testing-and-ci.md").read_text()
    labels = {
        "ubuntu-latest",
        "workers-ci-linux-8core",
        "workers-release-linux-8core",
        "windows-latest",
        "workers-release-macos-arm-5core",
    }
    for label in labels:
        assert f"`{label}`" in runner_docs

    assert "ten candidate executions" in runner_docs
    assert "improvement over `ubuntu-latest` is at least 25%" in runner_docs
    assert "8-core warm | 7 | 8m54 | 9m17" in runner_docs
    assert "builds the complete stack once" in runner_docs
    assert "the trusted `main` push build\nthe stack on `ubuntu-latest`" in runner_docs
    assert "Integration and Playwright jobs verify\nthat bundle and run in parallel" in runner_docs
    assert "17m42 p95 against the 10-minute target" in runner_docs


def test_interface_smoke_builds_voice_in_the_release_glibc_image() -> None:
    # Voice's smoke builds its release archive, whose glibc check refuses a
    # binary built on a runner image newer than the release's build image.
    job = workflow("ci.yml")["jobs"]["interface-smoke"]
    assert job["container"] == (
        f"${{{{ matrix.worker == 'voice' && '{deployment_targets.GLIBC_BUILD_IMAGE}' || '' }}}}"
    )
    # The container's default shell is sh; the steps are written for bash.
    assert job["defaults"]["run"]["shell"] == "bash"
    steps = job["steps"]
    # The bare image gets git before the checkout, or the checkout is no repository.
    prepare, checkout = steps[:2]
    assert prepare["name"] == "Prepare the Voice build container"
    assert prepare["if"] == "matrix.worker == 'voice'"
    for tool in ("sudo", "git", "python3", "jq", "build-essential", "safe.directory"):
        assert tool in prepare["run"]
    assert checkout["uses"].startswith("actions/checkout@")
    # The runner's tool-cache Python does not run in the container: use the image's.
    assert "python3-yaml" in prepare["run"]
    setup_python = next(step for step in steps if step.get("uses", "").startswith("actions/setup-python@"))
    assert setup_python["if"] == "matrix.worker != 'voice'"
    # The rust job's cache holds build scripts linked against the runner's glibc.
    cache = next(step for step in steps if step.get("uses") == RUST_CACHE_ACTION)
    assert "matrix.worker != 'voice'" in cache["if"]
    build = named_step(steps, "Build Voice release archive")["run"]
    assert "sh voice/scripts/verify-linux-build.sh" in build


def test_interface_smoke_bounds_each_engine_readiness_probe() -> None:
    steps = workflow("ci.yml")["jobs"]["interface-smoke"]["steps"]
    run = named_step(steps, "Start III engine")["run"]

    assert "deadline=$((SECONDS + 60))" in run
    assert "while (( SECONDS < deadline )); do" in run
    assert (
        "timeout --signal=KILL 5s iii call 'engine::workers::list' "
        "--json '{}' >/dev/null 2>&1"
    ) in run


def test_interface_smoke_reads_and_asserts_the_workers_observers() -> None:
    steps = workflow("ci.yml")["jobs"]["interface-smoke"]["steps"]
    collect = named_step(steps, "Collect worker interface")["run"]
    assert_step = named_step(steps, "Assert worker interface and observers")["run"]

    assert "--observers-out worker-observers.json" in collect
    assert "--assert-file worker-interface.json" in assert_step
    assert "--assert-observers worker-observers.json" in assert_step


def test_harness_integration_downloads_latest_rc_engine_without_building_it() -> None:
    integration = workflow("_harness-integration.yml")
    steps = integration["jobs"]["build"]["steps"]
    install = named_step(steps, "Install verified iii RC")
    assert "III_RELEASE_TAG" not in {
        **integration.get("env", {}),
        **integration["jobs"]["build"].get("env", {}),
        **install.get("env", {}),
    }
    stack_cache = named_step(steps, "Restore integration Rust cache")

    assert "https://install.iii.dev/iii/main/install.sh" in install["run"]
    assert 'sh "$installer" --rc' in install["run"]
    assert "command -v iii" in install["run"]
    assert "III_ENGINE_VERSION" in install["run"]
    assert "Build pinned engine" not in {step.get("name") for step in steps}
    assert "integration-engine-src" not in (WORKFLOWS / "_harness-integration.yml").read_text()
    assert "cron -> target" in stack_cache["with"]["workspaces"]
    assert "database -> target" in stack_cache["with"]["workspaces"]

    summary = next(
        step["run"] for step in steps
        if "$GITHUB_STEP_SUMMARY" in step.get("run", "")
    )
    assert 'echo "The iii engine was resolved from the latest @rc channel: $III_ENGINE_VERSION."' in summary


def test_other_engine_installers_use_the_observe_v2_release() -> None:
    covered = set()
    for path in sorted(WORKFLOWS.glob("*.yml")):
        # The fx check pins the iii alpha of fx::check (test_fx_check.py).
        if path.name in ("_harness-integration.yml", "_fx-check.yml"):
            continue
        doc = workflow(path.name)
        for job_name, job in doc.get("jobs", {}).items():
            for step in job.get("steps", []):
                if "https://install.iii.dev/iii/main/install.sh" not in str(step):
                    continue
                effective_env = {
                    **doc.get("env", {}),
                    **job.get("env", {}),
                    **step.get("env", {}),
                }
                tag = effective_env.get("III_RELEASE_TAG")
                if tag == "${{ matrix.engine }}":
                    # A matrix over engines runs the first engine that
                    # advertises observe.v2; its other legs are extra.
                    engines = job.get("strategy", {}).get("matrix", {}).get("engine", [])
                    assert "iii/v0.27.0" in engines, (
                        path.name, job_name, step.get("name"), engines
                    )
                elif path.name == "build.yml":
                    # iii fx, feat/effects only: the capture's engine takes the
                    # effects of each registration. Back before main.
                    assert tag == "iii-alpha/v0.28.0-alpha.1", (path.name, job_name, tag)
                else:
                    assert tag == "iii/v0.27.0", (
                        path.name, job_name, step.get("name"), tag
                    )
                covered.add(path.name)
    registry_validation = workflow("_worker-e2e.yml")
    assert "III_RELEASE_TAG" not in registry_validation.get("env", {})
    source_install = named_step(
        registry_validation["jobs"]["build"]["steps"], "Install published iii release"
    )
    assert source_install["if"] == "inputs.stack_mode == 'source'"
    assert covered == {
        "ci.yml", "build.yml", "_worker-e2e.yml",
        "database-e2e.yml", "rbac-proxy-e2e.yml", "ide-e2e.yml",
        "storage-e2e.yml", "browser-scrapling-e2e.yml", "judge-e2e.yml",
        "mesh-e2e.yml",
    }


def test_engine_installs_require_only_iii() -> None:
    steps = workflow("_worker-e2e.yml")["jobs"]["build"]["steps"]
    run_ci = (REPOSITORY / "harness/tests/e2e/run-ci.sh").read_text().splitlines()
    texts = [named_step(steps, "Install published iii release")["run"],
             named_step(steps, "Package E2E binaries")["run"],
             "\n".join(line for line in run_ci if not line.lstrip().startswith("#"))]
    for text in texts:
        assert not re.search(r"iii-(init|worker)(?![-\w])", text), text[:120]


def test_harness_integration_cache_key_ignores_preinstalled_toolchains() -> None:
    # rust-cache hashes every installed toolchain into its key. The trusted
    # main build (larger-runner image) and PR builds (ubuntu-latest) ship
    # different preinstalled stables, so the extras must go before the key
    # is computed or PRs never restore the cache main publishes.
    integration = workflow("_harness-integration.yml")
    steps = integration["jobs"]["build"]["steps"]
    names = [step.get("name") or step.get("uses") for step in steps]
    toolchain = next(
        index for index, step in enumerate(steps)
        if str(step.get("uses", "")).startswith("dtolnay/rust-toolchain@")
    )
    prune = names.index("Keep only the pinned Rust toolchain")
    restore = names.index("Restore integration Rust cache")
    assert toolchain < prune < restore

    run = named_step(steps, "Keep only the pinned Rust toolchain")["run"]
    assert "rustup show active-toolchain" in run
    assert "rustup toolchain uninstall" in run
    assert "rustup toolchain list --quiet" in run


def test_slow_rust_builds_upload_cargo_timing_reports() -> None:
    integration = workflow("_harness-integration.yml")
    integration_steps = integration["jobs"]["build"]["steps"]
    timing_upload = named_step(integration_steps, "Upload Rust build timings")
    assert timing_upload["if"] == "always()"
    assert "cargo-timings/*.html" in timing_upload["with"]["path"]

    e2e = workflow("_worker-e2e.yml")
    e2e_steps = e2e["jobs"]["build"]["steps"]
    e2e_cache = next(
        step for step in e2e_steps if str(step.get("uses", "")).startswith("Swatinem/rust-cache@")
    )
    timing_upload = named_step(e2e_steps, "Upload Rust build timings")
    assert timing_upload["if"] == "always()"
    assert "--timings" in named_step(e2e_steps, "Build source E2E stack")["run"]
    assert "fp -> target" in e2e_cache["with"]["workspaces"]


def test_ci_cargo_commands_use_committed_lockfiles() -> None:
    ci_body = (WORKFLOWS / "ci.yml").read_text()
    integration_body = (WORKFLOWS / "_harness-integration.yml").read_text()
    release = workflow("_deploy-build.yml")
    release_steps = release["jobs"]["build"]["steps"]
    build = named_step(release_steps, "Build immutable artifact")

    assert "cargo clippy --locked --all-targets --all-features" in ci_body
    assert "cargo test --locked --all-features" in ci_body
    assert "cargo build --locked" in ci_body
    assert "cargo test --locked --manifest-path harness/Cargo.toml" in integration_body
    assert "deployment_train.py build" in build["run"]


def test_rust_security_audit_is_narrow_on_prs_and_complete_on_schedule() -> None:
    audit = workflow("rust-security-audit.yml")
    assert "workflow_dispatch" not in audit["on"]
    # A changed per-lockfile ignore list re-audits its lockfile.
    assert audit["on"]["pull_request"]["paths"] == ["**/Cargo.lock", "**/.cargo/audit-ignore"]
    assert audit["on"]["schedule"]

    steps = audit["jobs"]["audit"]["steps"]
    install = named_step(steps, "Install cargo-audit")
    run = named_step(steps, "Audit Rust lockfiles")["run"]
    assert install["uses"] == (
        "taiki-e/install-action@82cd3e7658a6f96c86c0234aeeda1748937cb0a1"
    )
    assert install["with"]["tool"] == "cargo-audit@0.22.2"
    assert "git diff --name-only -z" in run
    assert "find . -name Cargo.lock" in run
    assert "cargo audit --file" in run
    # Ignores scoped to one lockfile come from <dir>/.cargo/audit-ignore, as
    # --ignore flags for that lockfile only.
    assert '/.cargo/audit-ignore"' in run
    assert "--ignore" in run
    # Every iteration fetches: the yanked check resolves crates against the
    # index entries fetched by its own invocation, so a no-fetch pass only
    # sees whatever the first lockfile happened to warm — each additional
    # lockfile in a PR then fails its yanked lookups. (The workflow's comment
    # may name the flag; only the invocation form is forbidden.)
    assert "cargo audit --no-fetch" not in run


def test_sandbox_libkrun_vm_linux_is_a_required_shaped_kvm_job() -> None:
    job = workflow("ci.yml")["jobs"]["sandbox-libkrun-vm-linux"]
    assert "continue-on-error" not in job and job["runs-on"] == "ubuntu-24.04"
    body = str(job)
    for needle in ("/dev/kvm", "scripts/build-init.sh", "--features embed-init,embed-libkrunfw,integration-vm",
                   "scripts/sandbox-isolation-e2e.sh", "libcap-ng-dev",
                   "iii-sandbox-contract/tests/fixtures", "diff -u"):
        assert needle in body
    assert "sandbox-libkrun-macos" in workflow("ci.yml")["jobs"]


def test_the_jail_boundary_runs_live_with_and_without_kvm() -> None:
    jobs = workflow("ci.yml")["jobs"]
    arm = jobs["sandbox-libkrun-jail-arm"]
    assert arm["runs-on"] == "ubuntu-24.04-arm" and "continue-on-error" not in arm
    steps = str(arm["steps"])
    for needle in ("BUILD_TARGET=aarch64-unknown-linux-gnu scripts/build-init.sh",
                   "sudo target/aarch64-unknown-linux-musl/release/iii-jail install",
                   "--features embed-init,integration-jail", "III_SANDBOX_BOUNDARY"):
        assert needle in steps
    assert steps.index("iii-jail install") < steps.index("--test sandbox_boundary_live")
    vm = str(jobs["sandbox-libkrun-vm-linux"]["steps"])
    assert "sudo target/x86_64-unknown-linux-musl/release/iii-jail install" in vm
    assert "for boundary in jail vm" in vm


def test_ide_is_tested_on_macos_because_it_ships_darwin_builds() -> None:
    job = workflow("ci.yml")["jobs"]["ide-macos"]
    assert job["runs-on"] == "macos-latest"
    assert job["defaults"]["run"]["working-directory"] == "ide"
    assert '"ide"' in job["if"]
    assert "cargo test --locked --all-features" in str(job["steps"])


def test_sandbox_libkrun_rust_steps_build_init_first() -> None:
    rust = str(workflow("ci.yml")["jobs"]["rust"]["steps"])
    assert "cargo test --locked --lib fails_closed" in rust
    assert rust.index("BUILD_TARGET=x86_64-unknown-linux-gnu scripts/build-init.sh") < rust.index(
        "--features embed-init,embed-libkrunfw -- -D warnings")
