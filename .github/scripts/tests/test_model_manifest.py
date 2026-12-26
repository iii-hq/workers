"""The rule for editing llm-router/model-manifest.json."""

import json
from pathlib import Path
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from model_manifest import problem  # noqa: E402


def manifest(updated_at: str, *models: str) -> str:
    return json.dumps({"version": 1, "updated_at": updated_at, "providers": {"p": {"models": list(models)}}})


BASE = manifest("2026-12-24T12:00:00Z", "a")


@pytest.mark.parametrize("updated_at", ["2026-12-24T12:00:00Z", "2026-12-23T12:00:00Z"])
def test_a_changed_file_with_no_later_time_is_refused(updated_at: str) -> None:
    found = problem(BASE, manifest(updated_at, "a", "b"))
    assert found is not None and updated_at in found


def test_a_later_time_an_unchanged_file_and_a_new_one_pass() -> None:
    assert problem(BASE, manifest("2026-12-24T12:00:01Z", "a", "b")) is None
    # A revert is an edit like any other.
    assert problem(BASE, manifest("2026-12-25T08:00:00Z")) is None
    assert problem(BASE, json.dumps(json.loads(BASE), indent=2)) is None
    assert problem(None, BASE) is None
