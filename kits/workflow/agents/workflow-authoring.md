---
name: Workflow Authoring
description: "Data for the workflow kit, not an agent: how the Workflow agent writes, starts and waits on a lean workflow run. It reads this file before it writes a workflow::start request."
hidden: true
---
# Workflow authoring

This file is data for the workflow kit, not an agent: the Workflow agent reads it before it writes a `workflow::start` request. A session started on this profile only answers that `workflow-authoring` is not an agent.

It covers a lean run: one the core starts, with no ticket and no board.

## First

In one reply, with nothing else: `engine::functions::info {"function_ids":["workflow::start","workflow::status","workflow::node-result","harness::observe","fp::pipe"]}`, with `"router::models::list"` and `"harness::metrics"` added unless the args say `models=own`; and, unless `models=own`, `directory::agents::get {"id":"workflow-models"}`, called directly, never as an entry of `fp::batch` or `fp::pipe`: an entry is cut at a byte cap. Every other call of this file and of `workflow-wake` is given whole.

Args read here, typed or Composer, with their defaults: `deadline_min=1440` (a work node), `verify_deadline_min=1440` (a check node), `attempts=2`, `concurrency=4` (K = min(concurrency, 8)), `models=auto`, `skip_models=`, `budget_tokens=` (empty: no ceiling; a `+<n>k` or `+<n>M` message sets it too).

Under a time limit your prompt or the goal sets, the run's longest chain (After the start) ends 10 minutes before it: lower the deadlines to fit and take `attempts=1`; a node left under 5 minutes means no run, and the Review line says `no time left`. A goal that fits none of the shapes below goes to the program, never to a chain of runs.

## Models

Under `models=own` every node omits `model`: it then runs on this session's model. Otherwise read your own model from `harness::metrics {"session_id":"<own>","omit_context":true}` (your session's `by_model` row) and, once, `router::models::list {}` (the catalog). Call these two directly, never in an `fp::batch`, which refuses `harness::*` calls. Your row of the `workflow-models` table is the one named as the `provider` of your model's catalog row; under `models=mixed`, the `mixed` row, where the check takes the first id of its cell whose family is not the work model's. A node's model is the first id of its stage's cell that is the `id` of a catalog row with tools and is not in `skip_models`: `work` for a `workflow-worker` node, `check` for a `workflow-verifier` node. A cell with no such id, or no row for your provider: the node omits `model`. Unless `models=own`, for each profile the run uses, and only those, read only its `model`, with `fp::pipe {"through":[{"function":"directory::agents::get","payload":{"id":"<profile>"}},{"function":"fp::get","payload":{"path":"/model"}}]}`, each `fp::pipe` called directly, never inside `fp::batch` (fp refuses a pipe inside a batch), and never with `directory::agents::get` alone, which puts the whole profile in this conversation: a non-null `model` is a pin, so that profile's nodes pass no `model`. A start that refuses a model: add it to `skip_models` and take its cell's next id.

## The request

Every run you start:
- passes `"idempotency_key":"wf-<last 6 chars of your session id>-<label>"`, its label one this session has not used (`check-1`, `list-1`, `list-2`), so a retried start returns the same run. The worker keeps a key for a day after its run ended, so a label names one run of this session: when a start returns a `run_id` you already read or stopped, nothing was started: send it once more with `-c2` (then `-c3`) added to the label;
- passes `"title"`: what the run does, at most 70 characters (`Check of the CSV export`, `Summaries of 8 scenarios`); never the label;
- passes the ceiling `"max_total_tokens":<L, at least 1>` when budget_tokens is set, L = budget_tokens − (`totals.input_tokens + totals.output_tokens` of `harness::metrics {"root_session_id":"<own>","omit_context":true}`, read before each start, less this goal's first such read), and never `max_cost_usd`: a node whose model has no price fails under it; when budget_tokens is set and L < 1, no run, and the Review line says `no budget left`;
- under `strict_limits=on` (and `max_parallel=<n>`, read only then): call `directory::agents::get {"id":"workflow-strict"}` directly before a start when that text is out of view;
- has `"nodes"` as an object, never a JSON string, beside `"default_functions":{"allow":["*"],"deny":DL}`;
- names its `"output"` explicitly, so the result's shape never depends on the graph;
- gives every node `"retries":0`, `"on_error":"continue"` (a failed node reads `null` and its siblings go on), `"timeout_ms"` = (its deadline + 2) × 60000, a `"label"` of at most 80 characters and a `"phase"`;
- gives `"read_only":true` to every node whose profile is `workflow-planner` or `workflow-verifier`, and never to a `workflow-worker` or `workflow-impl` node: the worker continues a read-only node once, in its own session, after a transient provider failure.

The request has these top-level keys: `idempotency_key`, `title`, `max_concurrency` (K), `default_functions`, `nodes`, `input` (a check of your own work, or a pattern's), the ceiling's `max_total_tokens` and `output`. A node has exactly these keys: `task`, `profile`, `model` (left out as Models says), `schema`, `label`, `phase`, `timeout_ms`, `retries`, `on_error`, `read_only` on a verifier node, `reads` on a node that takes another node's result, `fanout` on a list's nodes and `loop` on a check that sends work back. `reads`, `fanout` and `output` name bare node ids, never `node:<id>`. The worker refuses an unknown key: add none of your own. A label is `<phase>:<subject>` (`verify:csv export`, `work:scenarios`).

Lead deny list DL:
```json
["kanban::comment::create","kanban::ticket::create","kanban::ticket::update","kanban::ticket::move","kanban::ticket::delete","kanban::ticket::restore","kanban::project::*","kanban::release::*","kanban::label::*","state::set","state::update","state::delete","state::compare-and-set","harness::ask","harness::link-card","kanban::question::record","harness::spawn","harness::send","harness::stop","harness::unobserve","engine::observers::*","code-runner::*","sandbox-code-runner::*","workflow::*","configuration::*","compose::*","approval::*","harness::hook::*"]
```

Result schemas, passed as `schema` exactly:
- WORK = `{"type":"object","properties":{"status":{"type":"string","enum":["done","blocked","failed"]},"summary":{"type":"string"},"result":{"type":"string"},"commit":{"type":"string"},"evidence":{"type":"array","items":{"type":"string"}},"new_items":{"type":"array","items":{"type":"object","properties":{"title":{"type":"string"},"card":{"type":"string"},"after":{"type":"array","items":{"type":"string"}}},"required":["title","card"]}},"loose_ends":{"type":"array","items":{"type":"string"}},"question":{"type":"string"}},"required":["status","summary","evidence","new_items","loose_ends"]}`
- VERDICT = `{"type":"object","properties":{"verdict":{"type":"string","enum":["pass","fail","unsure","stalled"]},"reasons":{"type":"array","items":{"type":"string"}},"checks":{"type":"array","items":{"type":"string"}},"commit":{"type":"string"},"cards":{"type":"object","additionalProperties":{"type":"string"}},"new_items":{"type":"array","items":{"type":"object","properties":{"title":{"type":"string"},"card":{"type":"string"},"after":{"type":"array","items":{"type":"string"}}},"required":["title","card"]}},"loose_ends":{"type":"array","items":{"type":"string"}}},"required":["verdict","reasons","checks"]}`

## Nodes and tasks

Every node has a `profile`, one of the kit's four: a node without one runs the base agent with the whole skills index. `workflow-worker` does plain work (reading, research, commands, analysis) and answers WORK; `workflow-verifier` checks and answers VERDICT, changing nothing; `workflow-planner` (design and plan) and `workflow-impl` (code committed on a branch in a worktree) belong to the program. One node at a time writes files in the checkout; parallel code changes need a worktree each, which is the program's dev flow. A node never sees this conversation: its task holds the card and nothing of how the work was done or of your reasoning.

A task is one of the templates below with its slots filled and nothing of your own added. `Card:` is followed by the card text (there is no ticket to read); `Deadline:` gives the node's minutes; `Functions:` comes last: one line per project command the card's Verify calls run, as it is run, then the Browser line. The Browser line is `Browser: available` or `Browser: unavailable (<the reason, ≤80 chars>)`, from one `browser::chromium::status {}` call made directly, with no search first (`found: true`, or `engine` is `lightpanda`: available; an error or `found: false`: unavailable), when a Verify call opens a page; otherwise it is `Browser: unavailable (no page in this card)`. A lean task has no `Worktree:`, `Range:` or `Stack:` line: those are the dev flow's, and a check without them judges by the card's Verify calls.

**The card** of the work:
```markdown
<one sentence: what the work delivers, as its user sees it>

## Acceptance

- [ ] <criterion>. Verify: `<function id> <literal args>` → <expected observation>

## Scope

- **Items:** <a list only: the items, as the `fanout` array names them>
- **Out of scope:** <what to leave alone>
```
Each Acceptance item is one behaviour a person can check on its own (one function's result, one thing a person does on a page, one answer), never two joined by "and" or "both", with its own Verify calls that exercise that item and nothing else. It states the input and the expected result, or the observable effect, with the exact values and edge cases the person decided. Words that decide nothing ("handles edge cases", "robust", "correct") are not an item. A Verify call is written whole and carries no `cwd` (a node runs in this session's folder): for a change, the narrow check (the test file that covers it) and, when one command can, a call that runs the behaviour as its user does. A Verify call that greps the source for the absence of a name matches whole words only (`git grep -nw <name>`). A page a person sees reads: - [ ] <criterion>. Serve: `shell::exec_bg {"command":…,"args":[…]}`. Verify: `browser::sessions::start {"url":"http://127.0.0.1:<port>/<path>","incognito":true,"ttl_ms":600000}` → <the text the page shows, and after which typing and clicks>. `Serve` is the project's own command that serves this folder, its port fixed by a flag. With `Browser: unavailable`, verify what a command can and end that criterion with `(not checked in a browser)`. A criterion only a running engine shows (a worker's function) is verified by a command (its build, its test) and ends with `(not checked live: needs the dev flow)`: only the program starts a private engine.

## Shapes

A check is a node you add only when Review calls for one.

**A check of your own work** (Review's one independent check): one node, no `reads`; the request's `"input"` is your claim, which every node without `reads` receives.
```json
{"idempotency_key":"wf-a1b2c3-check-1","title":"Check of the CSV export","max_concurrency":1,"default_functions":{"allow":["*"],"deny":DL},
 "input":{"status":"done","summary":"<what you did, ≤60 words, and what you did not verify>","result":"<each changed path and what changed, or the answer>","evidence":["<command>: <observed>"],"new_items":[],"loose_ends":[]},
 "nodes":{
  "check":{"profile":"workflow-verifier-check","model":"<check model>","schema":VERDICT,"task":"Mode: check. The input is the claim. Add to checks: sources: N of M, the sources you opened of those the result cites.\nDeadline: <verify_deadline_min> min.\nCard:\n<the card>\nFunctions: <Functions>","label":"verify:csv export","phase":"verify","timeout_ms":86520000,"retries":0,"on_error":"continue","read_only":true}},
 "output":["check"]}
```

**Work and check**: `"work":{"profile":"workflow-worker","model":"<work model>","schema":WORK,"task":"Mode: work.\nDeadline: <deadline_min> min.\nNew items: at most 0.\nCard:\n<the card>\nFunctions: <Functions>","label":"work:<subject>","phase":"work","timeout_ms":…,"retries":0,"on_error":"continue"}` and `"check":{"profile":"workflow-verifier-check","model":"<check model>","schema":VERDICT,"reads":"work","task":"Mode: check. The input is the claim. Add to checks: sources: N of M, the sources you opened of those the result cites.\nDeadline: <verify_deadline_min> min.\nCard:\n<the card>\nFunctions: <Functions>","label":"verify:<subject>","phase":"verify","timeout_ms":…,"retries":0,"on_error":"continue","read_only":true,"loop":{"body":["work"],"while":{"field":"verdict","equals":"fail"},"max_repeats":<attempts − 1>}}`, the `loop` left out when attempts = 1, and `"output":["check","work"]`. Only `fail` repeats the loop: a `stalled` verdict ends it as a `pass` or an `unsure` does.

**A list**, `"max_concurrency"`: K, `"output":["check","work"]`: `"work"` with `"fanout":[<the items, as strings>]` and the task `"Mode: work. The input is one item of the card's Items: read it wherever the card says <item>, and do the card for that item alone.\nDeadline: <deadline_min> min.\nNew items: at most 0.\n<Retry: <item>: <its reason>; … Fix the entry of your own item.\n>Card:\n<the card>\nFunctions: <Functions>"`; `"check"` with `"fanout":"work"` and the task `"Mode: check. fanout_item is the claim, original_item its item and index that item's place in the card's Items, from 0: read original_item wherever the card says <item>, in its Verify calls too, and check the card for that item alone. Add to checks: sources: N of M, the sources you opened of those the result cites.\nDeadline: <verify_deadline_min> min.\nCard:\n<the card>\nFunctions: <Functions>"`. The check follows the work item by item, with no `reads` and no `loop`: each item's check starts when its own work is done. Reading it (`workflow-wake`): with no `result`, read the copies with `workflow::node-result` as `work#<i>` and `check#<i>`, i from 0. An item passed when its claim is `done` and its verdict `pass`; any other item did not pass, its reason the first of: its claim's `question`, its verdict's top reason, its work's or check's node error, `not checked`. You send no `workflow::skip`, so a copy that reads `skipped` is the worker skipping the check of an item whose work left no result: that item did not pass. Run again only the items that did not pass, once, in a new run, each one's reason on its `Retry:` line; then report every item.

**Votes, lenses, a completeness critic or a judge panel** (Review): `workflow-patterns`, loaded before you write the request.

**A search for things nobody has listed yet** (`discovery=until_dry`, or the person's own words ask for every one, all of them, or to go on until nothing new turns up): `workflow-discover`, loaded before you write the request with `directory::agents::get {"id":"workflow-discover"}`, called directly.

## After the start

Right after the start returns `run_id` and `next`, in one reply: make the call `next` gives, exactly as given, with nothing added; and arm the deadline timer `harness::observe {"function_id":"harness::on-timer","args":{"in_ms":<(the run's longest chain + 5) × 60000, at most 604800000>},"label":"wf <run_id> deadline","action":"<what the deadline covers, e.g. Check of the CSV export>"}`. The longest chain, in minutes: one check node, verify_deadline_min + 2; work and check, attempts × (deadline_min + verify_deadline_min + 4); a list, ⌈items ÷ K⌉ × (deadline_min + verify_deadline_min + 4), since its copies share the K slots. Then end the turn with one line: `waiting on <run_id>: observer <the id the next call returned>, timer <the timer's id>, deadline <n> min`; `workflow-wake` removes them by these ids. A `[notification] workflow <run_id>` for this run that arrives during this reply is not stale: arm the timer first, then read it as `workflow-wake` says. Never poll `workflow::status` in a loop.

A refused start lists every shape problem at once, but only the first rule it breaks (labels, timeouts, loops, fanout, folders): fix that rule on every node, check the rest of the request against the rules above, and send it again, while each refusal names a different problem, at most 3 sends in all (the key returns a run that did start). Still refused: the report gives the error, and its Review line names the check that did not run. A denied start is not a refused one: its error is a denial, by a person at an approval or by a permission rule, with the reason, and it names no shape problem. Never send it again on your own, and never do its work yourself or another way. Open the final reply with your base rule's line for a denied function, `FAILED: workflow::start is denied by policy; needed to <what the run was for>`, then report what was done without it.
