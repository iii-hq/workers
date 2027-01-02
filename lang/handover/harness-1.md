# harness, part 1 (types, state, settings, sessions, models, the turn)

## For harness-2 and harness-3: what there is, by name
These files are checked together, and their 20 tests pass: `types records ids contract schema pipe attachments cancels settings state sessions models policy engine events` (`.iii`).
Nothing of them ran against an engine.
- A call that can throw is matched with `Ok`/`Err`. To match what it gives, name it first: `const r = get_turn(id)`, then `r ?> { Some(t) => .., None => .. }`.
- `types.iii`: `HarnessError` (each `{ why }`; `rejected(code, message, extra)` for one with its own code), `Message`, `ContentBlock`, `Usage`, `Model`, `AgentFunction`, and helpers for Json (`text_at int_at bool_at items_at within there fields_of json_in and without quoted filled some_of`). `also(j, field, value?)` is in `sessions.iii`.
- `records.iii`: `TurnRecord`, `TurnOptions`, `FunctionPolicy`, `TurnOpts`, `SpokenMessage`, `QueuedMessage`, `TurnAccount`, the `Snapshot*` types, `AutocompactRule`, `FilesystemBoundary`. Please don't define them again.
- `state.iii`: `state_get state_set state_delete state_list strict_list cas_value get_turn get_turn_unhydrated put_turn list_turns` and the queue and keys of sends.
- `sessions.iii`: `session_summary patch_meta setting_meta unsetting_meta ensure_session create_session append_message append_custom update_message session_messages messages_after ..`. The `origin` of `append_custom` is a `Json?`.
- `settings.iii`: `config.*`, `chat_settings()`, `read_stored write_stored read_stored_chat write_stored_chat`, `settled_path`, `default_root`.
- `models.iii`: `chat model_info model_lookup model_listed provider_defaults model_supports count_tokens abort_chat`.
- `policy.iii`: `Verdict`, `verdict(policy?, namespace, id)`, `policy_allows policy_allows_in policy_offers permits_own` (each takes a `FunctionPolicy?`), `kept_within clamped subset_policy glob_covered compiles is_leaf plan_calls recorded_calls`, `agent_call_schema description_field_text`. For many questions of one policy: `const c = compiled(p)`, then `allows(c, id)`, `offers(c, id)`, `allows_in`, `offers_in`.
- `engine.iii`: `resolve_namespace(id, named?)`, `own_namespace`, `dispatch`, `dispatch_within`, `invocation_outcome_unknown(code)`, `functions_list functions_info functions_info_batch all_function_ids function_not_found sandbox_router_adapter`, `APPROVAL_GATE_ID`.
- `events.iii`: `emit_observers_changed emit_queued emit_returned emit_started emit_completed announce_ready refuse_spawning`, `AccountRef`, `CompactionCause`, `CompactFailure`.
- `cancels.iii`: the lock of a session is `turn(session_id)`, with that name and no other, as harness-3 has it.

## Since round 2
- `BoundaryMode` stays in `settings.iii`, and only there. `filesystem.iii` uses it. Please define none of your own.
- `refuse_spawning(id)` refuses now, and `throws HarnessError`.
- `hooks.iii`: `run_pre_call(record, call, after?)`, `PreCallOutcome`, `filesystem_boundary(id, options?)`, `hook_args_misread(args)`, `hooks_of`, `static_injections`, `with_static_prompts`.
- `hooks_recall.iii`: `purge_recall(session_id)` belongs to the deletion of a session.

- `send.iii`: `send_ask(request)`, `send_from_call(request, caller_session_id, holds_lock)`, `inject(session_id, text, entry_id, origin)`, `inject_message`, `SEND_ID`. `send_queue.iii`: `unqueue`, `edit_queued`, `move_queued`. `send_start.iii`: `start_turn`.
- `call.iii`: `invoke_target`, `cap_result`, `failed_result`, `error_result`, `denied_result`, `hook_denied`, `scaffold_starts`. `reconcile.iii`: `reconcile`, `settle_result`. `call_contracts.iii`: `prepare_info_result`, `with_contract_updates`.
- `schema.iii`: `misfits_in(schema, value)` gives each misfit with its `breach`; `misfits` still gives the texts.
- `context.iii`: `assemble`, `summarised`, `count_context`. `window.iii`: `build_window`. `compaction.iii`: `run_compaction`, `is_compacting`, `compaction_anchor`. `autocompact.iii`: `autocompact_override`.
- `deferred.iii`: `ResolveRequest` (now with `fs_scope`), `resolve_call(r)` which answers `{ resolved, turn_resumed }`, `resolve_parent(parent, status, result, reason)`, `sweep_expired(records)`, `waits_for_outside(r)`.
- `turn_queue.iii`: `enqueue_step(r, step)`, `kick_turns()`, `redrive_if_idle(r)`, `step_begins`, `step_ends`, `runs_here`.
- Still to come from me: `stop_one(session_id, turn_id): String[]` (the reasons why it is not sure), `finish_stopped_exchange(session_id, turn_id)`, `kick_foreign_turns()`.

## Called by my files, and not there when I looked (names as I call them; change mine if yours differ)
- harness-2: `effective_identity()`, `deletion_moved()` (wakes who waits in `WaitingDeletions`).
- harness-3: `consult_masked(record, content)` (`side_chat/consult/mask::result`; it keeps secrets out of a side chat, so nothing may stand in for it), `record_file_result(session_id, function_id, arguments, result, entry_id, root)` (`file_ledger::record_result`), `ext_send`, `ext_inject`, `judge_bounded`.

## Needed of harness-2
- `turn_noted(r: TurnRecord)`, `turn_in_doubt(session_id)`, `turn_forgotten(session_id)`: what `accounts_facade/conversations` does after each write of a turn. `state.iii` calls them.
- `on_engine_change` in `observers_events.iii` must also call `note_engine_change()` (`engine.iii`). Until then a call that an engine restart cut off ends only when its time is up.
- `learn_sandbox_adapter(sandbox_router_adapter())` with each refresh of the catalog: without it a deny on `sandbox::*` does not cover the ids of a custom adapter.

## Gaps of the language and the library
1. A function can't read a stream that it made itself. Smallest: `const c = call("engine::channels::create", {})`, then `for f in c.reader`. Meanwhile the worker has one more function on the mesh, `harness::read-pipe`, as the llm-router has.
2. A record type has no default values, and an enum no second name for a variant (`agent_trigger` for `agent_call`). Stored records are completed from `turn_defaults()` and `option_defaults()`; the old names are mended in `refs_out`.
   An ARGUMENT with the old name `agent_trigger` is refused, where the Rust worker takes it.
3. One worker has one configuration entry. The chat's, `<id>-chat`, is registered and read by hand in `settings.iii`.
4. The arguments of an observer can't come from a setting that changes (`sweep_expression`).
5. No Unicode NFC for a text: two names that differ only in how an accent is stored count as two in `attachments.iii`.
6. (Settled: `joins (id, asked, to)`.)
7. `call(..)` can't be given up when something else happens first. `dispatch_within` makes the call in a function of its own and waits at a bell.

8. `message` of `harness::send` is a text or a message. It is `Json` in the schema, where the original says both forms.
9. The attributes `iii.tag.message` and `iii.session.id` of the running span can't be set from iii. They are not set.
10. Two forms of an answer in one (`harness::function::call`: a result, or `pending`). Now one record whose fields can be absent.

11. **Settings can't be changed before they are read.** The language reads the configuration strictly before `start`, and a name that it does not know ends the worker. So old keys can't be moved to new names.
   Smallest: a stored `{ "old_name": 1 }` with `config { new_name: Int = 1 }`. Wanted: `fn` of the stored Json that runs before the reading, or old names beside a field. Meanwhile: not done, and the README says so.
12. `export fn f as "harness::x"` in the worker `harness` gives `harness::harness::x` without a word. A hint of the check would have saved the six hook events, which had wrong ids until round 3.
13. A caught error is a `Failure`, and can't be thrown later than in its own `Err(e)` arm. `failure_from(message)` in `types.iii` makes the variant again from the text.

## Left out on purpose
- `clients/generation_capture.rs`: the capture for synthetic tests, behind `III_HARNESS_SYNTHETIC_GENERATION_CAPTURE=1`, with `harness::on-generation-request`, `harness::on-generation-response` and `harness::on-synthetic-memory-receipt`.

## Seen elsewhere
- `session-manager/iii` has no `redacted_thinking` among its content blocks; the harness writes such blocks.

## Round 3
- For harness-2: `account` of `harness::accounts::pin` is required in the golden schema, and optional in the schema of `accounts_pins.iii`. Leaving it out is refused when it comes, so only the schema differs.
- `refuse_spawn_target` is not in `observers_timer.iii`: `timer.rs` does not refuse a spawn either.
- `enum Release` (from `harness-3.stubs.iii`) is now in `hooks.iii`.
