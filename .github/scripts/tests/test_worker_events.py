import json
from pathlib import Path

import pytest
import worker_events
from worker_events import event_findings, main, read_exempt

REPO_ROOT = Path(__file__).resolve().parents[3]


def function(name: str, *, private: bool = False, internal: bool = False, fields: tuple[str, ...] = ()) -> dict:
    return {
        "name": name,
        "private": private,
        "metadata": {"internal": True} if internal else {},
        "request_schema": {"type": "object", "properties": {field: {"type": "string"} for field in fields}},
    }


def test_a_worker_that_changes_data_without_an_event_is_found() -> None:
    [finding] = event_findings("notes", [function("notes::create"), function("notes::get")], {})
    assert "notes changes data (notes::create) but has no event" in finding
    assert "docs/sops/events-and-watches.md" in finding


def test_only_the_first_writers_are_named() -> None:
    functions = [function(f"notes::{verb}") for verb in ("create", "delete", "move", "rename")]
    [finding] = event_findings("notes", functions, {})
    assert "(notes::create, notes::delete, notes::move and more)" in finding


@pytest.mark.parametrize("name", ["notes::on-change", "notes::page::on-event"])
def test_a_private_event_is_enough(name: str) -> None:
    assert event_findings("notes", [function("notes::create"), function(name, private=True)], {}) == []


@pytest.mark.parametrize(
    "not_an_event",
    [
        # A target of someone else's event: anyone may call it, nobody observes it.
        function("notes::on-message-added"),
        # The worker hearing about its own settings.
        function("notes::on-config-change", private=True),
        function("notes::on-secret-changed", private=True),
        function("notes::on-judge-config-change", private=True),
    ],
)
def test_a_target_or_a_settings_reload_is_no_event(not_an_event: dict) -> None:
    assert len(event_findings("notes", [function("notes::create"), not_an_event], {})) == 1


@pytest.mark.parametrize(
    "functions",
    [
        [],
        [function("notes::get"), function("notes::list"), function("notes::settings")],
        [function("notes::create", internal=True)],
        [function("notes::create", private=True)],
        # Verbs count as whole words.
        [function("notes::address"), function("notes::updates"), function("notes::offset")],
    ],
)
def test_a_worker_that_changes_nothing_needs_no_event(functions: list[dict]) -> None:
    assert event_findings("notes", functions, {}) == []


@pytest.mark.parametrize("name", ["notes::bulk-create", "notes::set_title", "notes::page::delete"])
def test_a_write_verb_is_found_inside_a_name(name: str) -> None:
    assert len(event_findings("notes", [function(name)], {})) == 1


def test_an_exempt_worker_is_quiet_until_it_has_an_event() -> None:
    exempt = {"notes": "nobody could act on it"}
    assert event_findings("notes", [function("notes::create")], exempt) == []
    [finding] = event_findings("notes", [function("notes::on-change", private=True)], exempt)
    assert "take it off" in finding


def test_a_complete_watch_is_fine() -> None:
    functions = [
        function("notes::page::on-event", private=True),
        function("notes::page::watch", fields=("watch_id",)),
        function("notes::page::unwatch", fields=("watch_id",)),
        function("notes::page::watch-status", fields=("watch_id",)),
    ]
    assert event_findings("notes", functions, {}) == []


def test_a_watch_names_what_it_lacks_under_its_own_prefix() -> None:
    functions = [
        function("notes::on-change", private=True),
        function("notes::page::watch", fields=("watch_id",)),
        function("notes::unwatch", fields=("watch_id",)),
    ]
    [finding] = event_findings("notes", functions, {})
    assert finding.startswith(
        "notes::page::watch is missing a private notes::page::on-event, notes::page::unwatch, notes::page::watch-status."
    )


def test_a_function_called_watch_without_a_watch_id_is_something_else() -> None:
    assert event_findings("notes", [function("notes::watch", fields=("path",))], {}) == []


def test_the_list_needs_a_reason_and_names_a_worker_once(tmp_path: Path) -> None:
    path = tmp_path / "list.txt"
    path.write_text("# a comment\n\nnotes: nobody could act on it: ever\n")
    assert read_exempt(path) == {"notes": "nobody could act on it: ever"}
    for broken in ("notes\n", "notes:\n", ": why\n", "notes: a\nnotes: b\n"):
        path.write_text(broken)
        with pytest.raises(ValueError):
            read_exempt(path)


def test_the_repository_list_names_workers_that_exist() -> None:
    exempt = read_exempt()
    assert exempt
    assert [worker for worker in exempt if not (REPO_ROOT / worker / "iii.worker.yaml").is_file()] == []


def test_findings_are_warnings_and_never_fail(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    interface = tmp_path / "worker-interface.json"
    interface.write_text(json.dumps({"functions": [function("notes::create")]}))
    assert main(["--worker", "notes", "--interface", str(interface)]) == 0
    assert capsys.readouterr().out.startswith("::warning::notes changes data")


def test_an_unreadable_interface_is_a_warning(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    assert main(["--worker", "notes", "--interface", str(tmp_path / "missing.json")]) == 0
    assert "::warning::notes: could not check its events" in capsys.readouterr().out


def test_the_smoke_runs_the_check() -> None:
    action = (REPO_ROOT / ".github/actions/interface-smoke/action.yml").read_text(encoding="utf-8")
    assert "worker_events.py" in action
    assert worker_events.EXEMPT_FILE == REPO_ROOT / ".github/workers-without-events.txt"
