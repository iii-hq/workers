# harness, part 2 (accounts, observers, projects, harnesses, chat, deletion, prompt)

## What there is, by name
- `accounts_turns.iii`: `turn_noted`, `turn_in_doubt`, `turn_forgotten`, `own_turns_listed(listing)` (who lists all turns calls it), `removal_since(given, account)`, `moment_now()`. `accounts.iii`: `resolve_turn`, `must_leave`, `resolve_session`, `resolve_foreign`, `compaction_account`. `accounts_usage.iii`: `record_usage(r, m)`.
- `observers_calls.iii`: `invoke_for_agent({ session_id, policy, holds_lock }, id, namespace, arguments)` is `observe::invoke`; `is_locally_intercepted`, `control_contract`, `native_control_tools`, `agent_send_refusal`.
- `agents.iii`: `resolve_agent(id, functions): AgentChoice`, `resolve_extension`, `agent_snapshot`, `agent_reasoning`. `agents_contracts.iii`: `lookup_contracts`, `preload_contracts`, `effective_contract`, `append_block`, `render_preloaded_functions`. `agents_extend.iii`: `decide_extend`, `extended_by`, `extended`, `extend_result`, `extend_refused`.
- `harnesses_route.iii`: `resolve_route(requested, session_id): Way { route, stored }`, `ForeignTarget`, `find_target`, `harnesses_holding`, `forget_routes`, `check_session_harness`, `refuse_iii_turn`.
- `deletion_guard.iii`: `guard_owner`, `ensure_live`, `begin_dispatch`, `end_dispatch`, `deletion_moved()`. `deletion.iii`: `delete_tree(session_id)`, `recover_deletions()`.
- `discovery.iii`: `functions_now`, `functions_snapshot`, `function_known_absent`, `find_function`. `skills.iii`: `plan_skills`, `new_skill_context(asked, policy)`, `next_skill_context`, `skills_text`. `prompt.iii`: `default_prompt`, `prompt_parts`. `chat.iii`: `chat_settings_now`, `tell_chat_settings(before)`.
- `projects_members.iii`: `stamp_on_send`, `project_of_session`.

## For harness-1
- `start` must call `start_bindings()` aside, `move_old_catalog()`, `seed_catalog()`, `seed_skills()`, `recover_deletions()`, and the queue `harness-session-deletion` must be there.
- The end of a turn must call `deletion_moved()` and `dispose_validators_of(session_id)`.
- Whoever takes in a new configuration calls `tell_chat_settings(before)`, with `chat_settings_now()` from before the change.
- `without_account` takes and gives an Option, and is None when nothing is left: `without_account(o.provider_options)` in place of `.map(all => without_account(all))` (`send_options.iii:37` and `:65`).
- Still needed: `append_resume_nudge`, `finish_stopped_exchange`, `forget_context_items`, `runtime_context(RuntimeAid)`, `static_injections_for(session_id)`, `stop_one(session_id, turn_id): String[]` (the reasons why it is not sure). Their shapes are in `harness-2.stubs.iii`.

## For harness-3
- The status of a deletion that failed is `DeletionFailed`, not `DeletionStatus::Failed` (`sidechat.iii:131`).
- A foreign turn must call `note_turn(foreign_turn(..))`, `forget_turn`, `doubt_turn`.

## Gap: an observer whose target is a function of another worker
For: `harness::observe` of `harness::hook::on-post-turn`, where an agent names a validator of another worker.

    observe(id, "harness::hook::on-post-turn", to: "fp::pipe", args: {..})

`to` only takes a function of this worker. A function of ours in between would change what `harness::hooks::list` shows, and how the hook is called.
Meanwhile: `observe_validator` in `observers.iii` puts it down as `NOT_OBSERVABLE`, and the caller is told so.

## Seen in the original
- `functions/observe.rs`, `send_past_limits`: it is asked only for a send to the caller itself (`send_invocation_context` gives nothing else), and for that it always answers that all is well. So an agent held to `allowed_effects` can send to a conversation that is not held, as far as this check goes. What the engine's own `engine::fx::call` refuses still holds. Not written here, for it never does anything.

## To check
`harness-2.check.sh` copies all sources into /tmp/h2chk and adds `harness-2.stubs.iii` and `harness-3.stubs.iii` for names that nobody has. `harness-2.loop.py [check|test]` also cuts functions of others that do not check yet out of the copy, and says with `V=1` which. Both expect the scripts under /tmp, as `/tmp/h2chk.sh`, `/tmp/h2chk.py` and `/tmp/h2loop.py`.
