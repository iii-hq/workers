## Joint investigations

`sentinel::investigate_many` accepts `{group_ids: string[], profile_id: string,
request_id: string, hypothesis?: string}`. Select 2–5 distinct IDs; identifiers
and request_id are nonblank and at most 128 UTF-8 bytes; hypothesis is at most
2000 bytes. Responses contain investigation_id, session_id, canonical group_ids,
profile_id, existing and optional first_pass_turn_id: the turn the pass started
with. The pass ends when its session has nothing in flight, so a turn the
session continued in is still the pass. Reuse request_id for a retry of the
same intent. Different intent under that ID is invalid_request.
Active membership conflicts return invalid_request with investigation_overlap;
no partial investigation is started. A failed send leaves a durable failed row;
retrying its request returns that same record, not another model invocation.

The installed directory profile is resolved server-side; its prompt and model
are frozen into the request. Profile functions, metadata, filesystem scope and
preloaded skills are deliberately not granted. Joint mode can read source only through sentinel::source::read, bound to an
invocation session, authorized member and configured Sentinel project mapping.
No generic coder root, shell, web/GitHub mutation or delegation is granted.
Harness dispatch allows only diagnosis recording and this jailed source proxy. Profiles
provide expertise, not authority; no options.agent is mixed with prompt override
(Harness explicitly rejects that combination). Individual investigation stays
on its existing contract/policy. Missing evidence and truncation are explicit
per issue. Each snapshot includes at most 3500 bytes of evidence plus metadata;
the serialized issue envelope is capped at 5000 bytes (escaping may reduce
inline evidence further), and the entire opening message at 32768 bytes.

Schema v3 adds membership and idempotency tables without replacing existing
rows. Each member can find the session through investigations::list(group_id).
Joint diagnoses require invocation session identity and stored membership, and
append a diagnosis without changing any issue status or human decision. Joint
completion/cancellation emits one investigation event per member and releases
reservations; issues themselves are not automatically resolved or ignored.
If the automatic pass finishes without diagnosing every member, the investigation
is failed with partial_diagnosis and the missing member IDs in error. Existing
diagnoses are retained. Completed means all members have at least one diagnosis.

Source reads require group_id, a repository-relative path and optional 1-based
line_from/line_to (at most 200 lines). The proxy returns content, line_from,
truncated and redactions. It allows regular source files only, no dot-paths,
symlinks or traversal, opens each component with openat/O_NOFOLLOW on macOS/Linux,
requires a complete UTF-8 file of at most 256 KiB and returns at most 12000
UTF-8 bytes after whole-file redaction. Oversized files and incomplete or
mismatched PRIVATE KEY PEM delimiters fail closed: no prefix is returned.
Redaction preserves original line positions before selecting the requested
window, including multiline operator patterns, so a body-only PEM window cannot
bypass masking. Other
platforms fail closed. No mapping returns source_unavailable; no root is inferred
from the profile or the chat workspace.

# sentinel

Error monitoring for an iii engine. The engine already exports every worker's
spans and logs; `sentinel` observes the failures among them, groups them
by a deterministic fingerprint so a thousand occurrences read as one problem,
and — this is the part a dashboard cannot do — **freezes the evidence at the
moment of capture**, because the engine's span store is a ring of 10 000 spans
and the trace you want to look at is usually gone by the time you click. From
a group you open an assisted harness investigation beside the page: you watch
it read the code, you steer it, and it records a structured diagnosis against
the group. Resolving and ignoring stay human decisions; regressions are
detected on their own.

## Install

```bash
iii call compose::add worker=sentinel worker=database worker=queue
```

`sentinel` keeps its groups in `database` (SQLite by default, zero-config) and
its ingest in a durable `queue`, so both belong in the same call: without them
the worker starts, reports itself disabled, and waits.

## Quickstart

`sentinel::status` is the one call worth knowing first. It answers whether the
monitor is actually working — not just running:

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let status = iii
        .call(CallRequest {
            function_id: "sentinel::status".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await?;

    println!("{status:#?}");
    Ok(())
}
```

```json
{
  "enabled": true,
  "engine": { "trace_store": "memory", "logs": true },
  "sources": { "trace": true, "log": true },
  "ingest": { "processed_total": 0, "redactions": 0, "lost_before_capture": 0, "…": 0 },
  "stored": { "rows_read": 0, "rows_rewritten": 0, "finished_ms": 1790000000000 },
  "groups": { "open": 0, "regressed": 0, "ignored": 0, "resolved": 0 },
  "repositories": [{ "id": "workers", "path": "/home/me/workspaces/workers", "exists": true, "workers": ["harness"] }]
}
```

Three fields carry most of the diagnostic weight:

- `enabled` is false while the store or the queue has not registered yet —
  the worker is up, ingest is closed, and nothing is being dropped silently.
- `lost_before_capture` counts traces that left the engine's ring before the
  tick's read or the job got to them. A number that climbs is the signal to
  raise the engine's `memory_max_spans`, not a bug in a group.
- `repositories[].exists` says whether a mapped checkout is really on this
  machine. False disables code access for its workers; grouping, evidence and
  regression keep working.

## The page

The console page appears under `errors` while the worker is up: the open
groups ordered with regressions first, and behind each one the frozen
evidence — the span that failed, the exception it carried, the tree around it
and the logs of that trace.

**Investigate** opens a harness session beside the page. You watch the agent
read the checkout mapped to the failing worker, and you can write to it at any
time; a message lands in the turn that is already running. When it has a
cause it records one by calling `sentinel::diagnosis::record`, which is the
only write its policy allows. Besides that it reads the evidence and the code
of that one checkout, and searches GitHub; the engine's raw telemetry is not on
the list at all. Each recording is a version; the most recent one stands and
the earlier ones stay, so the same failure diagnosed twice can be compared.

The chat keeps those functions for as long as it lives: a message can take some
away and never bring one back, whatever is typed in it, and the ADE says so
beside the composer. To change something, open a new chat.

What the agent reads can still leave the machine. The provider of its model
gets the whole conversation, GitHub gets the words of a search, under the login
of `gh` on this machine, and the diagnosis goes into this worker's store. The
agent can't pick another server: it has no web, and none of the GitHub functions
that take the name of a repository, because an address can carry a file out. A
picture is an address too, in a reply or in a diagnosis (both are drawn as
Markdown), and a browser that draws one asks for it. With a harness from before
a session could be held, an investigation gets no code to read, and the first
message you type in it brings back every function the chat would have.

**Open in chat** does the same thing without running anything: the session is
created with the evidence already in the transcript and waits for you to
speak.

Each group is also **triaged** once, five minutes after it is first seen,
into `defect`, `caller_error`, `transient`, `environment` or `test_traffic`,
and the label rides on `sentinel::groups::list` and `::get` as `triage`. A
"function not found" whose function is registered by then is decided
without a model — a restart when it was brief, the environment when it was
not; everything else goes to [`judge`](../judge/) in batches. The judge sees
the group as it was stored, so already redacted. Without `judge` deployed the
groups simply stay untriaged, and a failing judge is left alone for five
minutes. A label is a hint for ordering and filtering, never a state change.
Switch it off, change the wait, or pick the judge and its model under
**Triage** in the page's settings (`triage.provider`, `triage.model`); left
empty, the `judge` worker's own default answers. A new choice labels the
groups still waiting, never relabels the old ones.

The list opens on **Relevant**: defects, regressions, groups not triaged yet,
and caller errors or environment problems that repeat (20 or more
occurrences across an hour or more), since a program repeating a failing call
needs a fix even when its message is a polite refusal. **Noise** holds the
rest, ordered by kind, and each side shows its count, so nothing is more than
a click away. `sentinel::groups::list` takes the same choice as `relevance`.

Resolving and ignoring are yours. An ignore can last forever, for a number of
further occurrences, or until the worker version changes — and the counters
keep running either way, so an ignored group still tells you how often it
happened.

## Investigating from outside the console

```bash
iii call sentinel::investigate group_id=grp_... mode=assisted
iii call sentinel::investigations::get investigation_id=inv_...
```

The session id it answers with is a real console conversation: opening it in
the console puts you in the middle of the investigation, with the same
controls as any other chat.

## Events

Two private functions carry what changed: only `sentinel` calls them, anyone
may observe them, and each handler returns the event it is called with.
Neither takes args; select calls with filters on the event's fields. An event
is a doorbell, not a record: re-read the group or investigation it names.
`sentinel` calls them only while something observes them.

| Function | Args | Event |
|---|---|---|
| `sentinel::on-group-changed` | none; filter on `input.group_id`, `input.op` | `{ op: created \| occurrence \| status, group_id, status, previous_status?, occurrence_count, reason? }` |
| `sentinel::on-investigation-changed` | none; filter on `input.group_id`, `input.investigation_id`, `input.op` | `{ op: created \| recorded \| finished, investigation_id, group_id, session_id, status, error? }` |

`occurrence` events are coalesced per group over one second; `created` and
`status` go out at once. An alert that wants state changes only:

```rust
use iii_sdk::{Capture, Source};
use serde_json::json;

iii.observe(
    Source::function("sentinel::on-group-changed")
        .filters(json!({ "input.op": { "$in": ["created", "status"] } }))
        .capture([Capture::Output]),
    "alerts::on-error-group",
);
```

## What it observes

| Function | Args, filters | Target |
|---|---|---|
| `observability::on-span` (`default` namespace) | none; every span-activity tick. The target reads the tick's traces in one call and queues those that hold an error. One tick reads at a time; ids that arrive meanwhile, or that a failed read gives back, wait (deduplicated, at most 4,096; past that the oldest are dropped and counted in `tick_backlog_dropped`) for one later read no sooner than 300 ms after their own tick, after a backoff of 1 s doubling to 30 s. Waiting ids live in memory only: a restart loses them uncounted | `sentinel::on-trace-activity` |
| `observability::on-log` (`default` namespace) | filter `{ "input.severity_number": { "$gte": 17 } }` (ERROR and above) | `sentinel::on-log` |
| `harness::on-turn-completed` | none | `sentinel::on-turn-completed` |
| `cron::on-tick` | args `{ expression: retention.cron }` | `sentinel::on-schedule` |
| `configuration::on-updated` | filters on `input.id` and `input.event_type` | `sentinel::on-config-change` |

Each takes the event as output. `sources.trace.enabled` and
`sources.log.enabled` add or dispose the first two; `enabled: false`
disposes all but the configuration observer. An observer of a worker that is
not running (`harness`, `cron`) stays pending and becomes active when that
worker registers its function.

## Configuration

Registered with the `configuration` worker under the id `sentinel` and
hot-reloaded in place — every key except `database` takes effect without a
restart. Each field ships with a default, so configure only what you mean to
change:

```yaml
enabled: true
sources:
  trace: { enabled: true }              # traces that hold an error, queued from each span-activity tick
  log:   { enabled: true, join_window_ms: 2000 }   # an ERROR log waits this long for the span of its own trace
redaction:
  patterns: []                          # extra value shapes to redact on capture, from the next failure on; the built-in set always runs
evidence:
  max_bytes: 1048576                    # ceiling for one frozen bundle
  settle_delay_ms: 5000                 # re-read the trace once, to catch ancestors still open at capture
retention:
  evidence_per_group: 5                 # bundles kept per group, plus the first and one per worker version
  occurrences_per_group: 1000
  resolved_ttl_days: 90
investigation:
  model: ""                             # catalog id an investigation opens with; each run may pick another
triage:
  enabled: true
  delay_ms: 300000                      # wait this long after first seen; a restart registers what it was missing
  model: ""                             # as the judge names it; empty keeps the judge's default
  # provider: openai                    # the judge-<provider> to ask; unset keeps the judge worker's default
projects:                               # where a worker's source lives on this machine (formerly `repositories`, still read)
  - id: workers
    path: /home/me/workspaces/workers
    workers: [harness, ade, queue]
service_aliases: {}                     # span service.name → registered worker name, when an SDK reports a binary name
database: primary                       # a `database` worker connection, SQLite or Postgres
```

There are deliberately **no turn, token or cost ceilings**: an investigation
runs beside the group's page where you can watch it and stop it, and a ceiling
that fires mid-investigation throws away the context that was about to pay
off.

Every captured value — messages, stack traces, log bodies, attributes — passes
a redactor before the first insert, and the agent reaches live telemetry only
through proxies that apply the same redactor. It takes what has the shape of a
secret (keys with a known prefix, JWTs, PEM blocks, credentials in an address,
webhooks, the signature of an S3, Azure, Google or CloudFront address) and what
is assigned to the name of one (`DB_PASSWORD=`, `"accessToken":`, `Cookie:`,
`x-api-key:`). After a colon and a space a sentence can follow as well as a
value, so there most names lose only what is quoted or looks made up:
`clientSecret: x7Rk29…` goes, `TokenExpiredError: jwt expired` stays, and so
does a password that is one plain word. It is a list, and what is not on it
passes: a secret after a command's flag (`--password x`), in a sentence, in a
shape nobody knows, or under a name that says nothing. Add its pattern to
`redaction.patterns`. `status.ingest.redactions` shows it working. A text over
64 KB is cut before this, after a whole word, and ends in `…`.

What is already stored goes through the built-in set again after each start and
once a day, so a shape that a new version knows reaches it too; a problem keeps
its place and its history. The groups go first, and new failures wait for them
in the queue, ten minutes at most; the rest goes while they come in. A pass
that stops is tried again within minutes: `status.stored` counts its rows and
says when one last ended, or why the last try did not. A pattern of your own in
`redaction.patterns` holds for the failures captured after you write it, not
for the ones already stored.

Two groups that differed only in a secret read the same after that. Both stay,
with their history: one goes on counting, and `sentinel::groups::get` of the
other says which in `same_as`. It is the one whose next failure is heard of
first: an open one, then a resolved one, then one that waits for a version or
for more failures, and last one ignored for ever; of two alike the older.

Version 0.2.10 and older took only the beginning of some values
(`[redacted:key_value] dXNlcjpw…`). The rest goes, once, when it is quoted or
is one long made-up word (16 characters or more, with no `-`, `_`, `/` or `.`);
a shorter one or a plain word stays until retention removes it, since nothing
tells it from the sentence around it. Once means once for a store: after you go
back to such a version and forward again, what it captured in between keeps the
rest of those values, and only the other shapes go.

A text that went is overwritten in the SQLite file. Pieces of some can stay in
its free space until somebody compacts it (`VACUUM`, with the worker stopped),
and in Postgres until its own vacuum has run. Backups keep what they had.

What a failure says is somebody else's text, and an investigation reads it.
The message it opens with begins with a sentence of Sentinel's and quotes the
title, the messages, the spans and the logs line by line, with no control
character in them; the names of the worker and the function and its version
stand in Sentinel's own lines. What that text could talk the agent into is
bounded by what the agent can call: it is held to its functions and to the
checkout of the worker that failed (`projects`), whatever the harness's own
filesystem boundary is, and gets no code at all when no checkout is mapped.

A `harness` from before it could hold a session to one folder
(`harness::filesystem::info` does not answer `session_boundary: true`) gets
investigations that read no code either: the agent is told so, works from the
evidence, and the page says "no checkout — evidence only". Update `harness` to
have it read code again.

On SQLite, the store is a file of the `database` worker's
(`./data/iii.db` unless its `url` says otherwise), created with the rights any
new file gets there: on most systems the machine's other users can read it.
Where that matters, take the right to its folder away from them.

Every field and its default lives in
[`src/config.rs`](src/config.rs).

## A store shared by the team

`database` names a connection of the [`database`](../database/) worker, and
the store runs on SQLite or Postgres. Point every teammate's sentinel at the
same Postgres and everyone works from the same groups, evidence, triage and
diagnoses:

```yaml
# configuration id `database`
databases:
  primary:
    url: sqlite:./data/iii.db
  sentinel:
    url: ${SENTINEL_DATABASE_URL}       # postgres://user:password@host:5432/sentinel
    tls: { mode: verify-full }          # managed providers: see the database README
```

```yaml
# configuration id `sentinel`
database: sentinel
```

The tables create themselves on the first boot against an empty database;
`database` is the one key that needs a restart. What stays per machine is
worth knowing before you share:

- Groups merge by fingerprint, and the fingerprint includes the namespace:
  teammates on different namespaces see each other's groups side by side,
  not merged into one.
- An investigation's session lives on the machine that opened it. Its
  diagnosis is in the store for everyone; the session opens only there.
- **Resolve until the version changes** compares versions from every machine
  reporting, so a teammate still on the old build reopens the group as a
  regression.
- `projects`, `ignore_services` and the rest of the configuration stay per
  machine; only what the store holds is shared.
- Every sentinel triages: a new group may cost two judge calls when two
  instances reach it in the same sweep.

MySQL is refused at boot: the store relies on `RETURNING`.

The whole suite runs against Postgres too:

```bash
docker run -d --rm -p 127.0.0.1:5439:5432 -e POSTGRES_PASSWORD=pg postgres:17-alpine
SENTINEL_TEST_POSTGRES_URL=postgres://postgres:pg@127.0.0.1:5439/postgres cargo test
```
