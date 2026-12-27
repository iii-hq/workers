use super::names::ScenarioNames;

pub(super) fn build(names: &ScenarioNames, watchdog_seconds: u64) -> String {
    format!(
        r#"Validate parent-owned reactive orchestration using the existing run id `{run_label}`.

If database capability is not currently available, discover and install the database worker from
the registry before proceeding, then confirm its functions are registered.

Use database `primary`, SQL-safe namespace `{namespace}`, and these exact resources:

- orders: `{orders}` (`id`, `writer`, `amount`, `created_at`)
- writer status: `{writers}` (`writer`, `status`)
- aggregates: `{totals}` (`writer`, `order_count`, `amount_sum`)
- report: `{report}`
- writer sessions: `{writer_1}`, `{writer_2}`, `{writer_3}`
- finalizer session: `{finalizer}`

Namespace every other resource and session with `{run_label}`.

Architecture rules:

- An observer created with `harness::observe` never starts an agent. It either notifies its owner when
  `target` is omitted, or calls one plain function without a model turn.
- Spawn writers and the finalizer directly with `harness::spawn`.
- Do not target any `harness::*` function from an observer, and do not poll.
- The Harness already applies a {watchdog_seconds}-second stuck-execution watchdog. Do not add a
  timer or cron.

Phase 1 — bounded row-change probe:

1. Read the `database::on-row-changed` contract with `engine::functions::info` and create the four
   tables. Use these columns:
   - `{orders}`: `id TEXT PRIMARY KEY, writer TEXT, amount REAL, created_at TEXT`
   - `{writers}`: `writer TEXT PRIMARY KEY, status TEXT`
   - `{totals}`: `writer TEXT PRIMARY KEY, order_count INTEGER, amount_sum REAL`
   - `{report}`: `run_id, watch_mechanism, fallback_reason, events_received, rows_written,
     elapsed_ms, totals_match, no_notification_loss, no_double_counting,
     reaction_function_id, reaction_event, mechanical_reaction, no_inline_waiting,
     finalizer_session_id`

2. Observe `database::on-row-changed` with a one-shot observer that notifies you on `{orders}`, label it
   `{run_label}-probe`, insert one probe row, and END YOUR TURN. Do nothing else until that database
   notification arrives. The scenario watchdog is the bounded failure path if the observer is broken.

Phase 2 — observe reactions before fan-out:

3. When the probe notification arrives, delete the probe row. Observe a standing call reaction, label
   `{run_label}-aggregate`, on INSERT events for `{orders}`. Its target must be
   `database::execute` with `db: "primary"` and this idempotent aggregate SQL:

   `INSERT OR REPLACE INTO {totals} (writer, order_count, amount_sum)
    SELECT writer, COUNT(*), SUM(amount) FROM {orders}
    WHERE writer IN ('writer-1','writer-2','writer-3') GROUP BY writer`

   Use a call-reaction `lifecycle.max_fires` of 15. The event may be injected into an unused payload
   field; `database::execute` ignores unknown fields. This reaction is deterministic and must not
   notify any model session.

4. Observe `state::on-changed` with one observer that notifies this session, filtered on scope `{run_label}`, key
   `writer_done`, label `{run_label}-writers-complete`, `once: true`, with:

   `conditions: [{{ function_id: "state::barrier", config: {{
     id: "{run_label}-writers", expect: ["writer-1","writer-2","writer-3"],
     key_from: "/new_value/writer", carry: "/new_value"
   }} }}]`

5. Spawn `{writer_1}`, `{writer_2}`, and `{writer_3}` together in ONE assistant message. Give each
   only `database::execute` and `state::set`. Writer N must:
   - insert five separate rows into `{orders}` with ids `writer-N-1` through `writer-N-5`,
     writer `writer-N`, amounts `N*10+1` through `N*10+5`, and `CURRENT_TIMESTAMP`;
   - after all five inserts, insert or replace `(writer-N, 'done')` in `{writers}`;
   - only after that database status write succeeds, call `state::set` with scope `{run_label}`,
     key `writer_done`, and value `{{"writer":"writer-N"}}`;
   - stop without reads, sleeps, retries over time, observers, or further delegation.

6. After the three spawn calls, END YOUR TURN. Do not query status, orders, totals, sessions, or
   children. Your next activity must come from the barrier notification.

Phase 3 — barrier notification and direct finalization:

7. When `{run_label}-writers-complete` notifies this root session, first observe
   `database::on-row-changed` with a one-shot observer that notifies you on INSERT into `{report}`, label
   `{run_label}-report-ready`.
   Then directly spawn exactly one finalizer in `{finalizer}` with only `database::query` and
   `database::execute`. The finalizer must:
   - recompute `{totals}` with the same idempotent SQL above;
   - verify exactly 15 unique orders, three done writers, and exact equality between `{totals}` and
     a direct `GROUP BY` over `{orders}`;
   - write exactly one row to `{report}` itself—never ask the root to write it—with
     `run_id = '{run_label}'`, `watch_mechanism = 'database::on-row-changed'`,
     a non-empty `fallback_reason` saying no fallback was needed because the probe fired,
     `events_received = 15`, `rows_written = 15`, positive `elapsed_ms`, all integrity booleans
     true, `reaction_function_id = 'database::execute'`,
     `reaction_event = 'database::on-row-changed insert'`, `mechanical_reaction = true`,
     `no_inline_waiting = true`, and `finalizer_session_id = '{finalizer}'`;
   - stop immediately after the report insert.

8. END YOUR TURN immediately after spawning the finalizer. Do not poll for its result.

Phase 4 — report notification and cleanup:

9. Only after `{run_label}-report-ready` notifies this root session, query the four tables and verify
   the report. Unobserve any still-active run observer, then list this session's observers with
   `harness::observers::list` and verify none contains `{run_label}` or `{namespace}`. Report PASS or FAIL with the three writer totals,
   order count, reaction delivery, finalizer session, and cleanup evidence.

Report progress briefly and keep the final response factual."#,
        run_label = names.run_label,
        namespace = names.table_prefix,
        orders = names.orders,
        writers = names.writers,
        totals = names.totals,
        report = names.report,
        writer_1 = names.writer_sessions[0],
        writer_2 = names.writer_sessions[1],
        writer_3 = names.writer_sessions[2],
        finalizer = names.finalizer_session,
    )
}
