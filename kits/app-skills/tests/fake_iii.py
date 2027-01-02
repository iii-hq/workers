#!/usr/bin/env python3
"""A stand-in for the `iii` CLI, for running the skills' command blocks without an engine.

It answers the calls the skills make, the way iii 0.26 prints them: `iii --no-update-check ps --json` and
`iii --no-update-check trigger <function> [--json <payload>] --engine ws://127.0.0.1:<port> --timeout-ms <ms>`
and `iii --no-update-check call --engine <address> --timeout-ms <ms> <function> [--json <payload>] [key=value ...]`
(the result as JSON on stdout, or `Error: {...}` on stderr and exit 1; a timeout is `Error: <text>`).

The scenario is the JSON file named by FAKE_III:

    {"ps": [...],                       # what `iii ps --json` prints
     "engines": {"49134": {"storage": {"buckets": [...]}}, "49200": {}},
                                        # engines by port; a "storage" entry means the storage worker runs there,
                                        # a "database" entry the database worker: {"databases": [...],
                                        # "answers": {"<fn>": <result>}, "errors": {"<fn>": {<body>}},
                                        # "missing": ["<fn>"], "timeouts": ["<fn>"]}; formatSql upper-cases by
                                        # default; "functions":
                                        # what engine::functions::list returns (every engine answers it), and
                                        # "serve": {"<ns>": {"content": "..."}} what <ns>::native-ui serves
                                        # (its hash and size computed, unless the entry gives them); "cloud":
                                        # {"<iii-cloud fn>": <result>, or a list of results given in turn (the
                                        # last one again after the list), or {"error": {<body>}}} for the
                                        # iii-cloud worker, through `trigger` and `call`; "canvas": the same for
                                        # the canvas worker and the other functions the canvas blocks call
     "store": "/tmp/x",                 # where objects live: <store>/<bucket>/<key>
     "size_delta": 0,                   # added to every headObject size (to fake a short upload)
     "style": "0.26",                   # "0.27": errors on one compact line, as iii 0.27 prints them
     "warn": false,                     # true: a `warning:` line on stderr before every answer, as 0.27 can print
     "ps_error": null,                  # a text: `iii ps` fails with it (an old or broken CLI)
     "ps_raw": null}                    # a text: what `iii ps --json` prints instead of the "ps" list

Every call is appended to <scenario>.calls, one JSON line each.
"""
import hashlib
import json
import os
import pathlib
import sys
import urllib.parse


STYLE = "0.26"


def fail(error: dict) -> None:
    text = json.dumps(error, separators=(",", ":")) if STYLE == "0.27" else json.dumps(error, indent=2)
    print("Error: " + text, file=sys.stderr)
    sys.exit(1)


def handler_error(**body) -> None:
    fail({"code": "invocation_failed", "message": "handler error: " + json.dumps(body, separators=(",", ":")),
          "stacktrace": "   0: fake::frame\n             at /build/fake.rs:1:1"})


def cloud(scenario_path: pathlib.Path, workers: dict, function: str) -> bool:
    """Answers an iii-cloud or a canvas function the scenario gives; False when it gives none."""
    answers = {**workers.get("cloud", {}), **workers.get("canvas", {})}
    if function not in answers:
        return False
    answer = answers[function]
    if isinstance(answer, list):
        calls = pathlib.Path(str(scenario_path) + ".calls").read_text().splitlines()
        made = sum(1 for line in calls if function in json.loads(line))
        answer = answer[min(made, len(answer)) - 1]
    if isinstance(answer, dict) and set(answer) == {"error"}:
        fail(answer["error"])
    print(json.dumps(answer, indent=2))
    return True


def main() -> None:
    scenario_path = pathlib.Path(os.environ["FAKE_III"])
    scenario = json.loads(scenario_path.read_text())
    args = sys.argv[1:]
    if args[:1] == ["--no-update-check"]:
        args = args[1:]
    with open(str(scenario_path) + ".calls", "a") as calls:
        calls.write(json.dumps(args) + "\n")

    global STYLE
    STYLE = scenario.get("style", "0.26")

    if args[:2] == ["ps", "--json"]:
        if scenario.get("ps_error"):
            print(scenario["ps_error"], file=sys.stderr)
            sys.exit(2)
        if scenario.get("ps_raw") is not None:
            print(scenario["ps_raw"])
            return
        print(json.dumps(scenario.get("ps", []), indent=2))
        return
    if args[:1] == ["call"]:
        rest = args[1:]
        opts, function = {}, None
        while rest:
            token = rest.pop(0)
            if token in ("--engine", "--timeout-ms", "--json"):
                opts[token] = rest.pop(0)
            elif function is None and "=" not in token:
                function = token
        if scenario.get("warn"):
            print(f"warning: the request schema of {function} did not arrive in time; the call binds no stream",
                  file=sys.stderr)
        port = opts.get("--engine", "").rsplit(":", 1)[-1]
        if port not in scenario.get("engines", {}):
            print("Error: Timed out waiting for the engine (no response within the timeout). "
                  "Is the engine running at the given address and port?", file=sys.stderr)
            sys.exit(1)
        if not cloud(scenario_path, scenario["engines"][port], function):
            fail({"code": "function_not_found", "message": f"Function {function} not found in namespace default.",
                  "stacktrace": None})
        return
    if args[:1] != ["trigger"]:
        sys.exit(f"fake iii: unsupported command {args}")

    function = args[1]
    if scenario.get("warn"):
        print(f"warning: the request schema of {function} did not arrive in time; the call binds no stream",
              file=sys.stderr)
    opts = dict(zip(args[2::2], args[3::2]))
    engine = opts.get("--engine", "")
    port = engine.rsplit(":", 1)[-1]
    if not engine.startswith("ws://127.0.0.1:") or port not in scenario.get("engines", {}):
        # Plain text, not JSON, from 0.26 and 0.27 alike.
        print("Error: Timed out waiting for the engine (no response within the timeout). "
              "Is the engine running at the given address and port?", file=sys.stderr)
        sys.exit(1)
    workers = scenario["engines"][port]
    worker = function.split("::", 1)[0]
    if function == "engine::functions::list":
        print(json.dumps({"functions": workers.get("functions", [])}, indent=2))
        return
    if function == f"{worker}::native-ui" and worker in workers.get("serve", {}):
        served = workers["serve"][worker]
        path = json.loads(opts.get("--json", "{}")).get("path")
        if path != served.get("path", f"{worker}/native.js"):
            fail({"code": "invocation_failed", "message": f"UNKNOWN_NATIVE_UI_ASSET: {path}", "stacktrace": None})
        content = served["content"]
        print(json.dumps({"content": content,
                          "hash": served.get("hash", hashlib.sha256(content.encode()).hexdigest()),
                          "size": served.get("size", len(content.encode()))}, indent=2))
        return
    if cloud(scenario_path, workers, function):
        return
    not_found = {"code": "function_not_found", "message": f"Function {function} not found in namespace default.",
                 "stacktrace": None}
    if worker == "database" and "database" in workers:
        database(workers["database"], function, json.loads(opts.get("--json", "{}")), not_found)
        return
    if worker != "storage" or "storage" not in workers:
        fail(not_found)

    payload = json.loads(opts.get("--json", "{}"))
    buckets = workers["storage"].get("buckets", [])
    store = pathlib.Path(scenario["store"])
    if function == "storage::listBuckets":
        print(json.dumps({"buckets": buckets, "config_id": "storage", "count": len(buckets)}, indent=2))
        return
    bucket = payload.get("bucket")
    if bucket not in [b["name"] for b in buckets]:
        handler_error(code="UNKNOWN_BUCKET", bucket=bucket)
    key = payload["key"]
    target = store / bucket / key
    if function == "storage::headObject":
        if not target.is_file():
            handler_error(code="OBJECT_NOT_FOUND", bucket=bucket, key=key)
        print(json.dumps({"content_type": "application/octet-stream", "etag": "\"fake\"",
                          "last_modified": "2026-01-01T00:00:00Z",
                          "size": target.stat().st_size + scenario.get("size_delta", 0)}, indent=2))
        return
    if function == "storage::presignUrl":
        if payload["method"] == "PUT":
            if not payload.get("content_type"):
                handler_error(code="INVALID_PRESIGN_PARAMS", reason="content_type is required for PUT presigns")
            target.parent.mkdir(parents=True, exist_ok=True)
        print(json.dumps({"expires_at": "2026-01-02T03:04:05.123456789Z",
                          "url": "file://" + urllib.parse.quote(str(target))}, indent=2))
        return
    sys.exit(f"fake iii: unsupported function {function}")


def database(worker: dict, function: str, payload: dict, not_found: dict) -> None:
    """The database worker's functions the skills call, answered from the scenario."""
    if function in worker.get("missing", []):
        fail(not_found)
    if function in worker.get("timeouts", []):   # the CLI gave up waiting (the call may still have run)
        print("Error: Timed out waiting for the engine (no response within the timeout). "
              "Is the engine running at the given address and port?", file=sys.stderr)
        sys.exit(1)
    if function in worker.get("errors", {}):
        handler_error(**worker["errors"][function])
    names = [d["name"] for d in worker.get("databases", [])]
    if function != "database::listDatabases" and function != "database::formatSql" and payload.get("db") not in names:
        handler_error(code="UNKNOWN_DB", message=f"unknown database: {payload.get('db')}")
    if function in worker.get("answers", {}):
        answer = worker["answers"][function]
    elif function == "database::listDatabases":
        answer = {"databases": worker.get("databases", []), "count": len(names), "config_id": "database"}
    elif function == "database::formatSql":
        answer = {"sql": payload["sql"].strip().upper()}
    else:
        sys.exit(f"fake iii: no answer for {function}")
    print(json.dumps(answer, indent=2))


if __name__ == "__main__":
    main()
