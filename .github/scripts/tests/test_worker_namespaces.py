"""code-runner knows the namespace of every function this repository registers.

A script that runs in code-runner may not register a function under a worker's
namespace, whether that worker is connected or not. code-runner tells by a list,
`WORKER_NAMESPACES` in `crates/node-core/src/worker_namespaces.rs`. This guard
runs on every pull request and fails when a worker is added, or registers under
a new namespace, that the list doesn't have.

It reads ids that are written out. A namespace that a worker makes up as it runs,
such as acp-client's `acp-<agent>`, is not found here: how it starts goes into
`WORKER_PREFIXES`, in the same file, by hand.
"""
from __future__ import annotations

import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
LIST = "crates/node-core/src/worker_namespaces.rs"

# A function id in a constant, or in the call that registers it.
FUNCTION_ID = re.compile(
    r"(?:const \w+: &str\s*=|(?i:register_?function\w*)(?:<[^>]*>)?\()"
    r"\s*['\"`]([a-z0-9][a-z0-9._-]*)::[a-z]"
)
# Files that only tests and examples use.
NOT_SHIPPED = re.compile(
    r"(^|/)(tests?|testkit|vendor|e2e|__tests__|stories|fixtures|examples|demo|testdata)/"
    r"|[._-](test|tests|spec|stories)\.|/tests\.rs$"
    r"|^(template|docs|tech-specs|specs|crates/provider-integration-testkit)/"
)

# What the patterns find that no worker registers. Each entry says why.
NOT_WORKERS: dict[str, str] = {
    "agent": "steps of another harness's agent, as acp-client writes them in a transcript",
    "bench": "sandbox-libkrun's load test",
    "generated-a2ui": "the worker a2ui writes for a person who exports a surface",
    "test": "the harness's own tests",
}


def tracked(*patterns: str) -> list[str]:
    out = subprocess.check_output(["git", "ls-files", *patterns], cwd=ROOT, text=True)
    return out.splitlines()


def namespaces() -> dict[str, str]:
    """Every namespace a worker answers under, and a file that says so."""
    found: dict[str, str] = {}
    for rel in tracked(":(glob)*/iii.worker.yaml"):
        name = re.search(r"^name:\s*(\S+)", (ROOT / rel).read_text(encoding="utf-8"), re.M)
        if name:
            found.setdefault(name.group(1), rel)
    for rel in tracked(":(glob)*/tests/golden/schemas/*.json"):
        function_id = json.loads((ROOT / rel).read_text(encoding="utf-8")).get("function_id")
        if isinstance(function_id, str):
            found.setdefault(function_id.split("::")[0], rel)
    for rel in tracked("*.rs", "*.ts", "*.tsx", "*.mjs", "*.js", "*.go"):
        if NOT_SHIPPED.search(rel):
            continue
        shipped = (ROOT / rel).read_text(encoding="utf-8").split("#[cfg(test)]\nmod ")[0]
        for namespace in FUNCTION_ID.findall(shipped):
            found.setdefault(namespace, rel)
    return found


def test_code_runner_knows_every_worker_namespace() -> None:
    listed = re.search(
        r"const WORKER_NAMESPACES: &\[&str\] = &\[(.*?)\];",
        (ROOT / LIST).read_text(encoding="utf-8"),
        re.S,
    )
    assert listed, f"no WORKER_NAMESPACES in {LIST}"
    known = set(re.findall(r'"([^"]+)"', listed.group(1)))
    found = namespaces()
    assert "approval" in found and "shell" in found, "the patterns find nothing"
    missing = {n: rel for n, rel in found.items() if n not in known and n not in NOT_WORKERS}
    assert not missing, f"add to WORKER_NAMESPACES in {LIST}: {missing}"
