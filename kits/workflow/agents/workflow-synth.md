---
name: Workflow Synthesis
description: "Data for the workflow kit, not an agent: how the Workflow agent writes, runs and reads a merged report that another agent checks. Step G loads it when it adds that check."
hidden: true
---
# Workflow synthesis

This file is data for the workflow kit, not an agent: the Workflow agent reads it when Step G of the run protocol adds a check by another agent to the merged report, before it creates the `Synthesize:` ticket, and again before it reads that run when this text is no longer in its conversation. Its requests are exact: the key and node lists of the protocol's Runs section do not apply to them. A session started on this profile only answers that `workflow-synth` is not an agent.

**The ticket.** Create a `Synthesize: <goal, ≤60 chars>` subtask (`workflow-worker`). Its card, the Synthesize card, is this text:

> One report that answers the goal from the done results: every claim cites its ticket as [KEY], disagreements are named, nothing no input supports. `evidence` holds one bare ticket key per ticket the report uses.

**The run** (label `synth`). `<S>` is the Synthesize ticket's key. `<the done items>` is a JSON array with one `{"key":"<KEY>","title":"<its title>","result":"<its result text, verbatim>"}` per done item. With budget_tokens set, the request also has `"max_total_tokens":<L>` (Runs); under `strict_limits=on`, the keys of `workflow-strict` instead.

With attempts of 2 or more:
```json
{"idempotency_key":"<run>-synth","title":"Report: <goal, ≤60 chars>","max_concurrency":1,"default_functions":{"allow":["*"],"deny":DL},
 "input":{"items":<the done items>},
 "accept":{"when":[{"field":"synth-check.verdict","equals":"pass"}],"subject":"synth","reviewer":"synth-check"},
 "nodes":{
  "items":{"call":{"function_id":"fp::compact","at":"/items"},"label":"report:items","phase":"synth"},
  "keys":{"reads":"items.value","call":{"function_id":"fp::map","args":{"path":"/key"}},"label":"report:keys","phase":"synth"},
  "synth":{"profile":"workflow-worker","model":"<work model>","schema":WORK,"reads":"items.value","task":"Mode: work. Ticket <S>.\nDeadline: <deadline_min> min.\nNew items: at most 0.\nThe input holds the done items: key, title, result.","label":"work:report","phase":"synth","timeout_ms":<(deadline_min + 2) × 60000>,"retries":0},
  "cover":{"reads":["keys.value","synth.evidence"],"call":{"function_id":"fp::coverage","args":{"path":""},"at":["/input/keys.value","/input/synth.evidence"]},"label":"report:coverage","phase":"synth","on_error":"continue"},
  "synth-check":{"profile":"workflow-verifier-synth","model":"<check model>","schema":VERDICT,"reads":["synth","items.value","cover.value"],"task":"Mode: synthesis. Run ticket <R>.\nGoal: <the goal, verbatim>\nCard:\n<the Synthesize card>\nDeadline: <verify_deadline_min> min.","label":"verify:report","phase":"synth","timeout_ms":<(verify_deadline_min + 2) × 60000>,"retries":0,"on_error":"continue","read_only":true,"loop":{"body":["synth","cover"],"while":{"field":"verdict","equals":"fail"},"max_repeats":<attempts − 1>}}},
 "output":["synth","cover","synth-check"]}
```

With attempts=1 (no loop: a `fail` is final; `cover` reads at `/keys.value`, outside a loop):
```json
{"idempotency_key":"<run>-synth","title":"Report: <goal, ≤60 chars>","max_concurrency":1,"default_functions":{"allow":["*"],"deny":DL},
 "input":{"items":<the done items>},
 "accept":{"when":[{"field":"synth-check.verdict","equals":"pass"}],"subject":"synth","reviewer":"synth-check"},
 "nodes":{
  "items":{"call":{"function_id":"fp::compact","at":"/items"},"label":"report:items","phase":"synth"},
  "keys":{"reads":"items.value","call":{"function_id":"fp::map","args":{"path":"/key"}},"label":"report:keys","phase":"synth"},
  "synth":{"profile":"workflow-worker","model":"<work model>","schema":WORK,"reads":"items.value","task":"Mode: work. Ticket <S>.\nDeadline: <deadline_min> min.\nNew items: at most 0.\nThe input holds the done items: key, title, result.","label":"work:report","phase":"synth","timeout_ms":<(deadline_min + 2) × 60000>,"retries":0},
  "cover":{"reads":["keys.value","synth.evidence"],"call":{"function_id":"fp::coverage","args":{"path":""},"at":["/keys.value","/synth.evidence"]},"label":"report:coverage","phase":"synth","on_error":"continue"},
  "synth-check":{"profile":"workflow-verifier-synth","model":"<check model>","schema":VERDICT,"reads":["synth","items.value","cover.value"],"task":"Mode: synthesis. Run ticket <R>.\nGoal: <the goal, verbatim>\nCard:\n<the Synthesize card>\nDeadline: <verify_deadline_min> min.","label":"verify:report","phase":"synth","timeout_ms":<(verify_deadline_min + 2) × 60000>,"retries":0,"on_error":"continue","read_only":true}},
 "output":["synth","cover","synth-check"]}
```

The run's chain for the timer (Runs) is attempts × (deadline_min + verify_deadline_min + 4).

**Read the run** on its wake: `workflow::status {"run_id":…}`. The claim is `status.result.synth`, the verdict `status.result["synth-check"]`, the count `status.result.cover.value`. `acceptance` and `loop_ends` are fields of the status reply. When that reply is an `<omitted: …>` marker, read each with `fp::pipe {"through":[{"function":"workflow::status","payload":{"run_id":…}},{"function":"fp::get","payload":{"path":"/acceptance"}}],"preview_chars":8000}` (then `/loop_ends`). With no `result` (a stopped or failed run, or an omitted reply), read each node with `workflow::node-result {"run_id":…,"node_uid":"<node id>#it<k>"}` (`.result`), k from `loop_ends`' `last_done` (`synth-check#it1`: 1, `synth-check`: 0; none: the bare node id): a bare id reads the last pass, and a failed last pass of `synth` holds no report though an earlier one may.

The ticket settles with `kanban::ticket::update {"id":"<S>","status":"<the row's lane>","remove_labels":O,"add_labels":["<the row's label>"],"pills":<pills>,"actor":"workflow","compact":true}`, pills `[{"icon":"circle-help","text":"unverified"}]` with `unverified`, else `[]`, and its terminal comment holds the claim's `result`, the whole report. Take the first row that holds:

| What the run says | Ticket | Line in Finish's `## Result` |
|---|---|---|
| no claim, or the claim's `status` is not `done` | `backlog`, `failed` | none |
| `acceptance.state` `accepted` | `done`, `verified`; the comment ends `Checked: <its run_id, first 10 chars>/<acceptance.reviewed.subject>` | `Synthesis: checked by another agent, passed` |
| any other `acceptance` (`not_accepted`, `conditions_met`, none) | `done`, `unverified`; the comment ends with each line of `acceptance.unmet` (none: `no approval reported`) and each of the verdict's `reasons` | `Synthesis: not approved by its check: <those unmet lines, joined by "; ">` |

**Finish.** Its `## Result` carries the table's line, then `Coverage: <expected minus the number of missing> of <expected> done items listed as used<; left out: <missing>><; listed but not done: <unknown>>`, from `cover.value`; with no `cover` result, `Coverage: not counted`.

Sort the verdict's `reasons`:

| What a reason finds | What runs again | The call |
|---|---|---|
| wording or an omission of the report | nothing after the run: its loop is that redo | none |
| an item's claim with no source, or one its source contradicts | that item, then the synthesis | `kanban::ticket::update {"id":"<KEY>","status":"todo","remove_labels":O,"pills":[],"actor":"workflow","compact":true}`; its next `Retry:` line is that reason |
| a requirement of the goal no item worked | a new item, then the synthesis | create it as Step D creates a new item |
| a goal the person changed | the items it touches, then the synthesis | Replan |

**Redo**, only under synthesize=checked (the person asked for the check), when the first table's last row holds, rounds are left, no user stop, block or budget stop came and, after a redo, the verdict has fewer `reasons` than the one before it. When a row but the first holds: settle the `Synthesize:` ticket by the first table, run Step B for round N+1 with those tickets alone, as after the review, then this synthesis again on the same ticket, its run labelled `synth-<k>` (key `<run>-synth-<k>`), k = 2, 3, … per redo.

Under synthesize=on, where the check was your own choice, start nothing: after its `Synthesis:` line, Finish's `## Result` lists each reason as `- Would redo <the row's What runs again; the first row: the synthesis>: <the reason>`.
