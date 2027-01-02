#!/usr/bin/env python3
"""Discover worker folders that changed between two git refs.

Outputs a JSON object to stdout AND (if $GITHUB_OUTPUT is set) writes keys:
    changed_workers               : all workers with any change
    source_changed                : workers whose change wasn't only metadata
    rust / go / node / python     : language buckets (subset of changed_workers)
    integration_changed          : bool, did an integration-stack input change
    llm_router_integration        : bool, must the live llm-router suite run
    provider_contract            : providers whose hermetic contract must run
    crates                        : shared crates/<name> dirs with source changes
    native_ui                     : bool, must the native-ui job (SDK + apps) run
    traces_ui                     : bool, must the traces-ui package job run
    native_ui_docs                : bool, must the native-ui web host + docs site job run
    ade_web                       : bool, must the ADE console's vitest job run
    ade_lists                     : bool, must the console's lists run in a browser
    any                           : bool, any worker or crate change

With --draft (a draft pull request) only changed_workers and source_changed, what
the light checks read, are filled in; every other key selects nothing.
"""
from __future__ import annotations

import argparse
import fnmatch
import json
import os
import pathlib
import subprocess
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import _lib  # noqa: E402

# Files inside a worker dir that DON'T count as a real source change. If the
# only files a worker touched match these globs, version-bump + tests/ gates
# in pr-checks downgrade to notices.
METADATA_GLOBS = (
    "README.md",
    "AGENTS.md",
    "AGENTS-*.md",
    "Cargo.lock",
    "Cargo.toml",
    # Store screenshots and their list (worker_screenshots.py): published with
    # the next version. No worker builds them in today; one whose build read
    # them (an image whose Dockerfile copied the folder, say) would need its
    # own rule here.
    "screenshots/*",
)

# Top-level dirs we never treat as workers, regardless of contents.
IGNORE_DIRS = {".git", ".github", "registry", "target", "node_modules"}

# The integration suite boots this stack directly. Its path gate is separate
# from the per-worker matrices, which only contain directly changed workers.
INTEGRATION_WORKERS = {
    "harness",
    "queue",
    "session-manager",
    "context-manager",
    "iii-directory",
    "state",
    "ade",
    # The Cron page's calls through the gate: ade/web/e2e/cron-schedule-calls.spec.ts.
    "cron",
    "approval-gate",
}
INTEGRATION_DOC_GLOBS = (
    "README.md",
    "**/README.md",
    "AGENTS.md",
    "AGENTS-*.md",
    "**/AGENTS.md",
    "**/AGENTS-*.md",
)
INTEGRATION_INFRA_PATHS = {
    ".github/actions/harness-stack/action.yml",
    ".github/actions/sccache/action.yml",
    ".github/scripts/ci_cache.py",
    ".github/scripts/harness_stack.mk",
    ".github/scripts/harness_stack_build.sh",
    ".github/scripts/harness_stack_bundle.sh",
    ".github/scripts/discover_changed_workers.py",
    ".github/workflows/ci.yml",
    ".github/workflows/_harness-integration.yml",
    ".github/workflows/cache-cleanup.yml",
}
INTEGRATION_EXCLUDED_PREFIXES = (
    "harness/tests/e2e/",
    "harness/tests/quickstart/",
)

# The llm-router owns a separate real-engine lifecycle suite. Keep this gate
# independent from Harness Integration: that stack intentionally substitutes a
# ScriptedRouter and therefore cannot validate router transport/lifecycle bugs.
LLM_ROUTER_INTEGRATION_WORKERS = {"llm-router"}
LLM_ROUTER_INTEGRATION_INFRA_PATHS = {
    ".github/scripts/discover_changed_workers.py",
    ".github/workflows/ci.yml",
}

# Hermetic provider contracts run the real engine, llm-router, and selected
# provider against a loopback HTTP/SSE upstream. Direct provider changes stay
# narrow; shared router/testkit/CI changes fan out to every supported provider.
PROVIDER_CONTRACT_WORKERS = {
    "provider-anthropic",
    "provider-claude-code",
    "provider-command-code",
    "provider-deepseek",
    "provider-kimi",
    "provider-openai",
    "provider-openai-codex",
    "provider-openrouter",
    "provider-xai",
    "provider-zai",
}
PROVIDER_CONTRACT_SHARED_PREFIXES = (
    "llm-router/",
    "crates/provider-integration-testkit/",
)
PROVIDER_CONTRACT_INFRA_PATHS = {
    ".github/scripts/discover_changed_workers.py",
    ".github/workflows/ci.yml",
}

# Shared Rust crates live under crates/<name>/ and are not catalog workers. A
# source change there (1) reports the crate in the `crates`
# bucket so ci.yml's crate lint+test job runs it, and (2) fans out to every
# worker whose Cargo.toml declares a path dependency on it: dependents join
# the matrix but not source_changed (no version-bump gate on the PR author).
CRATES_DIR = "crates"

# crates/<name> suites that load other workers' test fixtures: a change to
# one of these paths also runs the crate's own suite.
CRATE_FIXTURE_PREFIXES = {
    "llama-native": (
        "judge-clef/tests/fixtures/",
        "judge-decider/tests/fixtures/",
        "judge-laya/tests/fixtures/",
    ),
    "judge-provider": ("judge-typesafe/tests/support/",),
}

# Worker test support or fixtures that other workers' code compiles through
# #[path] or include_str!: a change under the prefix (or to the exact file)
# also runs those workers' lint+test (as forced picks, never source_changed).
SHARED_TEST_SUPPORT = {
    "judge-typesafe/tests/support/": ("judge", "judge-openai"),
    "memory/tests/fixtures/automatic-model-cases.json": ("memory-consolidate",),
    "memory/tests/fixtures/ticket-key-cases.json": ("memory-consolidate",),
    # The rules ide brings for its texts, as the router's weekly run has them.
    "llm-router/tests/writing_prompts/kinds/ide.json": ("ide",),
    # What the harness bars for agents, code-runner bars for scripts.
    "harness/tests/golden/agents-never-call.txt": ("code-runner",),
    # approval-gate, fp, opengantry (a Node test) and workflow each have a test that
    # reads the root file; fp's uses the approval gate's matcher, and fp/Cargo.lock locks
    # the gate's dependencies.
    "iii-permissions.yaml": ("approval-gate", "fp", "opengantry", "workflow"),
    "approval-gate/Cargo.toml": ("fp",),
    "approval-gate/src/": ("fp",),
    # workflow's orchestration tests run function nodes through fp's transforms,
    # and workflow/Cargo.lock locks fp's dependencies.
    "fp/Cargo.toml": ("workflow",),
    # identity's end-to-end tests run a member's secrets worker and the proxy in front of a team.
    # chat-client's run those, identity and chat-server.
    "rbac-proxy/": ("identity", "chat-client"),
    "secrets/": ("identity", "chat-client"),
    "identity/Cargo.toml": ("chat-client",),
    "identity/src/": ("chat-client",),
    "chat-server/Cargo.toml": ("chat-client",),
    "chat-server/src/": ("chat-client",),
    # iii-directory bundles the base kit's Default as its built-in `default`.
    "kits/base/agents/default.md": ("iii-directory",),
    # Its built-in `iii` is the harness's own prompt, word for word, and a test holds the two together.
    "harness/prompts/default.txt": ("iii-directory",),
    "fp/src/": ("workflow",),
}

# Shared JS packages (packages/<dir>/) whose code ends up INSIDE a worker's
# binary: the worker's build.rs builds a sub-project that bundles the package
# (packages/native-ui → <worker>/native-ui/dist/native.js, embedded with
# include_str!; packages/traces-ui → ade/web/dist, embedded by rust-embed;
# packages/console-ui's /format, /hooks and /ui-classes subpaths, and its
# shared builder, → <worker>/ui/dist/page.js; its root module stays external,
# served by the console; packages/editor-prefs and packages/terminal-font →
# the ade, ide and tmux ui/dist bundles; packages/agent-terminal-ui → the
# claude-code and pi ui/dist bundles). A source change there fans out, like a
# crate's, to every worker with a sub-project whose package.json depends on the
# package (found by name, so a new worker needs no edit here).
PACKAGES_DIR = "packages"
BUNDLED_PACKAGES = (
    "native-ui",
    "traces-ui",
    "console-ui",
    "editor-prefs",
    "terminal-font",
    "agent-terminal-ui",
)

# The native-ui job (ci.yml) runs the @iii-dev/native-ui SDK's suite and every
# <worker>/native-ui app's suite. It runs when the SDK, an app, the crate that
# serves the bundles, the root pnpm workspace or this CI changes, and when the
# cockpit worker does: the job holds its table of widgets against the apps, and
# refuses a gap in a change of cockpit only (another worker's gets a warning).
# crates/widget-compiler has the SDK of the widgets that agents write.
NATIVE_UI_PREFIXES = (
    "packages/native-ui/",
    "crates/native-ui/",
    "crates/widget-compiler/native-ui/",
    "cockpit/src/dashboard/",
    "cockpit/tests/dashboard/declared.mjs",
    "cockpit/tests/dashboard/say.mjs",
    "cockpit/tests/dashboard/fixtures/say.json",
)
NATIVE_UI_APP_DIR = "native-ui"
NATIVE_UI_INFRA_PATHS = {
    "package.json",  # its packageManager pins the pnpm that pnpm/action-setup installs
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    ".github/scripts/discover_changed_workers.py",
    ".github/workflows/ci.yml",
}

# The traces-ui job (ci.yml) runs the @iii-dev/traces-ui package's own
# biome, typecheck, tests and build. It runs when the package, the console-ui
# helpers it imports, the root biome config its own extends, the root pnpm
# workspace or this CI changes (the same infra paths as native-ui).
TRACES_UI_PREFIXES = ("packages/traces-ui/", "packages/console-ui/")
TRACES_UI_PATHS = {"biome.json"}

# The native-ui-docs job (ci.yml) runs @iii-dev/native-ui-web (the browser host
# for native-ui bundles) and @iii-dev/native-ui-docs (the docs site, which
# builds every example with the SDK's buildNativeUi): biome, typecheck, tests
# and the site's build. It runs when either package, the SDK they build on,
# the root biome config they extend, the root pnpm workspace or this CI
# changes. The site's workers page runs the native apps of a few workers over
# the made-up data of their tests (packages/native-ui-docs/showcase/workers has
# a file for each), so those reach it too; the other workers' don't.
NATIVE_UI_DOCS_WORKERS = ("cron", "github", "kanban", "memory", "queue", "sentinel", "state", "system")
NATIVE_UI_DOCS_PREFIXES = (
    "packages/native-ui-web/",
    "packages/native-ui-docs/",
    "packages/native-ui/",
    "kanban/tests/fixtures/",
    *(f"{worker}/native-ui/" for worker in NATIVE_UI_DOCS_WORKERS),
)
NATIVE_UI_DOCS_PATHS = {"biome.json"}

# The ade-web job (ci.yml) runs the ADE console's vitest suite (ade/web) and
# ade/ui's tests. That suite reads files outside ade/web: the workspace
# packages it imports, every worker UI (its design scans walk <worker>/ui/,
# and it imports ide/ui), provider and judge logos, and fixtures shared with Rust
# crates.
ADE_WEB_PREFIXES = (
    "ade/web/",
    "packages/traces-ui/",
    "packages/console-ui/",
    "packages/editor-prefs/",
    "packages/terminal-font/",
    "crates/mention-contract/fixtures/",
    "crates/attachment-names/fixtures/",
    "judge/assets/marks/",
)
# The agents that need a logo (logo-conformance.test.tsx).
ADE_WEB_PATHS = {
    "acp-client/src/builtin.rs",
    # The names files are stored under: stored-name.test.ts reads them too.
    "session-manager/tests/stored-names.json",
}

# Docs-only files inside a crate dir. Everything else — including Cargo.toml
# and Cargo.lock, which change what dependents build against — counts as a
# source change.
CRATE_METADATA_GLOBS = (
    "README.md",
    "AGENTS.md",
    "AGENTS-*.md",
)


def is_metadata(rel: str) -> bool:
    return any(fnmatch.fnmatch(rel, g) for g in METADATA_GLOBS)


def is_integration_doc(rel: str) -> bool:
    return any(fnmatch.fnmatch(rel, g) for g in INTEGRATION_DOC_GLOBS)


def is_crate_metadata(rel: str) -> bool:
    return any(fnmatch.fnmatch(rel, g) for g in CRATE_METADATA_GLOBS)


def provider_contract_selection(files: list[str], workers: set[str]) -> list[str]:
    supported = PROVIDER_CONTRACT_WORKERS & workers
    shared_changed = any(
        path in PROVIDER_CONTRACT_INFRA_PATHS
        or (
            path.startswith(PROVIDER_CONTRACT_SHARED_PREFIXES)
            and not is_integration_doc(path)
        )
        for path in files
    )
    if shared_changed:
        return sorted(supported)

    selected = set()
    for path in files:
        if (
            path.startswith(("secrets/", "state/"))
            and not is_integration_doc(path.split("/", 1)[1])
            and "provider-openai-codex" in supported
        ):
            selected.add("provider-openai-codex")
        parts = path.split("/", 1)
        if len(parts) != 2 or parts[0] not in supported:
            continue
        if not is_integration_doc(parts[1]):
            selected.add(parts[0])
    return sorted(selected)


def suite_changed(
    files: list[str],
    forced: set[str],
    workers: set[str],
    infra_paths: set[str],
    excluded_prefixes: tuple[str, ...],
) -> bool:
    return bool(forced & workers) or any(
        f in infra_paths
        or (
            not f.startswith(excluded_prefixes)
            and f.split("/", 1)[0] in workers
            and len(f.split("/", 1)) == 2
            and not is_metadata(f.split("/", 1)[1])
        )
        for f in files
    )


def tested_workers(repo_root: pathlib.Path) -> dict[str, _lib.WorkerSpec]:
    return {
        worker_id: spec
        for worker_id, spec in _lib.read_worker_catalog(repo_root / ".deploy" / "workers.yaml").items()
        if (spec.publish or worker_id in _lib.UNRELEASED_WORKERS) and spec.path.parent == repo_root
    }


def changed_files(base: str, head: str) -> list[str]:
    try:
        out = subprocess.check_output(
            ["git", "diff", "--name-only", f"{base}...{head}"], text=True
        )
    except subprocess.CalledProcessError:
        out = subprocess.check_output(
            ["git", "diff", "--name-only", "HEAD~1...HEAD"], text=True
        )
    return out.splitlines()


def language_of(spec: _lib.WorkerSpec) -> str | None:
    return {
        "rust-binary": "rust",
        "go-binary": "go",
        "javascript-bundle": "node",
        "python-bundle": "python",
        # First-party OCI workers currently use Python packages.
        "oci-image": "python",
    }.get(spec.artifact_kind)


def catalog_at_ref(ref: str) -> dict:
    import yaml

    try:
        text = subprocess.check_output(
            ["git", "show", f"{ref}:.deploy/workers.yaml"],
            text=True,
            stderr=subprocess.DEVNULL,
        )
    except subprocess.CalledProcessError:
        return {}
    value = yaml.safe_load(text) or {}
    return value if isinstance(value, dict) else {}


def catalog_deltas(base: str, head: str) -> tuple[set[str], set[str], bool]:
    """Return changed entries, source-affecting entries, and legacy stack changes."""
    before = catalog_at_ref(base)
    after = catalog_at_ref(head)
    before_workers = before.get("workers") or {}
    after_workers = after.get("workers") or {}
    changed: set[str] = set()
    source_changed: set[str] = set()
    for worker in set(before_workers) | set(after_workers):
        old = before_workers.get(worker)
        new = after_workers.get(worker)
        if old == new:
            continue
        changed.add(worker)
        if not isinstance(old, dict) or not isinstance(new, dict):
            source_changed.add(worker)
            continue
        if any(old.get(section) != new.get(section) for section in ("source", "artifact")):
            source_changed.add(worker)
    return changed, source_changed, False


def crate_dependents(repo_root: pathlib.Path, crate: str, workers: set[str]) -> list[str]:
    """Workers whose Cargo.toml declares a path dependency on crates/<crate>,
    directly or through other crates (judge-decider reaches crates/llama-native
    through crates/llama-runtime).

    Textual match on `crates/<crate>` inside the manifest — loose on purpose
    (path deps read `{ path = "../crates/<crate>" }`, between crates
    `{ path = "../<crate>" }`, and a TOML parser is a new CI dependency); a
    false positive only adds a worker to the matrix.
    """
    manifests = {
        manifest.parent.name: manifest.read_text()
        for manifest in (repo_root / CRATES_DIR).glob("*/Cargo.toml")
    }
    crates = {crate}
    grew = True
    while grew:
        grew = False
        for name, text in manifests.items():
            if name not in crates and any(f'"../{c}"' in text for c in crates):
                crates.add(name)
                grew = True
    needles = [f"{CRATES_DIR}/{c}" for c in crates]
    out = []
    for w in sorted(workers):
        manifest = repo_root / w / "Cargo.toml"
        try:
            text = manifest.read_text()
        except OSError:
            continue
        if any(needle in text for needle in needles):
            out.append(w)
    return out


def package_dependents(repo_root: pathlib.Path, package: str, workers: set[str]) -> list[str]:
    """Workers with a package.json (the worker's own, or a direct sub-project's:
    ui/, web/, native-ui/) that names packages/<package>'s npm name.

    Textual match on the quoted name, loose like crate_dependents: a false
    positive only adds a worker to the matrix.
    """
    try:
        name = json.loads((repo_root / PACKAGES_DIR / package / "package.json").read_text())["name"]
    except (OSError, ValueError, KeyError, TypeError):
        return []
    needle = f'"{name}"'
    out = []
    for w in sorted(workers):
        manifests = [repo_root / w / "package.json", *sorted((repo_root / w).glob("*/package.json"))]
        for manifest in manifests:
            try:
                text = manifest.read_text()
            except OSError:
                continue
            if needle in text:
                out.append(w)
                break
    return out


def native_ui_changed(files: list[str]) -> bool:
    return any(
        f in NATIVE_UI_INFRA_PATHS
        or f.startswith(NATIVE_UI_PREFIXES)
        or f.split("/")[1:2] == [NATIVE_UI_APP_DIR]
        for f in files
    )


def traces_ui_changed(files: list[str]) -> bool:
    return any(
        f in NATIVE_UI_INFRA_PATHS
        or f in TRACES_UI_PATHS
        or f.startswith(TRACES_UI_PREFIXES)
        for f in files
    )


def native_ui_docs_changed(files: list[str]) -> bool:
    return any(
        f in NATIVE_UI_INFRA_PATHS
        or f in NATIVE_UI_DOCS_PATHS
        or f.startswith(NATIVE_UI_DOCS_PREFIXES)
        for f in files
    )


def ade_web_changed(files: list[str]) -> bool:
    return any(
        f in NATIVE_UI_INFRA_PATHS
        or f in ADE_WEB_PATHS
        or f.startswith(ADE_WEB_PREFIXES)
        or f.split("/")[1:2] == ["ui"]
        or (f.startswith("provider-") and f.split("/")[1:2] == ["assets"])
        for f in files
    )


def ade_lists_changed(files: list[str]) -> bool:
    """Only the console's own sources: a worker's UI is not on the lists' page,
    and a pull request that leaves ade/web alone gets no browser job for it."""
    return any(f.startswith("ade/web/") for f in files)


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser()
    p.add_argument("--base", required=True, help="base git ref")
    p.add_argument("--head", default="HEAD", help="head git ref (default: HEAD)")
    p.add_argument(
        "--force-worker",
        action="append",
        default=[],
        help="include a worker even when it did not change (repeatable)",
    )
    p.add_argument(
        "--draft",
        action="store_true",
        help="select no heavy job: a draft pull request runs only the light checks",
    )
    args = p.parse_args(argv)

    repo_root = pathlib.Path(".").resolve()
    worker_specs = tested_workers(repo_root)
    workers = set(worker_specs)
    files = changed_files(args.base, args.head)
    catalog_changed: set[str] = set()
    catalog_source_changed: set[str] = set()
    stack_changed = False
    if ".deploy/workers.yaml" in files:
        catalog_changed, catalog_source_changed, stack_changed = catalog_deltas(args.base, args.head)
        catalog_changed &= workers
        catalog_source_changed &= workers

    touched: dict[str, list[str]] = {}
    touched_crates: dict[str, list[str]] = {}
    for f in files:
        parts = f.split("/", 1)
        if len(parts) < 2:
            continue
        top, rel = parts[0], parts[1]
        if top == CRATES_DIR:
            crate_parts = rel.split("/", 1)
            if len(crate_parts) == 2:
                touched_crates.setdefault(crate_parts[0], []).append(crate_parts[1])
            continue
        if top in workers:
            touched.setdefault(top, []).append(rel)

    unknown_forced = sorted(set(args.force_worker) - workers)
    if unknown_forced:
        p.error(f"unknown --force-worker: {', '.join(unknown_forced)}")

    changed_crates = sorted(
        {
            c for c, rels in touched_crates.items()
            if any(not is_crate_metadata(rel) for rel in rels)
        }
        | {
            c for c, prefixes in CRATE_FIXTURE_PREFIXES.items()
            if any(f.startswith(prefixes) for f in files)
        }
    )

    # Crate dependents join the matrix exactly like --force-worker picks:
    # in `changed` (so lint+test runs against the new crate) but never in
    # `source_changed`. Dependents in INTEGRATION_WORKERS also flip the
    # integration gate below — a shared-crate change rebuilds them.
    forced = set(args.force_worker)
    for crate in changed_crates:
        forced.update(crate_dependents(repo_root, crate, workers))
    for prefix, dependents in SHARED_TEST_SUPPORT.items():
        if any(f.startswith(prefix) for f in files):
            forced.update(set(dependents) & workers)
    for package in BUNDLED_PACKAGES:
        prefix = f"{PACKAGES_DIR}/{package}/"
        if any(f.startswith(prefix) and not is_crate_metadata(f[len(prefix):]) for f in files):
            forced.update(package_dependents(repo_root, package, workers))
    changed = sorted(set(touched) | forced | catalog_changed)
    source_changed = sorted(
        {
            w for w, rels in touched.items()
            if any(not is_metadata(rel) for rel in rels)
        }
        | catalog_source_changed
    )
    integration_changed = stack_changed or suite_changed(
        files,
        forced,
        INTEGRATION_WORKERS,
        INTEGRATION_INFRA_PATHS,
        INTEGRATION_EXCLUDED_PREFIXES,
    )
    llm_router_integration = suite_changed(
        files,
        forced,
        LLM_ROUTER_INTEGRATION_WORKERS,
        LLM_ROUTER_INTEGRATION_INFRA_PATHS,
        (),
    )
    provider_contract = provider_contract_selection(files, workers)
    native_ui = native_ui_changed(files)
    traces_ui = traces_ui_changed(files)
    native_ui_docs = native_ui_docs_changed(files)
    ade_web = ade_web_changed(files)
    ade_lists = ade_lists_changed(files)
    by_language: dict[str, list[str]] = {"rust": [], "go": [], "node": [], "python": []}
    for w in changed:
        lang = language_of(worker_specs[w])
        if lang in by_language:
            by_language[lang].append(w)
        else:
            print(f"::warning::{w} has unknown language={lang}", file=sys.stderr)

    if args.draft:
        by_language = {lang: [] for lang in by_language}
        provider_contract, changed_crates = [], []
        integration_changed = llm_router_integration = False
        native_ui = traces_ui = native_ui_docs = ade_web = ade_lists = False

    payload = {
        "changed_workers": changed,
        "source_changed": source_changed,
        "by_language": by_language,
        "integration_changed": integration_changed,
        "llm_router_integration": llm_router_integration,
        "provider_contract": provider_contract,
        "crates": changed_crates,
        "native_ui": native_ui,
        "traces_ui": traces_ui,
        "native_ui_docs": native_ui_docs,
        "ade_web": ade_web,
        "ade_lists": ade_lists,
    }
    print(json.dumps(payload))

    gh_out = os.environ.get("GITHUB_OUTPUT")
    if gh_out:
        any_change = bool(changed) or bool(changed_crates)
        with open(gh_out, "a") as f:
            f.write(f"changed_workers={json.dumps(changed)}\n")
            f.write(f"source_changed={json.dumps(source_changed)}\n")
            for lang in ("rust", "go", "node", "python"):
                f.write(f"{lang}={json.dumps(by_language[lang])}\n")
            # The rust job boots its own workers, but for Voice.
            smoke = sorted(by_language["go"] + [w for w in by_language["rust"] if w == "voice"])
            f.write(f"smoke={json.dumps(smoke)}\n")
            f.write(
                f"integration_changed={'true' if integration_changed else 'false'}\n"
            )
            f.write(
                "llm_router_integration="
                f"{'true' if llm_router_integration else 'false'}\n"
            )
            f.write(f"provider_contract={json.dumps(provider_contract)}\n")
            f.write(f"crates={json.dumps(changed_crates)}\n")
            f.write(f"native_ui={'true' if native_ui else 'false'}\n")
            f.write(f"traces_ui={'true' if traces_ui else 'false'}\n")
            f.write(f"native_ui_docs={'true' if native_ui_docs else 'false'}\n")
            f.write(f"ade_web={'true' if ade_web else 'false'}\n")
            f.write(f"ade_lists={'true' if ade_lists else 'false'}\n")
            f.write(f"any={'true' if any_change else 'false'}\n")

    return 0


if __name__ == "__main__":
    sys.exit(main())
