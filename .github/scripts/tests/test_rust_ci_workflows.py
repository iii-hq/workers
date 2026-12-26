from __future__ import annotations

import json
import os
from pathlib import Path
import re
import subprocess
import tomllib

import pytest
import yaml

import deployment_targets


GITHUB = Path(__file__).parents[2]
REPOSITORY = GITHUB.parent
WORKFLOWS = GITHUB / "workflows"
RUST_CACHE_ACTION = "Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6"
# Every fixed port CI listens on, and where it is set.
FIXED_PORTS = {
    49134: "harness/tests/e2e/run-ci.sh",
    49200: "rbac-proxy/src/config.rs",
    49234: "browser/tests/e2e/run-tests.sh",
    49271: "rbac-proxy/tests/e2e/run-tests.sh",
    49771: "sandbox-libkrun/scripts/sandbox-isolation-e2e.sh",
}
RESERVED = f"net.ipv4.ip_local_reserved_ports={','.join(map(str, FIXED_PORTS))}"


def workflow(name: str) -> dict:
    value = yaml.load((WORKFLOWS / name).read_text(), Loader=yaml.BaseLoader)
    assert isinstance(value, dict)
    return value


def composite_action(name: str) -> dict:
    value = yaml.load((GITHUB / "actions" / name / "action.yml").read_text(), Loader=yaml.BaseLoader)
    assert value["runs"]["using"] == "composite"
    return value


def named_step(steps: list[dict], name: str) -> dict:
    return next(step for step in steps if step.get("name") == name)


def test_rust_toolchain_is_pinned_to_the_last_verified_stable() -> None:
    toolchain = tomllib.loads((REPOSITORY / "rust-toolchain.toml").read_text())
    assert toolchain["toolchain"]["channel"] == "1.97.1"

    bodies = "\n".join(
        path.read_text()
        for path in [*WORKFLOWS.glob("*.yml"), *GITHUB.glob("actions/*/action.yml")]
    )
    workflow_toolchains = re.findall(r"dtolnay/rust-toolchain@([^\s]+)", bodies)
    assert workflow_toolchains
    assert set(workflow_toolchains) == {"6c977a6ca4077a0ceb28ffbe03f59d46e9ac8772"}
    assert "toolchain: 1.97.1" in bodies
    assert "toolchain: ${{ steps.metadata.outputs.toolchain_version }}" in (
        WORKFLOWS / "_deploy-build.yml"
    ).read_text()


def test_all_external_actions_are_pinned_by_commit_sha() -> None:
    for path in sorted([*WORKFLOWS.glob("*.yml"), *GITHUB.glob("actions/*/action.yml")]):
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


def test_every_push_to_main_runs_to_the_end_and_a_pull_request_only_its_last() -> None:
    concurrency = workflow("ci.yml")["concurrency"]
    assert concurrency["cancel-in-progress"] == "${{ github.event_name == 'pull_request' }}"
    assert concurrency["group"] == (
        "ci-${{ github.event_name == 'pull_request' && github.ref || github.sha }}"
    )


def test_pull_requests_test_the_fast_stack_and_main_the_one_that_ships() -> None:
    jobs = workflow("ci.yml")["jobs"]
    integration = jobs["harness-integration"]
    assert integration["with"]["profile"] == (
        "${{ github.event_name == 'push' && 'release' || 'ci' }}"
    )
    # A variable moves these jobs to a larger machine; a fork's pull request
    # never reaches it.
    for name in ("runner", "execution-runner"):
        assert integration["with"][name] == (
            "${{ !github.event.pull_request.head.repo.fork && vars.CI_LINUX_RUNNER || 'ubuntu-latest' }}"
        )
    assert set(integration["secrets"]) == {
        "CI_CACHE_ENDPOINT", "CI_CACHE_ACCESS_KEY_ID", "CI_CACHE_SECRET_ACCESS_KEY",
    }

    # main also publishes the profile pull requests build.
    warm = jobs["harness-stack-cache"]
    assert "github.event_name == 'push'" in warm["if"]
    stack = next(step for step in warm["steps"] if step.get("uses") == "./.github/actions/harness-stack")
    assert stack["with"]["profile"] == "ci"


def test_the_compile_cache_is_written_by_main_alone() -> None:
    steps = composite_action("sccache")["runs"]["steps"]
    install = named_step(steps, "Install sccache")
    assert install["continue-on-error"] == "true"
    enable = named_step(steps, "Enable sccache")
    assert enable["env"]["TRUSTED"] == (
        "${{ github.ref == 'refs/heads/main' && github.event_name == 'push' }}"
    )
    run = enable["run"]
    assert '[[ "$TRUSTED" == true ]] || export SCCACHE_S3_RW_MODE=READ_ONLY' in run
    # The job goes on without the cache, and its steps never inherit the keys.
    assert "sccache unavailable; compiling without the shared cache" in run
    exported = [line for line in run.splitlines() if "GITHUB_ENV" in line]
    assert exported and not any("KEY" in line or "SECRET" in line for line in exported)


def test_release_builds_never_read_the_ci_cache() -> None:
    for name in ("_deploy-build.yml", "build.yml"):
        body = (WORKFLOWS / name).read_text()
        assert "CI_CACHE_" not in body, name
        assert "./.github/actions/sccache" not in body, name


def test_rust_jobs_share_the_compile_cache() -> None:
    jobs = workflow("ci.yml")["jobs"]
    for job_name in ("rust", "interface-smoke"):
        steps = jobs[job_name]["steps"]
        cache = next(step for step in steps if step.get("uses") == "./.github/actions/sccache")
        assert cache["with"]["endpoint"] == "${{ secrets.CI_CACHE_ENDPOINT }}"
    # rust-cache hashes CARGO_* variables into its key: enable sccache after it.
    uses = [step.get("uses") for step in jobs["rust"]["steps"]]
    assert uses.index(RUST_CACHE_ACTION) < uses.index("./.github/actions/sccache")
    last = jobs["rust"]["steps"][-1]
    assert last["name"] == "sccache stats"
    assert "sccache --show-stats" in last["run"]

    enable = named_step(composite_action("sccache")["runs"]["steps"], "Enable sccache")["run"]
    assert "CARGO_INCREMENTAL=0" in enable
    assert "sccache rustc -vV" in enable
    assert "RUSTC_WRAPPER=sccache" in enable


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
    stack = named_step(build_steps, "Build integration stack once")
    assert stack["uses"] == "./.github/actions/harness-stack"
    assert stack["with"]["profile"] == "${{ inputs.profile }}"
    assert named_step(build_steps, "Upload stack bundle")["with"]["if-no-files-found"] == "error"
    for job_name in ("integration", "playwright"):
        job = reusable["jobs"][job_name]
        # Scenario validation reports on its own; nothing waits for it.
        assert job["needs"] == "build"
        assert named_step(job["steps"], "Download stack bundle")

    integration_run = named_step(
        reusable["jobs"]["integration"]["steps"], "Run integration scenarios"
    )["run"]
    assert "integration-run" in integration_run
    assert 'INTEGRATION_JOBS="$(nproc)"' in integration_run
    assert "cargo build" not in integration_run

    playwright_steps = reusable["jobs"]["playwright"]["steps"]
    playwright_body = "\n".join(str(step.get("run", "")) for step in playwright_steps)
    assert "cargo build" not in playwright_body


def test_playwright_suites_are_split_and_every_part_runs() -> None:
    jobs = workflow("_harness-integration.yml")["jobs"]
    for job_name, step_name in (
        ("playwright", "Run Console Playwright scenarios"),
        ("workers-settings", "Run Workers settings Playwright scenarios"),
    ):
        job = jobs[job_name]
        shards = job["strategy"]["matrix"]["shard"]
        assert job["strategy"]["fail-fast"] == "false"
        assert shards == [str(number) for number in range(1, len(shards) + 1)]
        run = named_step(job["steps"], step_name)["run"]
        assert run.endswith(f"--shard=${{{{ matrix.shard }}}}/{len(shards)}")
        # One artifact name per part: a second upload of a name fails.
        for step in job["steps"]:
            if str(step.get("uses", "")).startswith("actions/upload-artifact@"):
                assert "matrix.shard" in step["with"]["name"]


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
    assert call["with"]["use-cache"] == "${{ inputs.cache-mode == 'warm' }}"

    # Cold: no bucket endpoint, so nothing is restored nor published.
    reusable = workflow("_harness-integration.yml")
    stack = named_step(reusable["jobs"]["build"]["steps"], "Build integration stack once")
    assert stack["with"]["endpoint"] == "${{ inputs.use-cache && secrets.CI_CACHE_ENDPOINT || '' }}"
    # A cold run is cold on every cache: no prebuilt binary, no sccache.
    assert stack["with"]["compile-cache"] == "${{ inputs.use-cache }}"
    # And it is not handed the credentials.
    for name in ("access-key-id", "secret-access-key"):
        assert stack["with"][name].startswith("${{ inputs.use-cache && secrets."), name
    validate = workflow("_harness-integration.yml")["jobs"]["validate"]["steps"]
    sccache = next(step for step in validate if step.get("uses") == "./.github/actions/sccache")
    assert sccache["if"] == "inputs.use-cache"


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
    assert "`CI_LINUX_RUNNER`" in runner_docs
    assert "Integration and Playwright jobs verify\nthat bundle and run in parallel" in runner_docs
    assert "17m42 p95 against the 10-minute target" in runner_docs


def test_interface_smoke_builds_voice_in_the_release_glibc_image() -> None:
    # Voice's smoke builds its release archive, whose glibc check refuses a
    # binary built on a runner image newer than the release's build image.
    job = workflow("ci.yml")["jobs"]["interface-smoke"]
    container = re.fullmatch(
        r"\$\{\{ matrix\.worker == 'voice' && fromJSON\('(.+)'\) \|\| '' \}\}", job["container"]
    )
    assert container
    assert json.loads(container[1]) == {
        "image": deployment_targets.GLIBC_BUILD_IMAGE,
        # /proc/sys is read-only inside: its ports are reserved on creation.
        "options": f"--sysctl {RESERVED}",
    }
    # The container's default shell is sh; the steps are written for bash.
    assert job["defaults"]["run"]["shell"] == "bash"
    steps = job["steps"]
    # The bare image gets git before the checkout, or the checkout is no repository.
    prepare, checkout = steps[1:3]
    assert prepare["name"] == "Prepare the Voice build container"
    assert prepare["if"] == "matrix.worker == 'voice'"
    for tool in ("sudo", "iproute2", "git", "python3", "jq", "build-essential", "safe.directory"):
        assert tool in prepare["run"]
    assert checkout["uses"].startswith("actions/checkout@")
    # The runner's tool-cache Python does not run in the container: use the image's.
    assert "python3-yaml" in prepare["run"]
    setup_python = next(step for step in steps if step.get("uses", "").startswith("actions/setup-python@"))
    assert setup_python["if"] == "matrix.worker != 'voice'"
    # The rust job's cache holds build scripts linked against the runner's glibc.
    assert all(step.get("uses") != RUST_CACHE_ACTION for step in steps)
    build = named_step(steps, "Build Voice release archive")["run"]
    assert "sh voice/scripts/verify-linux-build.sh" in build
    # What it boots is that archive's binary.
    smoke = named_step(steps, "Interface boot smoke")["with"]["executable"]
    assert "voice/target/x86_64-unknown-linux-gnu/release/voice" in smoke


def test_every_changed_binary_worker_is_booted_once() -> None:
    jobs = workflow("ci.yml")["jobs"]
    boot = named_step(jobs["rust"]["steps"], "Interface boot smoke")
    assert boot["uses"] == "./.github/actions/interface-smoke"
    assert boot["if"] == "github.event_name == 'pull_request' && matrix.worker != 'voice'"
    names = [step.get("name") for step in jobs["rust"]["steps"]]
    # Only a worker that also booted counts as passed.
    assert names.index("Run tests") < names.index("Interface boot smoke") < names.index("Record that this content passed")
    # Go workers and Voice: discover's `smoke`.
    other = jobs["interface-smoke"]
    assert other["strategy"]["matrix"]["worker"] == "${{ fromJSON(needs.discover.outputs.smoke) }}"
    assert "github.event_name == 'pull_request'" in other["if"]
    assert named_step(other["steps"], "Interface boot smoke")["uses"] == "./.github/actions/interface-smoke"


def test_web_reader_handoff_runs_before_recording_a_pass() -> None:
    steps = workflow("ci.yml")["jobs"]["rust"]["steps"]
    handoff = named_step(steps, "Test Web page reader on a dedicated engine")
    assert handoff["if"] == "github.event_name == 'pull_request' && matrix.worker == 'web'"
    assert handoff["run"] == "bash tests/run-page-reader-engine.sh"
    assert steps.index(named_step(steps, "Interface boot smoke")) < steps.index(handoff)
    assert steps.index(handoff) < steps.index(named_step(steps, "Record that this content passed"))


def test_the_ades_cold_start_limits_run_before_it_counts_as_passed() -> None:
    steps = workflow("ci.yml")["jobs"]["rust"]["steps"]
    limits = named_step(steps, "Cold start limits (ade)")
    assert limits["if"] == "github.event_name == 'pull_request' && matrix.worker == 'ade'"
    assert "pnpm test:cold-start" in limits["run"]
    names = [step.get("name") for step in steps]
    # The smoke builds the binary and installs the engine it opens.
    assert (
        names.index("Interface boot smoke")
        < names.index("Cold start limits (ade)")
        < names.index("Record that this content passed")
    )


def test_the_smoke_boots_in_a_clean_copy_of_the_worker() -> None:
    # What the tests left in the checkout (a data/ dir) would hide the crash
    # this smoke exists for.
    start = named_step(composite_action("interface-smoke")["runs"]["steps"], "Start worker from source")["run"]
    assert 'git archive HEAD "$WORKER" | tar -x -C "$checkout"' in start
    assert 'cd "$checkout/$WORKER"' in start


def test_only_pull_requests_skip_what_already_passed() -> None:
    jobs = workflow("ci.yml")["jobs"]
    skip = named_step(jobs["discover"]["steps"], "Leave out the workers whose content already passed")
    assert skip["if"].startswith("github.event_name == 'pull_request' && ")
    assert jobs["discover"]["outputs"]["rust"] == (
        "${{ steps.remaining.outputs.rust || steps.bucket.outputs.rust }}"
    )
    record = named_step(jobs["rust"]["steps"], "Record that this content passed")
    assert record["if"] == "github.event_name == 'pull_request'"


def test_interface_smoke_bounds_each_engine_readiness_probe() -> None:
    steps = composite_action("interface-smoke")["runs"]["steps"]
    run = named_step(steps, "Start III engine")["run"]

    assert "deadline=$((SECONDS + 60))" in run
    assert "while (( SECONDS < deadline )); do" in run
    assert (
        "timeout --signal=KILL 5s iii call 'engine::workers::list' "
        "--json '{}' >/dev/null 2>&1"
    ) in run


def test_fixed_ports_are_reserved_before_any_connection() -> None:
    # A reservation doesn't free a port that a connection already has.
    for port, source in FIXED_PORTS.items():
        assert str(port) in (REPOSITORY / source).read_text(), source
    reserving, booting = set(), set()
    for path in WORKFLOWS.glob("*.yml"):
        for name, job in workflow(path.name)["jobs"].items():
            steps = job.get("steps", [])
            if any(step.get("uses") == "./.github/actions/interface-smoke" for step in steps):
                booting.add((path.name, name))
            names = [step.get("name") for step in steps]
            if "Reserve the fixed ports" not in names:
                continue
            reserving.add((path.name, name))
            index = names.index("Reserve the fixed ports")
            assert steps[index]["run"].splitlines() == [
                f"sudo sysctl -w {RESERVED}",
                # Whoever has the engine's port at this point keeps it: the log names them.
                "sudo ss -Htanp 'sport = :49134'",
            ], (path.name, name)
            # The quickstart refuses a foreign actor before anything else.
            first = ["Validate Release Control dispatch"] if path.name == "harness-quickstart.yml" else []
            assert names[:index] == first, (path.name, name)
            # The job's own default folder doesn't exist before the checkout.
            if "working-directory" in job.get("defaults", {}).get("run", {}):
                assert steps[index]["working-directory"] == "${{ github.workspace }}", (path.name, name)
    assert booting == {("ci.yml", "rust"), ("ci.yml", "interface-smoke")}
    assert reserving == booting | {
        ("ci.yml", "sandbox-libkrun-vm-linux"),
        ("_worker-e2e.yml", "e2e"),
        ("browser-scrapling-e2e.yml", "e2e"),
        ("database-e2e.yml", "e2e"),
        ("harness-quickstart.yml", "quickstart"),
        ("ide-e2e.yml", "e2e"),
        ("rbac-proxy-e2e.yml", "e2e"),
        ("storage-e2e.yml", "e2e"),
        ("storage-e2e.yml", "script-tests"),
    }


@pytest.mark.parametrize(("engine_log", "error"), [
    ("address 0.0.0.0:49134 is already in use", "Port 49134 is already in use, held by: "),
    # Worded some other way, the wait runs out and the holder is named there.
    ("cannot listen", "iii engine did not become ready. Port 49134 was held by: "),
])
def test_interface_smoke_names_who_holds_the_engine_port(
    tmp_path: Path, engine_log: str, error: str
) -> None:
    holder = 'ESTAB 0 0 10.1.0.4:49134 140.82.112.3:443 users:(("cargo",pid=71,fd=9))'
    for name, body in {
        "sudo": 'exec "$@"',
        "ss": f"echo '{holder}'",
        # The engine as it behaves without its port: it logs and stays up.
        "iii": f'[[ "$1" == call ]] && exit 1; echo "{engine_log}"; exec sleep 20',
    }.items():
        stub = tmp_path / name
        stub.write_text(f"#!/usr/bin/env bash\n{body}\n")
        stub.chmod(0o755)
    steps = composite_action("interface-smoke")["runs"]["steps"]
    start = named_step(steps, "Start III engine")["run"]
    result = subprocess.run(
        ["bash", "-c", start.replace("SECONDS + 60", "SECONDS + 3")],
        cwd=tmp_path, env={**os.environ, "PATH": f"{tmp_path}:{os.environ['PATH']}"},
        stdout=subprocess.PIPE, text=True, timeout=15,
    )
    assert result.returncode == 1
    assert result.stdout.startswith(f"::error::{error}{holder}\n")


def test_interface_smoke_reads_and_asserts_the_workers_observers() -> None:
    steps = composite_action("interface-smoke")["runs"]["steps"]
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

    assert "https://install.iii.dev/iii/main/install.sh" in install["run"]
    assert 'sh "$installer" --rc' in install["run"]
    assert "command -v iii" in install["run"]
    assert "III_ENGINE_VERSION" in install["run"]
    assert "Build pinned engine" not in {step.get("name") for step in steps}
    assert "integration-engine-src" not in (WORKFLOWS / "_harness-integration.yml").read_text()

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
                # Anonymous GitHub API calls share 60 an hour per runner address.
                assert effective_env.get("GITHUB_TOKEN"), (path.name, job_name, step.get("name"))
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
                    assert tag == "iii-alpha/v0.28.1-alpha.3", (path.name, job_name, tag)
                elif "'harness'" in str(tag):
                    # The harness's tests need an iii 0.28 engine
                    # (isolated_engine_028); iii-cloud keeps the release.
                    assert tag == (
                        "${{ matrix.worker == 'harness' && 'iii/v0.28.0'"
                        " || env.III_RELEASE_TAG }}"
                    ), (path.name, job_name, step.get("name"), tag)
                    assert doc["env"]["III_RELEASE_TAG"] == "iii/v0.27.0"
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


def test_the_harness_tests_run_side_by_side_and_leave_none_out() -> None:
    steps = workflow("ci.yml")["jobs"]["rust"]["steps"]
    assert "matrix.worker != 'harness'" in named_step(steps, "Run tests")["if"]
    run = named_step(steps, "Run tests (harness)")["run"]
    selections = re.findall(r"^start \w+ (.+)$", run, re.M)
    # `cargo test` alone: the library, the binaries, tests/ and the doc tests.
    assert selections == ["--lib --bins", "--test '*'", "--doc"]
    assert 'exit "$failed"' in run


def test_mesh_tests_run_once_across_its_parts_and_a_failure_shows() -> None:
    jobs = workflow("mesh-e2e.yml")["jobs"]
    parts = jobs["e2e"]["strategy"]["matrix"]["include"]
    # One pattern, selected by one part and skipped by the other.
    assert sorted(part["flag"] for part in parts) == ["-run", "-skip"]
    suite = named_step(jobs["e2e"]["steps"], "Run real mesh suite without privileged networking")
    assert suite["run"].count("'^TestE2EPeerToPeer$'") == 1
    assert "set -o pipefail" in suite["run"]
    workers = named_step(jobs["build"]["steps"], "Get the real workers")
    assert workers["uses"] == "./.github/actions/harness-stack"
    for binary in workers["with"]["binaries"].split():
        assert f'"$bin/{binary}"' in suite["run"], binary


def test_engine_installs_require_only_iii() -> None:
    steps = workflow("_worker-e2e.yml")["jobs"]["build"]["steps"]
    run_ci = (REPOSITORY / "harness/tests/e2e/run-ci.sh").read_text().splitlines()
    texts = [named_step(steps, "Install published iii release")["run"],
             named_step(steps, "Package E2E binaries")["run"],
             "\n".join(line for line in run_ci if not line.lstrip().startswith("#"))]
    for text in texts:
        assert not re.search(r"iii-(init|worker)(?![-\w])", text), text[:120]


def test_slow_rust_builds_upload_cargo_timing_reports() -> None:
    integration = workflow("_harness-integration.yml")
    integration_steps = integration["jobs"]["build"]["steps"]
    timing_upload = named_step(integration_steps, "Upload Rust build timings")
    # A run served whole by the cache compiles nothing and has no report.
    assert timing_upload["if"] == "always() && steps.stack.outputs.built != ''"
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
                   "door_ci.sh install target/aarch64-unknown-linux-musl/release",
                   "features=embed-init,integration-jail", "III_SANDBOX_BOUNDARY"):
        assert needle in steps
    assert steps.index("door_ci.sh install") < steps.index("--test sandbox_boundary_live")
    vm = str(jobs["sandbox-libkrun-vm-linux"]["steps"])
    assert "door_ci.sh install target/x86_64-unknown-linux-musl/release" in vm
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


# What a draft pull request runs: every other job waits for it to be ready.
LIGHT_JOBS = {
    ("ci.yml", "scripts-tests"),
    ("ci.yml", "terminology"),
    ("ci.yml", "discover"),
    ("ci.yml", "pr-checks"),
    ("ci.yml", "provider-contract-gate"),
    ("harness-template.yml", "validate"),
    ("link-check.yml", "iii-dev-links"),
    ("publish-kits.yml", "changed"),
    ("publish-kits.yml", "kit"),
    ("rust-security-audit.yml", "audit"),
}


def test_a_draft_pull_request_runs_only_the_light_jobs() -> None:
    bucket = next(s for s in workflow("ci.yml")["jobs"]["discover"]["steps"] if s.get("id") == "bucket")
    assert bucket["env"]["DRAFT"] == "${{ github.event.pull_request.draft }}"
    assert "args+=(--draft)" in bucket["run"]

    light = set()
    for path in sorted(WORKFLOWS.glob("*.yml")):
        value = workflow(path.name)
        if not isinstance(value["on"], dict) or "pull_request" not in value["on"]:
            continue
        types = (value["on"]["pull_request"] or {}).get("types", [])
        if types in (["closed"], ["labeled"]):
            continue
        gated: set[str] = set()
        for name, job in value["jobs"].items():
            condition = job.get("if", "")
            needs = job.get("needs", [])
            needs = {needs} if isinstance(needs, str) else set(needs)
            # ci.yml's heavy jobs run on what `discover --draft` leaves empty.
            selected = path.name == "ci.yml" and re.search(
                r"needs\.discover\.outputs\.(?!changed_workers|source_changed|any)", condition
            )
            other_event = re.search(r"github\.event_name == '(push|schedule)'", condition)
            # `always()` runs a job although the ones it needs were skipped.
            waits = needs & gated and "always()" not in condition
            if "!github.event.pull_request.draft" in condition or selected or other_event or waits:
                gated.add(name)
            else:
                light.add((path.name, name))
        if gated:
            # Without this type, marking the pull request ready would start nothing.
            assert "ready_for_review" in types, path.name
    assert light == LIGHT_JOBS


def test_the_live_model_suites_run_on_the_label_alone() -> None:
    e2e = workflow("harness-e2e.yml")
    assert e2e["on"] == {"pull_request": {"types": ["labeled"]}}
    # Another label must not cancel a running suite, nor a fork start one.
    assert "github.event.label.name" in e2e["concurrency"]["group"]
    condition = e2e["jobs"]["discover"]["if"]
    assert "github.event.label.name == 'e2e'" in condition
    assert "head.repo.full_name == github.repository" in condition
    for name in ("harness-e2e", "memory-e2e"):
        assert e2e["jobs"][name]["needs"] == "discover"
    assert "verify-stack" not in (WORKFLOWS / "ci.yml").read_text()
