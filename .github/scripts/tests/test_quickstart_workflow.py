import os
import re
import subprocess
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

import pytest
import yaml


ROOT = Path(__file__).resolve().parents[3]
WORKFLOW = ROOT / ".github" / "workflows" / "harness-quickstart.yml"


def body() -> str:
    return WORKFLOW.read_text(encoding="utf-8")


def workflow() -> dict:
    return yaml.safe_load(body())


def test_quickstart_workflow_exists_with_exact_dispatch_identity():
    document = workflow()
    inputs = document[True]["workflow_dispatch"]["inputs"]
    assert set(inputs) == {"quickstart_id", "attempt", "cli_channel", "registry_tag"}
    assert all(inputs[name]["required"] for name in inputs)
    assert inputs["cli_channel"]["options"] == ["latest", "rc"]
    assert inputs["registry_tag"]["options"] == ["latest"]
    # Release Control correlates runs by this exact title shape.
    assert (
        document["run-name"]
        == "RC · quickstart · ${{ inputs.quickstart_id }} · ${{ inputs.attempt }}"
    )


def test_quickstart_job_runs_the_validator_within_its_timeout():
    document = workflow()
    jobs = document["jobs"]
    assert set(jobs) == {"quickstart"}
    job = jobs["quickstart"]
    assert job["timeout-minutes"] == 20
    validator_steps = [
        step for step in job["steps"] if step.get("run") == "harness/tests/quickstart/run-ci.sh"
    ]
    assert len(validator_steps) == 1
    assert validator_steps[0]["env"]["III_CLI_CHANNEL"] == "${{ inputs.cli_channel }}"
    assert validator_steps[0]["env"]["III_WORKER_TAG"] == "${{ inputs.registry_tag }}"


def test_quickstart_validates_the_dispatching_actor_before_any_checkout():
    steps = workflow()["jobs"]["quickstart"]["steps"]
    guard = steps[0]
    assert "RELEASE_CONTROL_BOT_LOGIN" in str(guard.get("env", {}))
    assert 'test "$ACTOR" = "$BOT_LOGIN"' in guard["run"]
    assert all("checkout" not in str(step.get("uses", "")) for step in [guard])


def test_quickstart_result_artifact_always_uploads_the_identity_named_bundle():
    steps = workflow()["jobs"]["quickstart"]["steps"]
    uploads = [step for step in steps if str(step.get("uses", "")).startswith("actions/upload-artifact@")]
    assert len(uploads) == 1
    upload = uploads[0]
    assert upload["if"] == "always()"
    assert (
        upload["with"]["name"]
        == "quickstart-result-${{ inputs.quickstart_id }}-${{ inputs.attempt }}"
    )
    assert upload["with"]["path"] == "target/harness-quickstart/"
    assert upload["with"]["if-no-files-found"] == "warn"


def test_quickstart_actions_are_sha_pinned_and_inputs_never_reach_shell_source():
    for match in re.finditer(r"uses:\s*(\S+)", body()):
        reference = match.group(1)
        assert re.search(r"@[0-9a-f]{40}$", reference), reference
    for step in workflow()["jobs"]["quickstart"]["steps"]:
        run = step.get("run")
        if run is None:
            continue
        assert "${{ inputs." not in run, "dispatch inputs must reach run: only through env:"


def test_quickstart_enforces_latest_and_applies_provider_environment():
    script = (ROOT / "harness" / "tests" / "quickstart" / "run-ci.sh").read_text(encoding="utf-8")
    assert 'case "$worker_tag" in\n  latest)' in script
    assert 'configure_compose_environment.py" "$compose_file"' in script
    assert "run_compose_restart" in script
    assert 'router::provider::list' in script
    assert "unset ANTHROPIC_API_KEY OPENAI_API_KEY" in script
    assert 'ANTHROPIC_API_KEY="$anthropic_api_key" OPENAI_API_KEY="$openai_api_key"' in script


def test_quickstart_checks_provider_keys_before_installing():
    script = (ROOT / "harness" / "tests" / "quickstart" / "run-ci.sh").read_text(
        encoding="utf-8"
    )
    # Each provider gets its own key, before anything is installed.
    anthropic = script.index(
        "\ncheck_provider_key Anthropic ANTHROPIC_API_KEY 'https://api.anthropic.com/v1/models?limit=1' \\\n"
        "  \"x-api-key: $anthropic_api_key\" 'anthropic-version: 2023-06-01'\n"
    )
    openai = script.index(
        "\ncheck_provider_key OpenAI OPENAI_API_KEY 'https://api.openai.com/v1/models' \\\n"
        '  "Authorization: Bearer $openai_api_key"\n'
    )
    assert max(anthropic, openai) < script.index('log "Step 1/9: Install iii')
    # The key reaches curl on stdin, never as a process argument, and neither a
    # .curlrc nor a TLS key log records the request.
    assert "printf '%s\\n' \"$@\" | env -u SSLKEYLOGFILE curl -q " in script
    assert "--retry-max-time 60" in script
    assert '-H @- "$url"' in script


@pytest.mark.parametrize(
    ("status", "stops", "says"),
    [
        (200, False, "accepted FAKE_KEY (HTTP 200)"),
        (401, True, "refused the CI's FAKE_KEY (HTTP 401): replace the repository secret"),
        (403, True, "does not let the CI's FAKE_KEY read its models (HTTP 403)"),
        (404, False, "Warning: Fake answered HTTP 404"),
    ],
)
def test_quickstart_stops_only_when_a_provider_refuses_the_key(tmp_path, status, stops, says):
    script = (ROOT / "harness" / "tests" / "quickstart" / "run-ci.sh").read_text(
        encoding="utf-8"
    )
    functions = "\n".join(
        re.search(rf"^{name}\(\) \{{\n.*?^\}}\n", script, re.M | re.S).group(0)
        for name in ("log", "ok", "die", "check_provider_key")
    )
    received = []

    class Provider(BaseHTTPRequestHandler):
        def do_GET(self):
            received.append(self.headers["x-api-key"])
            self.send_response(status)
            self.end_headers()

        def log_message(self, *_):
            pass

    server = HTTPServer(("127.0.0.1", 0), Provider)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        run = subprocess.run(
            ["bash", "-c", f"set -euo pipefail\nlog_dir=$1\n{functions}\n"
             'check_provider_key Fake FAKE_KEY "$2" "x-api-key: fake-value"\necho went-on',
             "bash", str(tmp_path), f"http://127.0.0.1:{server.server_port}/v1/models"],
            capture_output=True, text=True, timeout=60,
            env={**os.environ, "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"},
        )
    finally:
        server.shutdown()
        server.server_close()
    assert received == ["fake-value"]
    assert (run.returncode != 0) == stops, run.stderr
    assert ("went-on" in run.stdout) != stops
    assert says in run.stdout + run.stderr
    assert "fake-value" not in run.stdout + run.stderr


def test_quickstart_waits_for_admitted_compose_add_operations():
    script = (ROOT / "harness" / "tests" / "quickstart" / "run-ci.sh").read_text(
        encoding="utf-8"
    )
    assert "ok)" in script
    assert "accepted)" in script
    assert ".operation_id // empty" in script
    assert 'wait_for_compose_operation.py"' in script
    assert '--operation-id "$operation_id"' in script
