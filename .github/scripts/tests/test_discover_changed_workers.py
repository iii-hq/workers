from __future__ import annotations

import json
import sys
from pathlib import Path

import pytest


SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))

import discover_changed_workers as discover  # noqa: E402


@pytest.mark.parametrize("source", ["secrets/src/store.rs", "state/src/functions.rs"])
def test_codex_contract_runs_for_session_backend_changes(source: str) -> None:
    assert discover.provider_contract_selection(
        [source], {"provider-openai-codex", "provider-openai"}
    ) == ["provider-openai-codex"]


def test_codex_backend_documentation_does_not_run_contracts() -> None:
    assert discover.provider_contract_selection(
        ["secrets/README.md", "state/README.md"], {"provider-openai-codex"}
    ) == []


def test_a_worker_before_its_first_release_is_tested_and_a_deprecated_one_is_not() -> None:
    tested = discover.tested_workers(SCRIPTS.parents[1])
    assert discover._lib.UNRELEASED_WORKERS <= tested.keys()
    assert not any(tested[worker].publish for worker in discover._lib.UNRELEASED_WORKERS), (
        "a published worker is tested anyway: take it out of UNRELEASED_WORKERS"
    )
    assert "lsp" not in tested


def harness_changed(files: list[str]) -> bool:
    return discover.suite_changed(
        files,
        set(),
        discover.INTEGRATION_WORKERS,
        discover.INTEGRATION_INFRA_PATHS,
        discover.INTEGRATION_EXCLUDED_PREFIXES,
    )


def test_harness_ignores_worker_release_metadata() -> None:
    assert harness_changed(["ade/Cargo.toml", "ade/Cargo.lock"]) is False


def test_store_screenshots_are_worker_metadata() -> None:
    assert discover.is_metadata("screenshots/screenshots.yaml")
    assert discover.is_metadata("screenshots/android-board.webp")
    assert discover.is_metadata("screenshots/phone/board.png")
    assert not discover.is_metadata("src/screenshots.rs")
    assert not discover.is_metadata("ui/screenshots/board.png")
    assert harness_changed(["ade/screenshots/screenshots.yaml", "ade/screenshots/board.png"]) is False


@pytest.mark.parametrize(
    "source", ["ade/src/main.rs", "cron/ui/src/lib/api.ts", "approval-gate/src/main.rs"]
)
def test_harness_runs_for_worker_source_changes(source: str) -> None:
    assert harness_changed([source]) is True


def test_harness_runs_for_integration_infrastructure_changes() -> None:
    assert harness_changed([".github/workflows/_harness-integration.yml"]) is True


def test_crate_dependents_follow_crates_that_depend_on_the_crate(tmp_path: Path) -> None:
    manifests = {
        "crates/native/Cargo.toml": "",
        "crates/runtime/Cargo.toml": 'native = { path = "../native" }',
        "direct/Cargo.toml": 'native = { path = "../crates/native" }',
        "through/Cargo.toml": 'runtime = { path = "../crates/runtime" }',
        "other/Cargo.toml": "",
    }
    for path, text in manifests.items():
        (tmp_path / path).parent.mkdir(parents=True, exist_ok=True)
        (tmp_path / path).write_text(text)
    workers = {"direct", "through", "other"}
    assert discover.crate_dependents(tmp_path, "native", workers) == ["direct", "through"]
    assert discover.crate_dependents(tmp_path, "runtime", workers) == ["through"]


def test_a_fixture_another_crate_loads_runs_that_crate(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(
        discover, "changed_files", lambda base, head: ["judge-laya/tests/fixtures/tiny.reference.gguf"]
    )
    assert discover.main(["--base", "main"]) == 0
    assert "llama-native" in json.loads(capsys.readouterr().out)["crates"]


def test_shared_test_support_runs_the_workers_that_compile_it(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(
        discover, "changed_files", lambda base, head: ["judge-typesafe/tests/support/fake_engine.rs"]
    )
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert {"judge", "judge-openai", "judge-typesafe"} <= set(payload["by_language"]["rust"])
    assert "judge-provider" in payload["crates"]
    assert payload["source_changed"] == ["judge-typesafe"]


@pytest.mark.parametrize(
    ("path", "reader"),
    [
        ("memory/tests/fixtures/automatic-model-cases.json", "memory-consolidate"),
        ("memory/tests/fixtures/ticket-key-cases.json", "memory-consolidate"),
        ("llm-router/tests/writing_prompts/kinds/ide.json", "ide"),
        ("harness/tests/golden/agents-never-call.txt", "code-runner"),
    ],
)
def test_a_shared_case_table_runs_the_worker_that_reads_it(
    path: str, reader: str, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(discover, "changed_files", lambda base, head: [path])
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert {path.split("/")[0], reader} <= set(payload["changed_workers"])
    assert reader not in payload["source_changed"]


@pytest.mark.parametrize(
    "path", ["iii-permissions.yaml", "approval-gate/Cargo.toml", "approval-gate/src/decision.rs"]
)
def test_the_root_policy_and_the_gate_matcher_run_fp(
    path: str, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(discover, "changed_files", lambda base, head: [path])
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert "fp" in payload["changed_workers"]
    assert "fp" not in payload["source_changed"]
    if path == "iii-permissions.yaml":
        assert {"approval-gate", "opengantry", "workflow"} <= set(payload["changed_workers"])
        assert "opengantry" in payload["by_language"]["node"]


@pytest.mark.parametrize("path", ["fp/Cargo.toml", "fp/src/util.rs"])
def test_fp_sources_run_the_workflow_suite(
    path: str, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(discover, "changed_files", lambda base, head: [path])
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert {"fp", "workflow"} <= set(payload["changed_workers"])
    assert "workflow" not in payload["source_changed"]


def test_package_dependents_find_workers_whose_sub_projects_depend_on_the_package(tmp_path: Path) -> None:
    files = {
        "packages/native-ui/package.json": '{"name": "@iii-dev/native-ui"}',
        "app/native-ui/package.json": '{"dependencies": {"@iii-dev/native-ui": "workspace:*"}}',
        "top/package.json": '{"devDependencies": {"@iii-dev/native-ui": "workspace:*"}}',
        "console/ui/package.json": '{"dependencies": {"@iii-dev/console-ui": "workspace:*"}}',
        "plain/Cargo.toml": "",
    }
    for path, text in files.items():
        (tmp_path / path).parent.mkdir(parents=True, exist_ok=True)
        (tmp_path / path).write_text(text)
    workers = {"app", "top", "console", "plain"}
    assert discover.package_dependents(tmp_path, "native-ui", workers) == ["app", "top"]
    assert discover.package_dependents(tmp_path, "missing", workers) == []


def test_native_ui_job_runs_for_the_sdk_the_apps_the_crate_and_the_workspace() -> None:
    for path in (
        "packages/native-ui/src/list.ts",
        "browser/native-ui/src/app.tsx",
        "crates/native-ui/src/lib.rs",
        "crates/widget-compiler/native-ui/src/iii.ts",
        "cockpit/src/dashboard/widgets.json",
        "cockpit/src/dashboard/catalog.rs",
        "cockpit/tests/dashboard/say.mjs",
        "pnpm-lock.yaml",
        "pnpm-workspace.yaml",
        ".github/workflows/ci.yml",
    ):
        assert discover.native_ui_changed([path]) is True, path
    for path in (
        "browser/src/main.rs",
        "browser/ui/page.tsx",
        "cockpit/README.md",
        "cockpit/src/widgets/broker.rs",
        "packages/console-ui/index.d.ts",
        "README.md",
    ):
        assert discover.native_ui_changed([path]) is False, path


def test_an_sdk_change_rebuilds_the_workers_that_bundle_it(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(discover, "changed_files", lambda base, head: ["packages/native-ui/src/list.ts"])
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert "browser" in payload["by_language"]["rust"]
    assert payload["source_changed"] == []
    assert payload["native_ui"] is True


def test_a_console_ui_change_rebuilds_the_workers_whose_ui_bundles_it(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(discover, "changed_files", lambda base, head: ["packages/console-ui/format.mjs"])
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert {"state", "workflow", "ade"} <= set(payload["by_language"]["rust"])
    assert payload["source_changed"] == []


@pytest.mark.parametrize(
    ("changed", "expected"),
    [
        ("packages/editor-prefs/src/index.ts", {"ade", "ide"}),
        ("packages/terminal-font/src/index.ts", {"ade", "ide", "tmux"}),
        ("packages/agent-terminal-ui/src/index.tsx", {"claude-code", "pi"}),
    ],
)
def test_a_bundled_prefs_package_change_rebuilds_the_workers_whose_ui_bundles_it(
    changed: str,
    expected: set[str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(discover, "changed_files", lambda base, head: [changed])
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert set(payload["changed_workers"]) == expected
    assert payload["source_changed"] == []


def test_a_traces_ui_change_rebuilds_ade(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(
        discover, "changed_files", lambda base, head: ["packages/traces-ui/src/TracesView.tsx"]
    )
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert "ade" in payload["by_language"]["rust"]
    assert payload["source_changed"] == []
    assert payload["traces_ui"] is True
    assert payload["native_ui"] is False


@pytest.mark.parametrize(
    "path",
    [
        "packages/traces-ui/src/host.tsx",
        "packages/console-ui/format.mjs",
        "biome.json",
        "pnpm-lock.yaml",
    ],
)
def test_traces_ui_runs_for_its_inputs(path: str) -> None:
    assert discover.traces_ui_changed([path]) is True, path


@pytest.mark.parametrize(
    "path",
    [
        "packages/native-ui/src/list.ts",
        "ade/web/src/App.tsx",
        "ade/web/src/lib/iii-client.ts",
        "ade/web/src/lib/icon-size-conformance.test.ts",
        "ade/web/vite.config.ts",
        "harness/src/main.rs",
    ],
)
def test_traces_ui_skips_other_changes(path: str) -> None:
    assert discover.traces_ui_changed([path]) is False, path


def test_a_native_ui_web_change_runs_only_the_docs_job(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    # The web host and the docs site are bundled into no worker: no rust build, no SDK job.
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(
        discover, "changed_files", lambda base, head: ["packages/native-ui-web/src/render/data.tsx"]
    )
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert payload["native_ui_docs"] is True
    assert payload["native_ui"] is False
    assert payload["traces_ui"] is False
    assert payload["changed_workers"] == []


@pytest.mark.parametrize(
    "path",
    [
        "packages/native-ui-web/src/render/view.tsx",
        "packages/native-ui-docs/examples/chart.tsx",
        "packages/native-ui-docs/src/app/layout.tsx",
        "queue/native-ui/src/app.tsx",
        "kanban/native-ui/test/fake.ts",
        "kanban/tests/fixtures/board.json",
        "packages/native-ui/catalog.json",
        "packages/native-ui/src/build.ts",
        "biome.json",
        "pnpm-lock.yaml",
        "package.json",
        ".github/workflows/ci.yml",
    ],
)
def test_native_ui_docs_runs_for_its_inputs(path: str) -> None:
    assert discover.native_ui_docs_changed([path]) is True, path


@pytest.mark.parametrize(
    "path",
    [
        "browser/native-ui/src/app.tsx",
        "crates/native-ui/src/lib.rs",
        "packages/traces-ui/src/host.tsx",
        "packages/console-ui/format.mjs",
        "ade/web/src/App.tsx",
        "README.md",
    ],
)
def test_native_ui_docs_skips_other_changes(path: str) -> None:
    assert discover.native_ui_docs_changed([path]) is False, path


def test_native_ui_docs_runs_for_every_worker_the_site_shows() -> None:
    shown = Path(__file__).resolve().parents[3] / "packages/native-ui-docs/showcase/workers"
    assert sorted(f.stem for f in shown.glob("*.ts")) == sorted(discover.NATIVE_UI_DOCS_WORKERS)


@pytest.mark.parametrize(
    "path",
    ["packages/native-ui-web/src/index.ts", "packages/native-ui-docs/src/app/page.tsx"],
)
def test_the_web_host_and_docs_site_skip_the_other_package_jobs(path: str) -> None:
    assert discover.native_ui_changed([path]) is False, path
    assert discover.traces_ui_changed([path]) is False, path
    assert discover.ade_web_changed([path]) is False, path


@pytest.mark.parametrize(
    "path",
    [
        "ade/web/src/App.tsx",
        "ade/web/src/lib/icon-size-conformance.test.ts",
        "ade/web/vite.config.ts",
        "ade/ui/src/catalog/index.ts",
        "iii-directory/ui/styles.css",
        "ide/ui/src/page/EditorPane.tsx",
        "packages/traces-ui/src/host.tsx",
        "packages/console-ui/format.mjs",
        "packages/editor-prefs/index.ts",
        "packages/terminal-font/src/index.ts",
        "crates/mention-contract/fixtures/tokens.json",
        "crates/attachment-names/fixtures/sentences.json",
        "acp-client/src/builtin.rs",
        "session-manager/tests/stored-names.json",
        "judge/assets/marks/laya.svg",
        "provider-openai/assets/icon.svg",
        "pnpm-lock.yaml",
        "package.json",
    ],
)
def test_ade_web_runs_for_its_inputs(path: str) -> None:
    assert discover.ade_web_changed([path]) is True, path


@pytest.mark.parametrize(
    "path",
    [
        "ade/src/main.rs",
        "workflow/src/lib.rs",
        "workflow/tests/fixtures/flat_start_cases.json",
        "harness/src/main.rs",
        "browser/native-ui/src/app.tsx",
        "README.md",
    ],
)
def test_ade_web_skips_other_changes(path: str) -> None:
    assert discover.ade_web_changed([path]) is False, path


def test_a_worker_ui_change_runs_the_ade_web_suite(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str], github_output: Path
) -> None:
    # The ADE selection scan reads worker UI stylesheets (iii-directory's among them).
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.setattr(discover, "changed_files", lambda base, head: ["iii-directory/ui/styles.css"])
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert payload["ade_web"] is True
    assert "ade_web=true" in github_output.read_text().splitlines()
    # A key typo on either side would skip the job on every run, silently.
    ci = Path(".github/workflows/ci.yml").read_text()
    assert "${{ steps.bucket.outputs.ade_web }}" in ci
    assert "needs.discover.outputs.ade_web == 'true'" in ci


@pytest.mark.parametrize(
    ("path", "runs"),
    [
        ("ade/web/src/components/chat/MessageList.tsx", True),
        ("ade/web/e2e/stress/transcript-page.ts", True),
        ("ade/web/package.json", True),
        ("ade/ui/src/catalog/index.ts", False),
        ("iii-directory/ui/styles.css", False),
        ("packages/console-ui/format.mjs", False),
        ("pnpm-lock.yaml", False),
        (".github/workflows/ci.yml", False),
    ],
)
def test_the_lists_run_in_a_browser_only_for_the_console_itself(
    path: str,
    runs: bool,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    github_output: Path,
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.setattr(discover, "changed_files", lambda base, head: [path])
    assert discover.main(["--base", "main"]) == 0
    assert json.loads(capsys.readouterr().out)["ade_lists"] is runs
    assert f"ade_lists={str(runs).lower()}" in github_output.read_text().splitlines()
    ci = Path(".github/workflows/ci.yml").read_text()
    assert "${{ steps.bucket.outputs.ade_lists }}" in ci
    assert "needs.discover.outputs.ade_lists == 'true'" in ci


def test_sdk_docs_alone_rebuild_no_worker(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    monkeypatch.delenv("GITHUB_OUTPUT", raising=False)
    monkeypatch.setattr(discover, "changed_files", lambda base, head: ["packages/native-ui/README.md"])
    assert discover.main(["--base", "main"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert payload["changed_workers"] == []


def test_a_draft_selects_no_heavy_job(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str], tmp_path: Path
) -> None:
    monkeypatch.chdir(SCRIPTS.parents[1])
    # ci.yml turns every suite on; a worker and a crate fill the matrices, and
    # only the console's own sources turn its lists on.
    files = [
        ".github/workflows/ci.yml",
        "harness/src/main.rs",
        "crates/llama-native/src/lib.rs",
        "ade/web/src/App.tsx",
    ]
    monkeypatch.setattr(discover, "changed_files", lambda base, head: files)

    def outputs(*args: str) -> dict[str, object]:
        path = tmp_path / f"output{len(args)}"
        monkeypatch.setenv("GITHUB_OUTPUT", str(path))
        assert discover.main(["--base", "main", *args]) == 0
        capsys.readouterr()
        return {k: json.loads(v) for k, v in (line.split("=", 1) for line in path.read_text().splitlines())}

    ready, draft = outputs(), outputs("--draft")
    light = {"changed_workers", "source_changed"}
    assert "harness" in draft["changed_workers"]
    assert {key: draft[key] for key in light} == {key: ready[key] for key in light}
    assert ready["rust"] and ready["crates"] and ready["integration_changed"] and ready["ade_lists"]
    assert not any(value for key, value in draft.items() if key not in light | {"any"})
