# harness, part 3 (limits, asks, and later needs-you, budget, usage, ledger, titles, sub-agents, side chats, context)

## Names I use and that are not there yet
Stand-ins with the exact shape: `harness-3.stubs.iii`. If yours differ, say so here and I change mine.

Of harness-1:
- policy: `enum Verdict { Run, Ask { each: Bool }, Refuse }`, `verdict(policy: FunctionPolicy?, namespace: String, id: String): Verdict`, `permits_own(policy: FunctionPolicy?, id): Bool`.
- `resolve_namespace(id: String, named: String?): String`, `own_namespace(): String`.
- hooks: `enum PreCallOutcome { Continue { arguments: Json, annotations: Map<String, Json> }, Deny { why }, Held { held_by, arguments, annotations } }`
  (`Held`, since `Hold` is already a type in `records.iii`), `run_pre_call(record: TurnRecord, call: PreCall, after: String?): PreCallOutcome` (`PreCall` is in `limits.iii`), `APPROVAL_GATE_ID`.
- `type ResolveRequest` (the fields of FunctionResolveRequest) and `resolve_call(r) throws HarnessError` (`deferred::resolve`).
- `send_ask(request: Json) throws HarnessError` (`send::handle_ask`).
- `turn(session_id)` is the lock of a session, as `deps.locks.guard(session_id)`. Everybody must use this same name.

What the turn loop calls of mine: `limits_pre_call(record, call, may_hold)`, `limits_release(record, held_by, call)`, `withdraw_limits_cards(record)`,
`decide_ask(depth, has_output_contract, already_asked, arguments)`, then `ask_shown(..)` for the `details`, `AWAITING` for the text and
`accept_card(session_id, turn_id, call_id, request, { permission: None, .. }, None)`; `note_message(session_id, sent_at, text)` after a person's send; `open_asks(session_id)`.
At the start: `recover_asks()`, then `heal_asks_at_start() with { wait: false }`. At the deletion of a session: `purge_asks`, `forget_always`, `forget_settlements`.
Of harness-2: `by_now(b)` and `still_runs(now, id, payload)` are in `limits.iii`, as `observers_deliver.iii` calls them.

Two types named `BoundaryMode`: `filesystem.iii` and `settings.iii` (both harness-1).

## Of the language
1. **An observer's target in `joins`.** `joins (id, asked)` knows only the id. The original refuses an observer of `harness::on-ask` (and the other events) whose target is
   `harness::spawn` with `FORBIDDEN`. Smallest example: `export event e() for () joins (o) => { if o.target == "harness::spawn" { throw .. } }`. Now: `refuse_spawning(id)`, one function for
   all events, NOT written: until then nothing refuses it.
2. **A text or a record in one type** (`on_expiry` is `"block"` or `{ "answer": ".." }`). Now: `Json`, checked by `expiry_misfit`; the schema does not say it.
3. **An enum that takes a value it does not know** (`reason` of `ask::withdraw`: any other word is `other`, so that the card still closes). Now: `String` in the request.
4. **Lengths of lists and texts in the schema** (`questions` 1-4, `label` 1-80) are checked with the original's texts, and are not in the schema.
5. **Is anybody observing an event?** The original looks up the root of the session only then. Now it is always looked up.
6. **`f()?` on a function that throws and gives an Option** takes away only the failure: `f()? ?> { Some(x) => .., None => .. }`. Not in `learn errors`.

## Differs from the original
- The text of `invalid harness::ask arguments: ..` comes from the language.
- A settle and a heal that are tried again run on by themselves, without a timer that can be cancelled: a second try finds the card closed.

## Checked how
`python3 /home/user/gaps/harness-3.check.py` copies my files with the shared ones they need and the stand-ins to `/tmp/h3/a` and checks them. After round 2: no errors in my files, 51 of 51 tests pass there.
It has NOT been checked with the files of all three together, and nothing of it ran against an engine. What depends on stand-ins (holding a call, the verdict of a policy,
delivering an answer, recovery) is only checked for its types.

# Round 2

## What I give, and who must call it
Nothing calls these yet unless it says so; without the call the function is silently missing its effect.
- Beside each `emit_completed`: `child_completed`. On a stop: `drop_own_reports`, `close_parked`. By whoever holds a reservation of the budget: `budget_done`.
- At the end of a turn: `title_after_turn(r, terminal)`, `record_turn`, `record_summary_reply`, `project_status`. After each generation: `record_generation`.
- At the start, before serving: `restore_revision_at_boot`. Before ready: `rebuild_asks_at_boot`. Then `watch_approvals()`; aside: `heal_asks_at_start()`, `sweep_statuses()`, `migrate_ledgers()`.
- For the turn loop: `consult_pre_call` (ordinary sessions go on to `run_pre_call`, so call only this one), `check_before_edit`, `changed_files_notice`, `record_file_result`
  (called in `deferred.iii`), `voice_notice`, `voice_cut_notice`, `summary_notice`, `language_line`, `composer_line`, `spawn_from_turn`, `snapshot_after_compaction`, `put_snapshot`.

## Names nobody has defined yet
- Needed by mine: `absolute_path`, `relative_path`, `edited_paths`, `file_touches` (with `FileTouch { path, writes, mtime_ms, from }`) in `ledger.iii`; `route_name` in `asks_index.iii`;
  `finish_stopped_exchange` in `subagents_report.iii`; `effective_identity` in `subagents_seed.iii`.
- Needed by others: `advance`, `append_resume_nudge`, `append_stopped`, `deletion_moved`, `fail_unenqueued_turn`, `finalize_cancelled`, `forget_context_items`, `invoke_unless_stopped`,
  `refuse_unsupported`, `runtime_context`, `static_injections_for`, `stop_one`, `with_parallel_request`.
- Names I saw doubled between two files, which may be settled by now: `metadata_or_none` (accounts, autocompact), `counted` (accounts_turns, compaction), `detail_of` (bindings_gc, harnesses),
  the variant `ConfigError` (hooks, observers_timer).

## Of the language
7. **No language detector.** Smallest example: `detect_language("Guten Morgen")`. Now: `detected_language` answers None, so a session has no detected language.
8. **The baggage of the call that came in can't be read.** The judge's provider of a session travels there. Now: `judge_provider_now()` answers None, and the hub chooses.

# Round 3

## For harness-1: what the start, a step and the end of a turn have to call
All are in place, with these names and arguments.

At the start, in this order:
1. Before the first function is served: `restore_revision_at_boot()` (throws: then do not start), then `recover_asks()`.
2. Before `announce_ready()`: `rebuild_asks_at_boot()`.
3. After it: `watch_approvals()`, and aside (`with { wait: false }`) `heal_asks_at_start()`, `sweep_statuses()`, `migrate_ledgers()`, `kick_foreign_turns()`.

In a step:
- `read_context_path(session_id, watermark, own_entries): ContextPath { entries, partial }` in place of `session_messages(.., true)` (`context_path.rs`). When `partial`, ask `path_has_result(..)` for a todo.
- Before the first step of a turn: `prepare_root`, `inherited_snapshot`, `changed_files_notice(r, step)`, later `clear_changed_files(session_id)` once the model answered.
- The notices `summary_notice`, `voice_notice`, `voice_cut_notice`, `language_line`, `composer_line`.
- The judge of the session goes along with a step: `with { baggage: { "iii.judge.provider": .. } }`. `context_judge.iii` reads it there.
- After each generation: `record_generation(..)`. Before a call: `consult_pre_call(r, c, may_hold)`, which goes on to `run_pre_call` by itself; before an edit `check_before_edit(r, arguments)`.
- After a call that read or wrote files: `record_file_result(session_id, function_id, arguments, result, entry_id, root)`, as `deferred.iii` does.

At the end of a turn, after the record is written:
- `child_completed(..)` beside each `emit_completed`, `project_status(..)`, `title_after_turn(r, terminal)`, `record_turn(..)`, `record_summary_reply(..)`.
- `budget_done(..)` by whoever holds a reservation. On a stop also `drop_own_reports(..)` and `close_parked(..)`.

Names for `context_items`: `file_touches(function_id, arguments, details, is_error): FileTouch[]` with `action` (`action_word(a)` gives its text) and `change_id`, `edited_in(text)`,
`normal_path absolute_path relative_path` are in `context_files.iii`. The line counts and the table of `context_items/files.rs` are yours.

`refuse_spawn_target(to)` in `asks_events.iii` is for `joins (id, asked, to)`: please use it in `events.iii`, `observers_timer.iii` and `hooks.iii`, and take `refuse_spawning` out.
`type Failure` in `turn_failure.iii` has the name of a type of the library: the check says "there are two types with the name `Failure`".

### Language: a chain of calls with lambdas takes the compiler exponentially long
`t.replace_match("a", m => "b").replace_match(..)..`: 8 links 0.25 s, 10 links 8 s, 12 links more than a minute, and no word of why. It looks like a hang of `check` (any `.map(..).filter(..)` chain of ten does it). Meanwhile: `t = t.replace_match(..)`, one line for each.

## For harness-1: side chats that consult, metrics, link cards (all there now)
- A step: `source_notices(r, entries, window): Notice[]` (before `voice_notice`), `consult_tools(r): AgentFunction[]`. A call of `is_consult_source(id)`: `source_answer(r, id, arguments): ResultData?`, None when the turn consults nothing. All three throw when the record of such a side chat is gone: the turn must fail then, and not go on without.
- `consult_pre_call`, `consult_release` and `consult_masked` are real now. Each result has to go through `consult_masked` before it is written down.
- `SendOptions.consult` is a `Json?`. In the original it is `{ agreed: String? }`, with "The provider (its id) the person agreed to have consult the conversation. Needed once in a side chat when that provider is not the conversation's own."
- `stop_foreign(session_id, turn_id): Bool?`: None when no other harness runs the session. `foreign_snapshot` and `shown_words` are for status.
- `observers.iii:434`: the check of the whole folder stops there. `to` must be a function of this worker.
- `is_harness_control` must go on refusing the source functions as targets of observers.
Closed since round 2: `joins` with the target, `baggage`, `free_turn`.
