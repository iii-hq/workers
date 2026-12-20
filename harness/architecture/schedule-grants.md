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

The target passes the checks an observer's target passes
(`functions/unattended.rs`, shared with `harness::observe` and its delivery):

1. `validate_target`: a plain function (never `harness::*`, an id no agent may
   call, or one of the four), allowed by the session's dispatch policy in the
   namespace it names.
2. `authorize`: the payload is stamped as a turn's dispatch stamps it, then the
   approval gate must answer `allow` for exactly that payload
   (`approval::evaluate`, which writes no pending record). No answer is a
   refusal. A bus with no gate is open, as it is for a direct call; one whose
   gate is away while its hook is still bound is not.

Plus one of its own: a target that a fail-closed `harness::hook::on-pre-call`
observer other than `approval::gate` applies to is refused. That hook stamps the
calling session or may deny the call, and it runs in turns only.

A call that chooses a target then writes a **grant**, and goes on to cron with
`authority: { via: "harness", grant }`. Any other loses the `authority` the
agent wrote, `null` included. Cron keeps a schedule's authority with its target:
a write that does not change the target keeps the stored one, whoever writes. So
an agent that only moves its schedule to another hour does not free it from its
check, and a person's schedule that an agent resumes stays the person's.

An `update` that keeps the target goes out with the `revision` that was checked,
so cron refuses it if someone gave the schedule another target meanwhile.
`resume` has no such guard in cron; what it could let through is a target a
person wrote in that same moment.

A call cron refuses takes its grant with it. One it does not answer keeps the
grant of a `create` or an `update`, since cron may have saved the schedule, and
drops that of a `run`.

Refused outright: a target `{ agent }` (only a person's schedule starts an
agent); a sub-agent's `create`, `update` and `resume` (it would outlive the
sub-agent, as its observers would); the four in another namespace or under a
machine prefix, whose cron worker could not ask this harness; more than 64
schedules for one conversation.

Cron's reads name the chats whose agents observe `cron::on-tick`. An agent's
`list`, `get` and `preview` answer without the name and the session of another
conversation, as `harness::observers::list` does for it.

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
(`ask_store::is_registrant`, on the caller the engine stamps).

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

The folder is the one the target was checked in, less what the session lost
since: never a folder granted later, nor one taken back, and the stricter of the
two boundaries.

The call leaves no dispatch witness: a deletion waits for what its session is
running, and this call is the schedule's. For the same reason a
`shell::exec_bg` job it starts belongs to no session, as an observer's does not.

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

A session deleted without that step (`session::delete` called directly) leaves
grants that run nothing. A fire during a deletion is blocked: the gate may have
answered from settings already purged.

## The ways around

A schedule call that does not come from a turn would skip all of this, so the
four are refused as the target, condition or validator of an observer, as the
target of another schedule, as an `fp::pipe` or `fp::batch` step and to
`code-runner` guests; and inside a call that carries a function id
(`engine::queue::enqueue`, `bridge.invoke`, `bridge.invoke_async`,
`gantry::middleware`), from a turn and from a guest. The refusal says to call it
from the turn.

What can open its own connection to the engine is past the harness: a process
started by `shell::exec`, a `sandbox-code-runner` guest. They are the approval
gate's to hold, as for every other function.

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
  "sealed": { "at": 0, "refusal": "…" },
  "created_at": 0
}
```

Cron drops a grant with `harness::schedules::release` when a schedule stops
carrying it: the schedule is deleted, or a write replaced its target.

## File map

| File | Role |
|---|---|
| `schedules/mod.rs` | the ids, the check both sides make, the functions that carry another's id |
| `schedules/agent.rs` | the four calls from a turn, and cron's reads without other chats' names |
| `schedules/fire.rs` | `harness::schedules::fire` and `release`, the last check of a deleted session |
| `schedules/grant.rs` | the record and its CAS store |
| `functions/unattended.rs` | the policy and approval checks of any call with no one there to approve it |
