"""Tests for .github/scripts/prepare_release_index.py."""
from __future__ import annotations

import json

import prepare_release_index as index

SHA = "a" * 40
OTHER = "b" * 40


def run(
    sha: str = SHA, status: str = "completed", conclusion: str | None = "success",
    branch: str = "main", run_id: int = 1,
) -> dict[str, object]:
    return {"databaseId": run_id, "headSha": sha, "headBranch": branch, "status": status, "conclusion": conclusion}


def always(_run: object) -> bool:
    return True


class Fake:
    """GitHub and the clock. `runs` is what each listing answers, in turn (the last one repeats);
    `cost` is how long each external call takes."""

    def __init__(
        self, runs: list[list[dict[str, object]]], heads: list[str] | None = None,
        expired: set[object] | None = None, cost: float = 0.0,
    ) -> None:
        self.runs = runs
        self.heads = heads or [SHA]
        self.expired = expired or set()
        self.cost = cost
        self.dispatches = 0
        self.clock = 0.0
        self.listings = 0
        self.sleeps: list[float] = []
        self.budgets: list[float] = []

    def _call(self, budget: float) -> None:
        self.budgets.append(budget)
        self.clock += self.cost

    def list_runs(self, budget: float) -> list[dict[str, object]]:
        self._call(budget)
        answer = self.runs[min(self.listings, len(self.runs) - 1)]
        self.listings += 1
        return answer

    def usable(self, found: dict[str, object], budget: float) -> bool:
        self._call(budget)
        return found["databaseId"] not in self.expired

    def main_head(self, budget: float) -> str:
        self._call(budget)
        return self.heads[min(self.dispatches, len(self.heads) - 1)]

    def dispatch(self, budget: float) -> None:
        self._call(budget)
        self.dispatches += 1

    def sleep(self, seconds: float) -> None:
        self.sleeps.append(seconds)
        self.clock += seconds

    def wait(self, timeout: float = 600, interval: float = 30) -> tuple[bool, str]:
        return index.wait_for_index(
            SHA, list_runs=self.list_runs, usable=self.usable, main_head=self.main_head,
            dispatch=self.dispatch, sleep=self.sleep, now=lambda: self.clock, timeout=timeout, interval=interval,
        )


def test_index_state_reads_only_usable_runs_on_main_on_the_commit():
    assert index.index_state(SHA, [run(OTHER)], always) == "missing"
    assert index.index_state(SHA, [run(branch="feature")], always) == "missing"
    assert index.index_state(SHA, [run(conclusion="failure"), run(conclusion="cancelled")], always) == "missing"
    assert index.index_state(SHA, [run()], lambda _r: False) == "missing"
    assert index.index_state(SHA, [run(status="in_progress", conclusion=None)], always) == "running"
    assert index.index_state(SHA, [run(conclusion="failure", run_id=2), run()], always) == "indexed"


def test_an_indexed_commit_needs_no_dispatch():
    fake = Fake([[run()]])
    assert fake.wait() == (True, f"{SHA} is indexed")
    assert fake.dispatches == 0


def test_a_success_anywhere_in_the_newest_runs_counts():
    # Release Control searches the newest WINDOW runs on main: one far down that list still counts.
    newest = [run(OTHER, run_id=n) for n in range(100, 75, -1)] + [run(run_id=1)]
    fake = Fake([newest])
    assert fake.wait()[0] is True
    assert fake.dispatches == 0


def test_a_running_index_is_waited_for_without_a_dispatch():
    fake = Fake([[run(status="queued", conclusion=None)], [run(status="in_progress", conclusion=None)], [run()]])
    assert fake.wait()[0] is True
    assert fake.dispatches == 0


def test_a_missing_index_is_dispatched_once_and_waited_for():
    # The dispatched run is not listed at once: no second dispatch while it settles.
    fake = Fake([[], [], [], [run(status="queued", conclusion=None, run_id=2)], [run(run_id=2)]])
    assert fake.wait()[0] is True
    assert fake.dispatches == 1


def test_a_run_on_another_branch_does_not_count():
    fake = Fake([[run(branch="feature")], [run(branch="feature")], [run(branch="feature"), run(run_id=2)]])
    assert fake.wait()[0] is True
    assert fake.dispatches == 1


def test_a_success_with_its_artifact_expired_is_indexed_again():
    fake = Fake([[run(run_id=7)], [run(run_id=7)], [run(run_id=7), run(run_id=2)]], expired={7})
    assert fake.wait()[0] is True
    assert fake.dispatches == 1


def test_a_failed_index_is_dispatched_again_then_given_up():
    fake = Fake([[run(conclusion="failure")]])
    ok, message = fake.wait(timeout=3600)
    assert ok is False
    assert fake.dispatches == index.DISPATCHES
    assert "did not succeed" in message


def test_main_moved_past_the_commit_fails_saying_to_run_again():
    fake = Fake([[]], heads=[OTHER])
    ok, message = fake.wait()
    assert ok is False
    assert fake.dispatches == 0
    assert f"main moved to {OTHER}" in message
    assert "Run Prepare Release again" in message


def test_the_wait_ends_at_its_timeout_and_never_sleeps_past_it():
    fake = Fake([[run(status="in_progress", conclusion=None)]])
    ok, message = fake.wait(timeout=45, interval=20)
    assert ok is False
    assert "within 45 seconds" in message
    assert fake.sleeps == [20, 20, 5]


def test_a_success_that_comes_back_after_the_deadline_is_not_accepted():
    # The listing takes longer than the time left: what it answers no longer counts.
    fake = Fake([[run()]], cost=2)
    ok, message = fake.wait(timeout=1)
    assert ok is False
    assert "within 1 seconds" in message


def test_no_dispatch_after_the_deadline():
    # Reading main's head uses up the time: nothing is dispatched after it.
    fake = Fake([[]], cost=0.6)
    ok, _ = fake.wait(timeout=1)
    assert ok is False
    assert fake.dispatches == 0


def test_each_call_gets_at_most_the_time_left():
    fake = Fake([[run(status="in_progress", conclusion=None)]])
    fake.wait(timeout=30, interval=20)
    assert fake.budgets[0] == 30
    assert all(budget <= index.CALL_SECONDS for budget in fake.budgets)
    assert fake.budgets[-1] <= 10


def test_malformed_answers_from_gh_are_errors_the_cli_reports(monkeypatch):
    import pytest

    for answer in ("null", '{"artifacts": null}', '{"artifacts": [null]}'):
        monkeypatch.setattr(index, "_run", lambda _command, _budget, a=answer: a)
        with pytest.raises(ValueError, match="unexpected"):
            index._usable(run(), 10)
    for answer in ('{"runs": []}', "[null]"):
        monkeypatch.setattr(index, "_run", lambda _command, _budget, a=answer: a)
        with pytest.raises(ValueError, match="unexpected"):
            index._gh_runs(10)
    monkeypatch.setattr(index, "_run", lambda _command, _budget: "null")
    assert index.main(["wait", SHA, "--timeout", "5"]) == 1


def test_a_usable_check_that_comes_back_after_the_deadline_is_not_accepted():
    # The listing comes back in time; checking the run's artifact uses up the rest.
    fake = Fake([[run()]], cost=0.6)
    ok, _ = fake.wait(timeout=1)
    assert ok is False
    assert fake.dispatches == 0


def test_no_call_gets_more_than_the_cap():
    fake = Fake([[run(status="in_progress", conclusion=None)]])
    fake.wait(timeout=600, interval=200)
    assert max(fake.budgets) == index.CALL_SECONDS


def test_records_without_the_fields_the_wait_reads_are_errors_not_dispatches(monkeypatch):
    import pytest

    for answer in ("[{}]", '[{"databaseId": "1", "headSha": "x", "headBranch": "main", "status": "completed"}]'):
        monkeypatch.setattr(index, "_run", lambda _command, _budget, a=answer: a)
        with pytest.raises(ValueError, match="unexpected run"):
            index._gh_runs(10)
    for answer in ('{"artifacts": [{}]}', '{"artifacts": [{"name": "x", "expired": "false"}]}'):
        monkeypatch.setattr(index, "_run", lambda _command, _budget, a=answer: a)
        with pytest.raises(ValueError, match="unexpected artifacts"):
            index._usable(run(), 10)
    dispatches: list[list[str]] = []

    def gh(command: list[str], _budget: float) -> str:
        if command[:3] == ["gh", "workflow", "run"]:
            dispatches.append(command)
        if command[:3] == ["gh", "run", "list"]:
            return "[{}]"
        return SHA + "\trefs/heads/main\n"

    monkeypatch.setattr(index, "_run", gh)
    assert index.main(["wait", SHA, "--timeout", "5"]) == 1
    assert dispatches == []


def test_a_run_whose_id_is_a_bool_or_that_lacks_a_conclusion_is_an_error(monkeypatch):
    import pytest

    for record in (
        {"databaseId": True, "headSha": SHA, "headBranch": "main", "status": "completed", "conclusion": "success"},
        {"databaseId": 1, "headSha": SHA, "headBranch": "main", "status": "completed"},
    ):
        monkeypatch.setattr(index, "_run", lambda _command, _budget, r=record: json.dumps([r]))
        with pytest.raises(ValueError, match="unexpected run"):
            index._gh_runs(10)


def test_main_head_reads_only_the_exact_ref(monkeypatch):
    import pytest

    monkeypatch.setattr(index, "_run", lambda _c, _b: f"{OTHER}\trefs/heads/archive/refs/heads/main\n{SHA}\trefs/heads/main\n")
    assert index._main_head(10) == SHA
    for answer in ("", f"{OTHER}\trefs/heads/archive/refs/heads/main\n", "zzz\trefs/heads/main\n",
                   f"{SHA}\trefs/heads/main\n{OTHER}\trefs/heads/main\n"):
        monkeypatch.setattr(index, "_run", lambda _c, _b, a=answer: a)
        with pytest.raises(ValueError, match="unexpected answer from git ls-remote"):
            index._main_head(10)


def test_a_run_is_read_only_with_a_known_status_and_conclusion_and_a_full_sha(monkeypatch):
    import pytest

    good = {"databaseId": 1, "headSha": SHA, "headBranch": "main", "status": "in_progress", "conclusion": ""}
    monkeypatch.setattr(index, "_run", lambda _c, _b: json.dumps([good, {**good, "conclusion": None}]))
    assert len(index._gh_runs(10)) == 2
    for bad in (
        {**good, "status": "completed", "conclusion": None},
        {**good, "status": "completed", "conclusion": "maybe"},
        {**good, "status": "finished"},
        {**good, "status": []},
        {**good, "status": "completed", "conclusion": {}},
        {**good, "status": "queued", "conclusion": "success"},
        {**good, "headSha": "abc"},
        {**good, "databaseId": 0},
    ):
        monkeypatch.setattr(index, "_run", lambda _c, _b, r=bad: json.dumps([r]))
        with pytest.raises(ValueError, match="unexpected run"):
            index._gh_runs(10)


def test_more_runs_than_release_control_searches_is_an_error(monkeypatch):
    import pytest

    runs = [run(OTHER, run_id=n) for n in range(1, index.WINDOW + 2)]
    monkeypatch.setattr(index, "_run", lambda _c, _b: json.dumps(runs))
    with pytest.raises(ValueError, match="more than the 100"):
        index._gh_runs(10)


def test_an_artifact_that_names_another_run_is_an_error(monkeypatch):
    import pytest

    name = f"deployment-descriptor-index-{SHA}"
    own = {"id": 1, "head_branch": "main", "head_sha": SHA}
    monkeypatch.setattr(index, "_run", lambda _c, _b: json.dumps(
        {"artifacts": [{"name": name, "expired": False, "workflow_run": own}]}))
    assert index._usable(run(), 10) is True
    for origin in (
        {**own, "id": 2}, {**own, "head_branch": "feature"}, {**own, "head_sha": OTHER},
        {**own, "id": True}, [], {},
    ):
        monkeypatch.setattr(index, "_run", lambda _c, _b, o=origin: json.dumps(
            {"artifacts": [{"name": name, "expired": False, "workflow_run": o}]}))
        with pytest.raises(ValueError, match="names another run"):
            index._usable(run(), 10)
