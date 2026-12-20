# Schedule grants: design

How a schedule an agent saves in the cron worker stays inside what that agent
may call, for as long as the schedule lives.

Audience: anyone changing `schedules/*`, `functions/unattended.rs`, the dispatch
chokepoint (`functions/observe.rs`) or the deletion of a session.

## The problem

A saved schedule fires with the cron worker's authority, long after whoever made
it left. Cron cannot tell what a session may do: only the harness knows its
policy, its approval settings and its folder. One rule covers it: **an agent may
do to a schedule what it may do to the function the schedule calls.** An agent
must not make a function run later that it could not call now.

A call without `authority` (the apps, the CLI, another worker) is not the
harness's business: it runs as cron does, and its caller could already call the
target.

## When the agent asks

`observe::invoke`, the one dispatch chokepoint, answers these four for a turn
(`schedules/agent.rs`). Everything else about them is cron's.

| Call | Checked target | Grant |
|---|---|---|
| `cron::schedules::create` | the one in the payload | yes |
| `cron::schedules::run` | the stored one (`cron::schedules::get`) | yes, for one fire |
| `cron::schedules::update` with `target` | the one in the payload | yes |
| `cron::schedules::update` without it, `resume` | the stored one | no |

The stored one is read for the harness itself, without the session's stamp: cron
may leave out of an agent's answer what is another conversation's, and a target
checked without its input is not checked. An answer that says `redacted` is
refused.

The target passes the checks an observer's target passes
(`functions/unattended.rs`, shared with `harness::observe` and its delivery):

1. `validate_target`: a plain function (never `harness::*`, an id no agent may
   call, or one of the four), allowed by the session's dispatch policy in the
   namespace it names. A carrier (see [The ways around](#the-ways-around)) is
   held to this for the function it carries too.
2. `authorize`: the payload is stamped as a turn's dispatch stamps it, then the
   approval gate must answer `allow` for exactly that payload
   (`approval::evaluate`, which writes no pending record). No answer is a
   refusal. A bus with no gate is open, as it is for a direct call; one whose
   gate is away while its hook is still bound is not.

Plus one of its own: a target that a fail-closed `harness::hook::on-pre-call`
observer other than `approval::gate` applies to is refused. That hook stamps the
calling session or may deny the call, and it runs in turns only.

A call that chooses a target then writes a **grant**, and goes on to cron with
`authority: { via: "harness", grant }`. Any other call of cron's loses the
`authority` the agent wrote, `null` included. Cron keeps a schedule's authority with its target:
a write that does not change the target keeps the stored one, whoever writes. So
an agent that only moves its schedule to another hour does not free it from its
check, and a person's schedule that an agent resumes stays the person's.

An `update` that keeps the target, and a `resume`, go out with the `revision`
that was checked, so cron refuses them if someone gave the schedule another
target meanwhile.

The four leave with `__harness_schedule_checked: true` in the call's metadata,
beside the `__harness_session` every call of an agent's carries. An agent can
write neither. Cron refuses the four when the session is there and the check is
not (`HARNESS_OUTDATED`): an older harness checks nothing, and a new cron beside
it would run an agent's schedules as a person's.

A call cron refuses takes its grant with it, and so does a `run` that failed in
any way. A `create` or an `update` that cron may have saved keeps it, or the
schedule would exist and never run: an answer that never came, cron's own
`OUTCOME_UNKNOWN` (State did not answer it), and any error but the refusals that
say nothing was changed (`NOT_MADE` in `schedules/agent.rs`).

Refused outright: a target `{ agent }` (only a person's schedule starts an
agent); a sub-agent's `create`, `update` and `resume`, also when it may spawn
(the schedule would outlive it, as its observers would); the four in another
namespace or under a machine prefix, whose cron worker could not ask this
harness; more than 64 schedules for one conversation.

The 64 are counted before the grant is written and again after, so calls at once
do not pass them: each sees the others', and the last to write gives way. The
grant of a `create` that cron never answered counts for an hour, then only once
a fire names its schedule. It stays valid throughout.

### What an agent sees of the others

Cron answers everybody with every schedule. Every `cron::schedules::*` and
`cron::runs::*` call an agent makes comes back without what is not its
conversation's (`agent::hide_others`), one cron gains later included.
`owner.session_id` says whose a schedule is; any other is hidden, whatever its
owner's kind. What stays is the id, the name, the times, the function and the
state (`SCHEDULE_FIELDS`, `RUN_FIELDS`; a field cron gains later stays out until
it is named there). The input, the prompt, every session, the runs' errors (they
quote the input) and a chat's title go, and `left_out` on the row names them:

```jsonc
{
  "id": "…", "name": "Backup", "owner": { "kind": "person" },
  "target": { "function_id": "storage::put" },
  "last": { "status": "failed", "left_out": … },
  "left_out": ["target.input", "last.error"]
}
```

A name stays because it is what a person calls the schedule by when they ask an
agent about it. No agent observes a `cron::schedules::*` or `cron::runs::*` call,
which holds what anybody saves and reads; `cron::on-run` and
`cron::on-schedule-changed` say only what happened.

### `update` and `resume` also ask the person

`iii-permissions.yaml` has no rule for them, so the approval gate holds the
call. The check comes first (`refused_before_asking`, in the turn loop before
its hooks), so nobody is asked about a change that cannot be made, and again at
the chokepoint, since the person may take long to answer.

**A target that needs approval is refused there too, not left to the person's
answer.** The card shows the schedule's id and its new time, not the call the
schedule makes; the yes may be a standing "always allow" of
`cron::schedules::resume`; and on a schedule with a grant each fire would be
blocked anyway. The yes approves the change to the schedule, never its target.
The person resumes such a schedule in the app.

## When it fires

Cron calls `harness::schedules::fire` instead of the target
(`schedules/fire.rs`). Only the connection that serves
`cron::schedules::create` in the harness's namespace may
(`ask_store::is_registrant`, on the caller the engine stamps; iii 0.26, the
oldest this harness runs on, does).

1. Read the grant. A `run`'s is deleted here: one fire, whatever becomes of it.
2. The function, namespace and input cron sends must be the grant's, and so must
   the schedule (the first fire names it when the create's answer was lost).
   **The call is always made with the grant's own target**, never the caller's.
3. The same check again: the frozen policy, the gate's answer for the payload
   about to be sent, the hooks. A grant checked by a gate is not fired without
   one.
4. Call the target with the schedule's `timeout_ms`, stamped with the session.

`{ status: "ok" | "failed" | "blocked", result?, error? }`. `blocked` means the
target was not called; whatever cannot be determined is `blocked`.

Steps 1 to 3 have 10 s in all. Cron waits the schedule's `timeout_ms` and 15 s
more, then records the run as interrupted: past the 10 s the fire is `blocked`,
and the target is not called afterwards.

The folder is the one the target was checked in, less what the session lost
since: never a folder granted later, nor one taken back, and the stricter of the
two boundaries.

The call leaves no dispatch witness: a deletion waits for what its session is
running, and this call is the schedule's. For the same reason a
`shell::exec_bg` job it starts belongs to no session, whatever `session_id` its
input names: `harness::stop` of the conversation does not end it. An observer's
payload may still name one.

## After the session is gone

A schedule outlives the conversation that made it, and so does its grant. What
then applies is always the narrower reading:

| | While the session lives | Once it is deleted |
|---|---|---|
| Policy | the frozen one | the frozen one |
| Approval | the session's settings | the deployment's defaults **and** what the session's settings said when it was deleted |
| Folder | the frozen root, and the granted folders it still has | the frozen root alone |

The gate drops a deleted session's settings and judges it by the defaults, which
may allow more than the person did in that conversation. So
`delete_session_tree::cleanup` checks each grant a last time before it purges
anything (`fire::seal_session`) and keeps the answer on the grant: a refusal
holds for good. Deleting a conversation never gives its schedules something
back, and what only an "always allow" of that conversation allowed ends with it.

| The last check | What the schedule does |
|---|---|
| allowed | runs, under the defaults and the rest of the table above |
| refused | is blocked, with the reason |
| could not be made | is blocked, and says so, and that a person can take it over |

The last one is not a refusal: a gate away for a moment is asked again (after
250 ms and 1 s, 10 s in all for the session). The deletion never fails for it,
since it is the person's. A deletion that failed later and is tried again makes
the check again and keeps the stricter answer: the first try may have purged the
settings it read.

A session deleted without that step (`session::delete` called directly) leaves
grants that run nothing. A fire during a deletion is blocked: the gate may have
answered from settings already purged.

## The ways around

A schedule call that does not come from a turn would skip all of this, so the
four are refused as the target, condition or validator of an observer, as the
target of another schedule, as an `fp::pipe` or `fp::batch` step and to
`code-runner` guests. The refusal says to call it from the turn. Steps and guests
are refused cron's other schedule calls too, but `delete`: nothing there takes
out what is another conversation's.

**Carriers.** `engine::queue::enqueue`, `bridge.invoke`, `bridge.invoke_async`
and `gantry::middleware` call the function their arguments name, with a worker's
authority. From a turn, an observer, a schedule or a guest, a carrier is refused
when it carries a `cron::schedules::*` or `cron::runs::*` call (a guest's may
carry `delete`), anything no agent may call, or another carrier, so
nothing is hidden one level further down. `fp` takes none of them as a step. An
observer's is refused when the observer is made if its
payload says what it carries, and at each delivery. A scheduled carrier's
function must also be one the session could schedule.

**Cron's own records.** `cron::state::*` is cron's private namespace in the state
worker, whose accessors do not ask who calls. A schedule written there carries no
authority, and cron runs it as a person's: no agent calls, observes, targets or
carries it, nor `harness::state::*`, under a machine prefix either
(`schedules::is_private`).

### Gaps

Known, and older than schedules:

- What can open its own connection to the engine is past the harness: a process
  started by `shell::exec`, a `sandbox-code-runner` guest. They are the approval
  gate's to hold, as for every other function.
- A carrier runs a function the session's dispatch policy does not allow, if that
  function is not refused to every agent: the policy and the gate judge the
  carrier, with its arguments. Only a schedule's is held to the policy.
- A project-wide Compose call (`compose::restart` with no `worker`, say), which a
  turn's dispatch refuses, is not refused to an observer.

## The grant

State scope `harness_schedule_grant`, in the state worker's private namespace:
no agent's `state::*` call reads or writes one.

```jsonc
{
  "id": "grt_…",
  "session_id": "…",
  "schedule_id": "…",          // absent until cron names it
  "target": { "function_id": "…", "namespace": "…", "input": {} },
  "policy": { "allow": [], "deny": [] },
  "scope": { "root": "…", "grants": [], "boundary": "workspace" },
  "gated": true,               // an approval gate answered the check
  "once": true,                // a `run`; ends at `expires_at` if nothing fires
  "expires_at": 0,
  "sealed": { "at": 0, "answer": "allowed" },  // or "refused" | "unchecked", with "why"
  "created_at": 0
}
```

Cron drops a grant with `harness::schedules::release` when a schedule stops
carrying it: the schedule is deleted, or a write replaced its target.

## File map

| File | Role |
|---|---|
| `schedules/mod.rs` | the ids, the check both sides make, the functions that carry another's id |
| `schedules/agent.rs` | the four calls from a turn, and cron's answers without what is another conversation's |
| `schedules/fire.rs` | `harness::schedules::fire` and `release`, the last check of a deleted session |
| `schedules/grant.rs` | the record and its CAS store |
| `functions/unattended.rs` | the policy and approval checks of any call with no one there to approve it |
