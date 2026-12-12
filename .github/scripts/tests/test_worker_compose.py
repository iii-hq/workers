import tomllib
from pathlib import Path

import yaml

import _lib
import deployment_targets
import discover_changed_workers
import validate_worker


ROOT = Path(__file__).resolve().parents[3]
CATALOG = ROOT / ".deploy" / "workers.yaml"


def test_catalog_has_only_release_build_contract_and_explicit_bundle_files():
    workers = _lib.read_worker_catalog(CATALOG)
    legacy = {"language", "deploy", "manifest", "bin", "scripts", "interface_smoke", "registry_interface", "name"}
    for worker_id, worker in workers.items():
        assert set(worker.raw) == {"source", "artifact", "publish"}
        assert not legacy.intersection(worker.raw), worker_id
        for include in worker.artifact.get("include", []):
            assert (worker.path / include).is_file() or include.startswith("dist/"), (
                f"{worker_id}: include must be a source file or deterministic build output: {include}"
            )


def test_public_worker_manifests_remain_valid_and_match_release_catalog():
    errors: list[str] = []
    workers = _lib.read_worker_catalog(CATALOG)
    for worker_id, worker in workers.items():
        assert (worker.path / "iii.worker.yaml").is_file(), worker_id
        if worker.publish:
            validate_worker.validate_public_manifest(worker_id, worker, errors.append)
    assert errors == []


def test_public_harness_compose_uses_the_current_cli_contract():
    compose = yaml.safe_load((ROOT / "harness" / "worker-compose.yaml").read_text(encoding="utf-8"))
    assert "workers" not in compose
    assert "stacks" not in compose
    assert set(compose) >= {"namespace", "containers"}


def test_artifact_kind_drives_ci_language_buckets():
    workers = _lib.read_worker_catalog(CATALOG)
    assert discover_changed_workers.language_of(workers["harness"]) == "rust"
    assert discover_changed_workers.language_of(workers["claude-code"]) == "node"
    assert discover_changed_workers.language_of(workers["hermes"]) == "python"


def test_rust_frontends_are_explicit_workspace_locked_builds():
    document = yaml.safe_load(CATALOG.read_text(encoding="utf-8"))
    frontends = [
        frontend
        for worker in document["workers"].values()
        for frontend in worker["artifact"].get("frontends", [])
    ]
    assert sum(bool(worker["artifact"].get("frontends")) for worker in document["workers"].values()) == 47
    assert len(frontends) == 51
    for frontend in frontends:
        assert set(frontend) == {
            "workspace_root", "source_path", "runtime", "package_manager", "lockfile",
            "install_command", "build_command", "outputs",
        }
        assert frontend["workspace_root"] == "."
        assert frontend["runtime"] == {"name": "node", "version": "22.20.0"}
        assert frontend["package_manager"] == {"name": "pnpm", "version": "11.13.1"}
        assert frontend["lockfile"] == "pnpm-lock.yaml"
        assert frontend["install_command"] == ["pnpm", "install", "--frozen-lockfile"]
        assert frontend["build_command"] == ["pnpm", "run", "build"]
        assert frontend["outputs"] == ["dist"]


def test_rust_release_declares_every_frontend_its_build_compiles():
    # Release builds reuse only declared frontend outputs with SKIP_UI_BUILD.
    # A build.rs that returns early without CARGO_FEATURE_CONSOLE_UI compiles
    # its bundle only when the release graph turns `console-ui` on, so a path
    # dependency taken with `default-features = false` needs no frontend.
    def build_crates(crate: Path, requested: set[str], enabled: dict[Path, set[str]]) -> dict[Path, set[str]]:
        manifest = tomllib.loads((crate / "Cargo.toml").read_text(encoding="utf-8"))
        features = manifest.get("features", {})
        first_visit = crate not in enabled
        active = enabled.setdefault(crate, set())
        pending, added = list(requested), False
        while pending:
            feature = pending.pop()
            if feature not in active:
                active.add(feature)
                added = True
                pending += [item for item in features.get(feature, []) if "/" not in item and ":" not in item]
        if first_visit or added:
            forwarded: dict[str, set[str]] = {}
            for feature in active:
                for item in features.get(feature, []):
                    if "/" in item:
                        dependency, dependency_feature = item.split("/", 1)
                        forwarded.setdefault(dependency.removesuffix("?"), set()).add(dependency_feature)
            for table in [manifest, *manifest.get("target", {}).values()]:
                for section in ("dependencies", "build-dependencies"):
                    for name, dependency in table.get(section, {}).items():
                        if isinstance(dependency, dict) and "path" in dependency:
                            wanted = set(dependency.get("features", [])) | forwarded.get(name, set())
                            if dependency.get("default-features", True):
                                wanted.add("default")
                            build_crates((crate / dependency["path"]).resolve(), wanted, enabled)
        return enabled

    def compiles_bundles(crate: Path, active: set[str]) -> bool:
        build_script = crate / "build.rs"
        gated = build_script.is_file() and "CARGO_FEATURE_CONSOLE_UI" in build_script.read_text(encoding="utf-8")
        return not gated or "console-ui" in active

    document = yaml.safe_load(CATALOG.read_text(encoding="utf-8"))
    for slug, worker in document["workers"].items():
        artifact = worker["artifact"]
        if artifact["kind"] != "rust-binary":
            continue
        root_features = {"default", *artifact.get("features", [])}
        compiled = {
            (crate / bundle).relative_to(ROOT).as_posix()
            for crate, active in build_crates((ROOT / worker["source"]["path"]).resolve(), root_features, {}).items()
            if compiles_bundles(crate, active)
            for bundle in ("ui", "web", "native-ui")
            if (crate / bundle / "package.json").is_file()
        }
        declared = {frontend["source_path"] for frontend in artifact.get("frontends", [])}
        assert compiled <= declared, f"{slug}: declare {sorted(compiled - declared)} in artifact.frontends"


def test_release_toolchains_and_bundle_locks_are_explicit():
    document = yaml.safe_load(CATALOG.read_text(encoding="utf-8"))
    bundles = 0
    for slug, worker in document["workers"].items():
        artifact = worker["artifact"]
        if artifact["kind"] == "rust-binary":
            assert artifact["toolchain"] == {"name": "rust", "version": "1.97.1"}, slug
            continue
        if artifact["kind"] not in {"javascript-bundle", "python-bundle"}:
            continue
        bundles += 1
        assert set(artifact) == {
            "kind", "workspace_root", "runtime", "package_manager", "lockfile",
            "install_command", "build_command", "include",
        }, slug
        lockfile = ROOT / artifact["workspace_root"] / artifact["lockfile"]
        assert lockfile.is_file(), f"{slug}: missing explicit lockfile {lockfile}"
        if artifact["kind"] == "javascript-bundle":
            assert artifact["runtime"] == {"name": "node", "version": "22.20.0"}
            assert artifact["package_manager"]["name"] in {"pnpm", "npm"}
        else:
            assert artifact["runtime"] == {"name": "python", "version": "3.12.3"}
            assert artifact["package_manager"] == {"name": "uv", "version": "0.12.5"}
    assert bundles == 14


def test_claude_code_release_builds_its_ui_from_the_root_workspace():
    # A private claude-code workspace that re-lists ../packages/console-ui, whose
    # `catalog:` specifiers only the root workspace defines, makes the frozen
    # install reject the lockfile. The ui lives in the root workspace; the
    # worker's own pnpm-workspace.yaml is config only (pnpm >=11 reads its
    # allowBuilds there, never from package.json) and lists no packages.
    document = yaml.safe_load(CATALOG.read_text(encoding="utf-8"))
    artifact = document["workers"]["claude-code"]["artifact"]
    root_workspace = yaml.safe_load((ROOT / "pnpm-workspace.yaml").read_text(encoding="utf-8"))
    own_workspace = yaml.safe_load((ROOT / "claude-code" / "pnpm-workspace.yaml").read_text(encoding="utf-8"))

    assert artifact["workspace_root"] == "claude-code"
    assert artifact["install_command"] == ["pnpm", "install", "--frozen-lockfile"]
    assert "packages" not in own_workspace
    assert own_workspace["allowBuilds"] == {"esbuild": True}
    assert "claude-code/ui" in root_workspace["packages"]


def test_control_plane_release_builds_its_ui_from_the_root_workspace():
    document = yaml.safe_load(CATALOG.read_text(encoding="utf-8"))
    artifact = document["workers"]["control-plane"]["artifact"]
    workspace = yaml.safe_load((ROOT / "control-plane/pnpm-workspace.yaml").read_text(encoding="utf-8"))
    worker_lock = yaml.safe_load((ROOT / "control-plane/pnpm-lock.yaml").read_text(encoding="utf-8"))
    root_workspace = yaml.safe_load((ROOT / "pnpm-workspace.yaml").read_text(encoding="utf-8"))
    root_lock = yaml.safe_load((ROOT / "pnpm-lock.yaml").read_text(encoding="utf-8"))
    ui = root_lock["importers"]["control-plane/ui"]

    assert "packages" not in workspace
    assert workspace["allowBuilds"] == {"esbuild": True}
    assert set(worker_lock["importers"]) == {"."}
    assert "control-plane/ui" in root_workspace["packages"]
    assert ui["dependencies"]["@iii-dev/console-ui"] == {
        "specifier": "workspace:*", "version": "link:../../packages/console-ui",
    }
    assert artifact["workspace_root"] == "control-plane"
    assert artifact["install_command"] == ["pnpm", "install", "--frozen-lockfile"]
    assert artifact["build_command"] == ["pnpm", "run", "build:bundle"]
    assert {"dist/bundle/page.js", "dist/bundle/styles.css"} <= set(artifact["include"])


def test_worker_bundle_start_commands_target_packaged_entrypoints():
    document = yaml.safe_load(CATALOG.read_text(encoding="utf-8"))

    for worker_id in (
        "claude-code",
        "cursor",
        "opencode",
        "opengantry",
        "openwiki",
        "pi",
        "control-plane",
        "vscode",
    ):
        worker = document["workers"][worker_id]
        manifest = yaml.safe_load(
            (ROOT / worker["source"]["path"] / "iii.worker.yaml").read_text(
                encoding="utf-8"
            )
        )
        start = manifest["scripts"]["start"]

        # A source checkout may build the bundle first, behind a guard on
        # `src/` that a published artifact (no `src/`) skips. Whatever runs
        # before it, the final launch must be the packaged entrypoint.
        guard, _, launch = start.rpartition(" && ")
        if guard:
            assert guard.startswith("if [ -f src/"), worker_id
            assert guard.endswith("; fi"), worker_id
        launch = launch.strip().removeprefix("exec ")

        assert launch.startswith("node ./"), worker_id
        assert launch.removeprefix("node ./") in worker["artifact"]["include"], worker_id


def test_hermes_release_image_supports_both_linux_architectures():
    document = yaml.safe_load(CATALOG.read_text(encoding="utf-8"))
    artifact = document["workers"]["hermes"]["artifact"]

    assert artifact == {
        "kind": "oci-image",
        "context": ".",
        "dockerfile": "Dockerfile",
        "platforms": ["linux/amd64", "linux/arm64"],
    }


def test_every_rust_worker_ships_windows_or_justifies_its_absence():
    """Windows must never be lost by silent omission again.

    The deployment cutover dropped all three msvc triples from the catalog
    without anyone declaring it, and the loss only surfaced when `latest`
    stayed pinned to a pre-cutover version. A worker now either builds the
    full Windows matrix or has an audited reason for each omission.
    """
    document = yaml.safe_load(CATALOG.read_text(encoding="utf-8"))
    windows = set(deployment_targets.WINDOWS_TARGETS)
    without_windows = set()
    for slug, entry in document["workers"].items():
        artifact = entry["artifact"]
        if artifact["kind"] != "rust-binary":
            continue
        declared = windows.intersection(artifact["targets"])
        exception = artifact.get("windows_exception")
        if declared:
            # Voice's pinned transcribe.cpp runtimes ship Windows x64, not ARM64.
            expected = windows - {"aarch64-pc-windows-msvc"} if slug == "voice" else windows
            assert declared == expected, f"{slug}: unexpected Windows matrix {sorted(declared)}"
            assert not exception, f"{slug}: declares Windows targets and an exception"
        else:
            assert isinstance(exception, str) and exception.strip(), f"{slug}: silent Windows omission"
            without_windows.add(slug)
    # Workers outside this reviewed exception list must ship both Windows targets.
    assert without_windows == {
        "acp",
        "code-runner",
        "lsp",
        "tunnel",  # New Unix-only worker; child lifecycle is not supported on Windows.
        "sandbox-code-runner",
        "sandbox-libkrun",  # microVMs need KVM or Hypervisor.framework; neither exists on Windows.
        "ios-simulator",  # Drives Xcode's iOS Simulators; macOS only.
        "tmux",  # Drives the host's tmux server; tmux has no Windows build.
        "provider-antigravity",  # Drives the Antigravity CLI (agy), which ships for macOS and Linux only.
        "system",  # Reads Linux's /proc and /sys or macOS's IOKit; no Windows reader.
        "ui-runtime",  # The app's QuickJS and iiiui C, vendored, build with pthreads (the watchdog thread).
        # New workers, never published for Windows: llama.cpp from source.
        "judge-semif",
        "judge-decider",
        "judge-laya",
        "judge-clef",
        "workflow",
    }
