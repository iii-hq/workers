"""The made-up chat of cases.json and what stands in for the workers in it: its messages, its traces, and what
`ade::workspace::open` makes of a filter. No engine and no model here."""

from __future__ import annotations

import json
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
DATA = json.loads((HERE / "cases.json").read_text())
SESSION, TRACES = DATA["session"], DATA["traces"]
OPEN = "ade::workspace::open"
# `OpenOutput` in ade/src/functions/workspace.rs: a column of the tab, and the conversation's own panel.
SHARED = (
    '{"tab_id":"tab-1","column":1,"placement":"new_column","screens":["chat","traces"],"sizes":[0.5,0.5],'
    '"activated":true}'
)
OWN = '{"placement":"chat_panel","screens":["traces"],"sizes":[0.5],"activated":false}'
# The fields of `TracesFilter` as ade/src/functions/traces_filter.rs has them, `worker` as it was until December 2026.
ORDER = ["search", "status", "worker", "operation", "last_minutes", "trace_id"]
# Names every trace of a turn has, beside the calls the model made in it.
ALWAYS = [
    "execute harness::send",
    "harness::turn step",
    "function_queue_job",
    "execute session::append",
    "execute router::chat",
]


def dumps(value) -> str:
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False)


def status(trace: dict) -> str:
    return "error" if "failed" in trace else "ok"


def found(trace: dict, worker=None, name=None, state=None, minutes=None) -> bool:
    """As `engine::traces::list` filters: `service_name` only against the worker a trace starts at, which in a chat is
    the harness, `name` against every span with `search_all_spans`, and the time against anything that overlaps it."""

    def has(text, part):
        return not part or str(part).lower() in text.lower()

    names = ALWAYS + [f"execute {fn}" for fn in trace["calls"]]
    return (
        has("harness", worker)
        and any(has(n, name) for n in names)
        and state in (None, "", status(trace))
        and (not minutes or trace["minutes_ago"] - trace["ms"] / 60_000 <= minutes)
    )


def listed(traces: list[dict], now: int, total: int | None = None) -> str:
    """What `engine::traces::list` answers, as recorded from an engine: one trace is one message of the person."""

    def row(t):
        start = now - t["minutes_ago"] * 60_000
        tags = {
            "iii.message.id": f"t_{t['id'][:31]}0",
            "iii.session.id": SESSION,
            "iii.tag.hidden": "harness state",
            "iii.tag.kind": "harness.turn",
            "iii.tag.message": t["message"],
        }
        return {
            "end_time_unix_nano": (start + t["ms"]) * 10**6,
            "error_count": int("failed" in t),
            "name": "execute harness::send",
            "service_name": "harness",
            "span_count": 150 + 11 * len(t["calls"]),
            "start_time_unix_nano": start * 10**6,
            "status": status(t),
            "trace_id": t["id"],
            "trace_tags": tags,
        }

    storage = {
        "archive": "healthy",
        "completeness": "complete",
        "known_dropped_spans": 0,
        "last_error": None,
        "max_disk_bytes": 1073741824,
        "physical_bytes": 10485592,
    }
    return dumps(
        {
            "limit": 100,
            "offset": 0,
            "storage": storage,
            "total": len(traces) if total is None else total,
            "traces": [row(t) for t in traces],
        }
    )


def tree(t: dict, now: int) -> str:
    """What `engine::traces::tree` answers, much shorter than a real one: the root, the turn's step and its calls."""
    start = now - t["minutes_ago"] * 60_000

    def span(name, worker, state, children, message=None):
        events = (
            [
                {
                    "attributes": [["exception.message", message]],
                    "name": "exception",
                    "timestamp_unix_nano": (start + t["ms"] - 100) * 10**6,
                }
            ]
            if message
            else []
        )
        return {
            "attributes": [["iii.session.id", SESSION]],
            "children": children,
            "end_time_unix_nano": (start + t["ms"]) * 10**6,
            "events": events,
            "instrumentation_scope_name": "iii-rust-sdk",
            "links": [],
            "name": name,
            "service_name": worker,
            "start_time_unix_nano": start * 10**6,
            "status": state,
            "trace_id": t["id"],
        }

    last = len(t["calls"]) - 1
    calls = [
        span(f"execute {fn}", fn.split("::")[0], "error", [], t["failed"])
        if i == last and "failed" in t
        else span(f"execute {fn}", fn.split("::")[0], "ok", [])
        for i, fn in enumerate(t["calls"])
    ]
    return dumps(
        {
            "roots": [
                span("execute harness::send", "harness", "ok", [span("harness::turn step", "harness", "unset", calls)])
            ]
        }
    )


def fields_of(contract: dict) -> dict:
    """The filter's fields in the contract, by name, with their JSON types."""
    traces = contract["request_schema"]["properties"]["traces"]
    fields = next(t for t in [traces, *traces.get("anyOf", [])] if "properties" in t)["properties"]
    return {name: int if "integer" in str(spec) else str for name, spec in fields.items()}


def shown(payload: dict, fields: dict) -> dict:
    """What the worker makes of a call: `refused` in its words, or the traces the person then has before them."""
    if payload.get("screen") != "traces":
        return {"other": str(payload.get("screen"))}
    asked = payload.get("traces")
    if asked is None:
        return {"traces": list(TRACES), "all": True}

    def refused(text, code="WORKSPACE_INVALID_FILTER"):
        return {"refused": f"{OPEN}: remote error ({code}): {text}"}

    if not isinstance(asked, dict):
        return refused("invalid type: expected struct TracesFilter")
    f = {}
    for name, value in asked.items():
        if name not in fields:
            known = ", ".join(f"`{n}`" for n in sorted(fields, key=ORDER.index))
            return refused(f"unknown field `{name}`, expected one of {known}")
        if value in (None, ""):
            continue
        if not isinstance(value, fields[name]) or isinstance(value, bool):
            return refused(f"invalid type for `{name}`")
        f[name] = value.strip() if isinstance(value, str) else value
    if f.get("status", "ok") not in ("ok", "error", "unset"):
        return refused(f"unknown variant `{f['status']}`, expected one of `ok`, `error`, `unset`")
    if payload.get("belongs_to") == "workspace" or payload.get("placement") == "new-tab":
        return refused(
            "`traces` opens the conversation's own panel; leave out `placement` and `belongs_to`",
            "WORKSPACE_INVALID_PLACEMENT",
        )
    if payload.get("conversation_id") not in (None, "", SESSION):
        return refused(
            "`traces` filters the calling conversation's own panel, and `conversation_id` names another one",
            "WORKSPACE_NO_CHAT",
        )
    if not 1 <= f.get("last_minutes", 1) <= 10080:
        return refused("`traces.last_minutes` is 1 to 10080 (7 days)")
    one = f.get("trace_id", "").lower()
    if one and not re.fullmatch(r"[0-9a-f]{32}", one):
        return refused("`traces.trace_id` is a trace's id, 32 hex digits")
    if f.get("search") and f.get("operation"):
        return refused("`traces` takes `search` or `operation`, not both")
    for name in ("worker", "operation"):
        if "*" in f.get(name, ""):
            return refused(f"`traces.{name}` is matched as text anywhere in the name; leave out the `*`")
    if not f:
        return refused("`traces` names no filter; leave it out to open Traces as it is")
    if one and len(f) == 1:
        return {"traces": [k for k, t in TRACES.items() if t["id"] == one] or ["another one"], "opened": one}
    match = [
        k
        for k, t in TRACES.items()
        if found(t, f.get("worker"), f.get("operation") or f.get("search"), f.get("status"), f.get("last_minutes"))
    ]
    return {"traces": match, "opened": one}


def answer(fn: str, payload: dict, contracts: list[dict], now: int) -> tuple[str, bool]:
    """What a call of the model gets back, and whether it is an error."""
    if fn == OPEN:
        got = shown(payload, fields_of(next(c for c in contracts if c["function_id"] == OPEN)))
        return (
            (got["refused"], True) if "refused" in got else (SHARED if "all" in got or "other" in got else OWN, False)
        )
    short = [
        {"function_id": c["function_id"], "description": c["description"], "worker": c["function_id"].split("::")[0]}
        for c in contracts
    ]
    if fn == "engine::functions::info":
        ids = payload.get("function_ids") or [payload.get("function_id")]
        return dumps({"functions": [c for c in contracts if c["function_id"] in ids]}), False
    if fn == "engine::functions::list":
        return dumps(
            {
                "functions": [
                    s
                    for s in short
                    if s["function_id"].startswith(payload.get("prefix") or "")
                    and payload.get("worker") in (None, "", s["worker"])
                ]
            }
        ), False
    if fn == "directory::search_functions":
        return dumps(
            {"results": [{"capability": c, "functions": short} for c in payload.get("capabilities") or [""]]}
        ), False
    if fn in ("engine::traces::tree", "engine::traces::spans"):
        trace = next((t for t in TRACES.values() if t["id"] == payload.get("trace_id")), None)
        return (tree(trace, now), False) if trace else (f"{fn}: remote error (not_found): no such trace", True)
    if fn == "engine::traces::list":
        return traces_for(payload, now), False
    return f"{fn}: function_not_found", True


def traces_for(p: dict, now: int) -> str:
    def fits(t):
        start = now - t["minutes_ago"] * 60_000
        return (
            found(t, p.get("service_name"), p.get("name") if p.get("search_all_spans") else None, p.get("status"))
            and (p.get("search_all_spans") or (p.get("name") or "").lower() in ALWAYS[0])
            and start + t["ms"] >= (p.get("start_time") or 0)
            and start <= (p.get("end_time") or now)
            and t["ms"] >= (p.get("min_duration_ms") or 0)
        )

    other_chat = any(k == "iii.session.id" and v != SESSION for k, v in p.get("attributes") or [])
    rows = [] if other_chat else [t for t in TRACES.values() if fits(t)]
    if (p.get("sort_by") or "").startswith("duration"):
        rows.sort(key=lambda t: t["ms"])
    if p.get("sort_order") == "desc":
        rows.reverse()
    return listed(rows[: p.get("limit") or 100], now, len(rows))
