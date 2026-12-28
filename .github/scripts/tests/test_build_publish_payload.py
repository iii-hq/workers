"""Tests for projecting prepared deployments onto the current Registry API."""
import json

import pytest

from build_publish_payload import build_payload


NON_EMPTY_INTERFACE = {
    "functions": [{
        "name": "smoke::run",
        "description": "Run the smoke operation",
        "request_schema": {"type": "object"},
        "response_schema": {"type": "object"},
        "metadata": {},
    }],
}


def build_binary_payload(config: object = None) -> dict[str, object]:
    projection = {
        "worker_name": "smoke",
        "type": "binary",
        "description": "smoke",
        "license": "Apache-2.0",
        "tags": [],
        "dependencies": [],
        "config": config,
        "experimental": False,
        "readme": "# Smoke\n",
    }
    return build_payload(
        registry_projection=projection,
        published_version="1.0.0-beta",
        repo_url="https://github.com/iii-hq/workers",
        interface=NON_EMPTY_INTERFACE,
        interface_capture="required",
        artifacts={"kind": "rust-binary", "binaries": {"x86_64-unknown-linux-gnu": {"url": "https://example.test/smoke.tgz", "sha256": "b" * 64}}},
    )


def test_payload_contains_only_current_registry_contract() -> None:
    payload = build_binary_payload()
    assert set(payload) == {
        "worker_name", "version", "type", "description", "license", "tags",
        "dependencies", "config", "experimental", "readme", "repo",
        "functions", "binaries",
    }
    assert payload["license"] == "Apache-2.0"
    assert payload["binaries"]["x86_64-unknown-linux-gnu"]["sha256"] == "b" * 64
    assert "package_descriptor" not in payload
    assert "descriptor_sha256" not in payload
    assert "channel" not in payload
    assert "tag" not in payload
    assert payload["version"] == "1.0.0-beta"


def test_payload_function_rows_state_how_each_function_is_observed() -> None:
    payload = build_binary_payload()
    assert payload["functions"] == [{
        "name": "smoke::run",
        "description": "Run the smoke operation",
        "request_schema": {"type": "object"},
        "response_schema": {"type": "object"},
        "args_format": None,
        "private": False,
        "observable": True,
        "metadata": {},
    }]


def test_payload_carries_an_event_source_args_format_and_private_flag() -> None:
    projection = {
        "worker_name": "smoke", "type": "binary", "description": "smoke",
        "license": "Apache-2.0", "tags": [], "dependencies": [], "config": {},
        "experimental": False, "readme": "# Smoke\n",
    }
    args_format = {"type": "object", "properties": {"expression": {"type": "string"}}}
    payload = build_payload(
        registry_projection=projection,
        published_version="1.0.0",
        repo_url="https://github.com/iii-hq/workers",
        interface={"functions": [{
            "name": "smoke::on-tick",
            "description": "A tick",
            "request_schema": {"type": "object"},
            "response_schema": {"type": "object"},
            "args_format": args_format,
            "private": True,
            "metadata": {},
        }, {
            "name": "smoke::resolve",
            "description": "Carries a credential",
            "request_schema": {"type": "object"},
            "response_schema": {"type": "object"},
            "observable": False,
            "metadata": {},
        }]},
        interface_capture="required",
        artifacts={"kind": "rust-binary", "binaries": {"x86_64-unknown-linux-gnu": {"url": "https://example.test/smoke.tgz", "sha256": "b" * 64}}},
    )
    tick, resolve = payload["functions"]
    assert (tick["args_format"], tick["private"], tick["observable"]) == (args_format, True, True)
    assert (resolve["args_format"], resolve["private"], resolve["observable"]) == (None, False, False)


@pytest.mark.parametrize("config", [None, {}], ids=["null", "empty-mapping"])
def test_payload_emits_explicit_null_for_absent_public_defaults(config: object) -> None:
    payload = build_binary_payload(config)

    assert "config" in payload
    assert payload["config"] is None
    assert json.loads(json.dumps(payload))["config"] is None


def test_payload_preserves_nonempty_public_defaults() -> None:
    config = {"defaults": {"enabled": False, "retries": 3}}

    assert build_binary_payload(config)["config"] == config


def test_payload_rejects_invalid_config_shape() -> None:
    with pytest.raises(ValueError, match="config must be an object or null"):
        build_binary_payload(["invalid"])


def test_target_version_is_independent_from_manifest_metadata_and_has_no_implicit_channel() -> None:
    payload = build_binary_payload()
    projection = {key: payload[key] for key in (
        "worker_name", "type", "description", "license", "tags", "dependencies",
        "config", "experimental", "readme",
    )}
    target = build_payload(
        registry_projection=projection,
        published_version="2.0.0-alpha",
        repo_url="https://github.com/iii-hq/workers",
        interface=NON_EMPTY_INTERFACE,
        interface_capture="required",
        artifacts={"kind": "rust-binary", "binaries": payload["binaries"]},
    )
    assert target["version"] == "2.0.0-alpha"
    assert "tag" not in target


def test_publish_target_accepts_numbered_rc() -> None:
    projection = {
        "worker_name": "smoke", "type": "binary", "description": "smoke",
        "license": "Apache-2.0", "tags": [], "dependencies": [], "config": {},
        "experimental": False, "readme": "# Smoke\n",
    }
    payload = build_payload(
        registry_projection=projection,
        published_version="2.0.0-rc.4",
        repo_url="https://github.com/iii-hq/workers",
        interface=NON_EMPTY_INTERFACE,
        interface_capture="required",
        artifacts={
            "kind": "rust-binary",
            "binaries": {"x86_64-unknown-linux-gnu": {"url": "https://example.test/smoke.tgz", "sha256": "b" * 64}},
        },
    )
    assert payload["version"] == "2.0.0-rc.4"


def test_required_interface_capture_rejects_empty_registry_surface() -> None:
    projection = {
        "worker_name": "web", "type": "binary", "description": "web",
        "license": "Apache-2.0", "tags": [], "dependencies": [], "config": {},
        "experimental": False, "readme": "# Web\n",
    }

    with pytest.raises(ValueError, match="required.*function"):
        build_payload(
            registry_projection=projection,
            published_version="1.2.13",
            repo_url="https://github.com/iii-hq/workers",
            interface={"functions": []},
            interface_capture="required",
            artifacts={
                "kind": "rust-binary",
                "binaries": {
                    "x86_64-unknown-linux-gnu": {
                        "url": "https://example.test/web.tgz",
                        "sha256": "b" * 64,
                    }
                },
            },
        )


@pytest.mark.parametrize("worker_name", ["acp", "lsp"])
def test_skipped_interface_capture_allows_explicit_empty_surface(worker_name: str) -> None:
    projection = {
        "worker_name": worker_name, "type": "binary", "description": worker_name,
        "license": "Apache-2.0", "tags": [], "dependencies": [], "config": {},
        "experimental": False, "readme": f"# {worker_name}\n",
    }

    payload = build_payload(
        registry_projection=projection,
        published_version="1.0.0",
        repo_url="https://github.com/iii-hq/workers",
        interface={"functions": []},
        interface_capture="skipped",
        artifacts={
            "kind": "rust-binary",
            "binaries": {
                "x86_64-unknown-linux-gnu": {
                    "url": f"https://example.test/{worker_name}.tgz",
                    "sha256": "b" * 64,
                }
            },
        },
    )

    assert payload["functions"] == []


def test_engine_builtins_are_not_deployment_targets() -> None:
    """A target install can enable an engine-hosted worker mid-boot (e.g. a
    worker that still depends on the deprecated `iii-stream`), which lands it in the workers-baseline diff. Its
    interface is not part of the released worker's surface and must not reach
    the typed-schema gate."""
    from build_publish_payload import _resolve_target_worker_names

    target = _resolve_target_worker_names(
        workers=[
            {"name": "iii-worker-manager"},
            {"name": "harness"},
            {"name": "iii-stream"},
        ],
        worker_name="harness",
        baseline_workers_json={"workers": [{"name": "iii-worker-manager"}]},
    )
    assert target == {"harness"}


def test_builtin_only_diff_uses_exact_worker_name() -> None:
    """When the baseline diff contains only engine builtins, use exact identity."""
    from build_publish_payload import _resolve_target_worker_names

    target = _resolve_target_worker_names(
        workers=[
            {"name": "iii-worker-manager"},
            {"name": "iii-stream"},
            {"name": "harness"},
        ],
        worker_name="harness",
        baseline_workers_json={
            "workers": [{"name": "iii-worker-manager"}, {"name": "harness"}]
        },
    )
    assert target == {"harness"}


def test_payload_function_rows_carry_effects_grade_and_laws() -> None:
    """iii fx: an interface row with `effects`, `grade` and `laws` keeps the
    three keys in the payload; a row without them gets none (never `null`)."""
    projection = {
        "worker_name": "smoke", "type": "binary", "description": "smoke",
        "license": "Apache-2.0", "tags": [], "dependencies": [], "config": {},
        "experimental": False, "readme": "# Smoke\n",
    }
    items = [{"kind": "read", "name": "state:scope", "extra": {"kept": True}}]
    row = {
        "name": "smoke::run",
        "description": "Run",
        "request_schema": {"type": "object"},
        "response_schema": {"type": "object"},
        "args_format": None,
        "private": False,
        "observable": True,
        "metadata": {},
    }
    payload = build_payload(
        registry_projection=projection,
        published_version="1.0.0",
        repo_url="https://github.com/iii-hq/workers",
        interface={"functions": [
            {**row, "effects": items, "grade": "declared", "laws": ["deterministic"]},
            {**row, "name": "smoke::stop", "effects": None, "grade": "unknown", "laws": None},
            {**row, "name": "smoke::plain"},
        ]},
        interface_capture="required",
        artifacts={"kind": "rust-binary", "binaries": {"x86_64-unknown-linux-gnu": {"url": "https://example.test/smoke.tgz", "sha256": "b" * 64}}},
    )
    run, stop, plain = payload["functions"]
    assert run == {**row, "effects": items, "grade": "declared", "laws": ["deterministic"]}
    assert stop == {**row, "name": "smoke::stop", "effects": None, "grade": "unknown", "laws": None}
    assert plain == {**row, "name": "smoke::plain"}
