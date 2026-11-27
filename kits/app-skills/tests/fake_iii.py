#!/usr/bin/env python3
"""A stand-in for the `iii` CLI, for running the skills' command blocks without an engine.

It answers the calls the skills make, the way iii 0.26 prints them: `iii --no-update-check ps --json` and
`iii --no-update-check trigger <function> [--json <payload>] --engine ws://127.0.0.1:<port> --timeout-ms <ms>`
(the result as JSON on stdout, or `Error: {...}` on stderr and exit 1; a timeout is `Error: <text>`).

The scenario is the JSON file named by FAKE_III:

    {"ps": [...],                       # what `iii ps --json` prints
     "engines": {"49134": {"storage": {"buckets": [...]}}, "49200": {}},
                                        # engines by port; a "storage" entry means the storage worker runs there
     "store": "/tmp/x",                 # where objects live: <store>/<bucket>/<key>
     "size_delta": 0,                   # added to every headObject size (to fake a short upload)
     "style": "0.26",                   # "0.27": errors on one compact line, as iii 0.27 prints them
     "warn": false,                     # true: a `warning:` line on stderr before every answer, as 0.27 can print
     "ps_error": null,                  # a text: `iii ps` fails with it (an old or broken CLI)
     "ps_raw": null}                    # a text: what `iii ps --json` prints instead of the "ps" list

Every call is appended to <scenario>.calls, one JSON line each.
"""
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
    if not function.startswith("storage::") or "storage" not in workers:
        fail({"code": "function_not_found", "message": f"Function {function} not found in namespace default.",
              "stacktrace": None})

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


if __name__ == "__main__":
    main()
