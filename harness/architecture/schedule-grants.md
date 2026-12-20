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

A schedule without `authority` is a person's or another worker's, whose caller
could already call the target.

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
leaves out of an agent's answer what is another conversation's, and a target
checked without its input is not checked. An answer that says `redacted` is
refused.

The target passes the checks an observer's target passes
(`functions/unattended.rs`, shared with `harness::observe` and its delivery):

1. `validate_target`: a plain function (never `harness::*`, an id no agent may
   call, one of the four or another call about schedules), allowed by the
   session's dispatch policy in the namespace it names. A carrier (see
   [Calls from outside a turn](#calls-from-outside-a-turn)) is held to this,
   and to the rest of the check, for the function it carries too.
2. `authorize`: the payload is stamped as a turn's dispatch stamps it, then the
   approval gate must answer `allow` for exactly that payload
   (`approval::evaluate`, which writes no pending record). No answer is a
   refusal. A bus with no gate is open, as it is for a direct call; one whose
   gate is away while its hook is still bound is not.

A target that a fail-closed `harness::hook::on-pre-call` observer other than
`approval::gate` applies to is refused: that hook stamps the calling session, or
may deny the call, as a turn makes it.

A call that chooses a target then writes a **grant**, and goes on to cron with
`authority: { via: "harness", grant }`. Any other call of cron's loses the
`authority` the agent wrote, `null` included, and the four lose its
`created_by`: cron writes that an agent made the schedule. Cron keeps a schedule's authority with its target:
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

A `create` goes to cron with an `id`: the agent's, or one the harness chooses, so
that its grant names its schedule from the start. Asked again with the same id
and the same body, cron answers the schedule there is; with another body,
`ALREADY_EXISTS`.

A call cron refuses takes its grant with it, and so does a `run` that failed in
any way: cron answers a refusal only when it changed nothing (`NOT_MADE` in
`schedules/agent.rs` lists its codes). A `create` or an `update` that cron may
have saved keeps it, or the schedule would exist and never run: cron's
`OUTCOME_UNKNOWN` (State did not answer its write), an answer that never came or
a connection lost, and a code the harness does not know. The agent is told the
id a lost `create` was sent with, to read it before asking again.

Refused outright: a target `{ agent }` (only a person's schedule starts an
agent); a sub-agent's `create`, `update` and `resume`, also when it may spawn
(the schedule would outlive it, as its observers would); the four, and any other
call about schedules but `delete`, in another namespace or under a machine
prefix, whose cron worker could not ask this harness nor tell whose call it is;
more than 64 schedules for one conversation.

A sub-agent may `run` a schedule, and `pause`, `skip` or `delete` one with the
person asked. A session counts as a sub-agent when it has a parent, or only a
`display_parent_session_id`.

The 64 are counted before the grant is written and again after it is
(`still_room`): each of several calls at once sees the others' grants, and one
that then finds too many gives way. So near the bound, calls made at once may
all be refused, though one alone would have passed.

Grants that can no longer be claimed are swept whenever a session's grants are
listed: a `run`'s whose hour has passed, and, while cron's store is ready, one
older than an hour whose schedule cron does not have, or has as a person's,
another conversation's or calling another function (a write replaced the grant
and its release never came). Until then a grant stays valid.

The four run to their end once started: a stop of the turn does not cut them
short, since they write a grant and cron's record in turn
(`observe::is_locally_intercepted`). A `run` returns once cron has started the
run, not when its target ends.

### What an agent sees of the others

Cron tells an agent all of its own conversation's schedules, and of any other
when it runs, what function it calls and how it went, with `redacted: true`
(`cron/README.md`, "What an agent reads"). It knows whose call it answers by the
`__harness_session` a turn's dispatch puts on it, so an agent makes these calls
from its turn and of this machine's cron worker alone. None is an observer's
target or condition, a schedule's target or a carrier's call, and none is
observed: `cron::on-run` and `cron::on-schedule-changed` say what happened.

The harness keeps to that when it refuses a change of a schedule, or a run: if
the schedule is another conversation's, the refusal says what is wrong with the
function, and of its input only that it is not one the agent may call unasked
(`agent::untold`).

### `update` and `resume` also ask the person

`iii-permissions.yaml` has no rule for them, so the approval gate holds the
call. The check comes first (`refused_before_asking`, in the turn loop and in
`harness::function::call`, before their hooks), so nobody is asked about a
change that cannot be made, and again at the chokepoint, since the person may
take long to answer. The same step refuses a call about schedules in another
namespace and a carrier's call that the chokepoint would refuse.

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
   the schedule. Inputs compare by value, and a number by a few units in its
   last place, as a float may come back from another worker. **The call is
   always made with the grant's own target**, never the caller's.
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
input names: `harness::stop` of the conversation does not end it.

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

## Calls from outside a turn

A schedule call that does not come from a turn would skip all of this, so the
four are refused as the target, condition or validator of an observer, as the
target of another schedule, as an `fp::pipe` or `fp::batch` step and to
`code-runner` guests. The refusal says to call it from the turn. Cron's other
calls about schedules are refused there too, in any namespace: cron answers by
the conversation that calls, and these calls name none. A guest may `delete`.

**Carriers.** `engine::queue::enqueue`, `bridge.invoke`, `bridge.invoke_async`
and `gantry::middleware` call the function their arguments name. From a turn, an
observer, a schedule or a guest, a carrier is refused when it carries a
`cron::schedules::*` or `cron::runs::*` call (a guest's may carry `delete`),
anything no agent may call, or another carrier, so nothing is hidden one level
further down; from a turn the refusal's code is `carried_call_refused`. `fp`
takes none of them as a step. An observer's is refused when the observer is made
if its payload says what it carries, and at each delivery.

What a scheduled carrier calls is checked as the schedule's own target, at the
create and at each fire: the policy, a hook that must run before it, and the
approval gate for the input it hands on (`data`, or `payload` for
`gantry::middleware`), in the namespace `engine::queue::enqueue` names. That
input goes on with the folder stamped, as a target's would.

Other turn rules hold in a schedule too: a Compose call over the whole project
is refused (`call::project_wide_compose_refusal`), and
`coder::scaffold-worker` needs `compose::add` in the policy as well, since its
`start: true` runs it; a starting one asks the gate about `compose::add`.

**Cron's own records.** `cron::state::*` is cron's private namespace in the state
worker. No agent calls, observes, targets or carries it, nor `harness::state::*`,
under a machine prefix either (`schedules::is_private`).

## The grant

State scope `harness_schedule_grant`, in the state worker's private namespace:
no agent's `state::*` call reads or writes one.

```jsonc
{
  "id": "grt_…",
  "session_id": "…",
  "schedule_id": "…",          // the id the create was sent with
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
| `schedules/agent.rs` | the four calls from a turn |
| `schedules/fire.rs` | `harness::schedules::fire` and `release`, the last check of a deleted session |
| `schedules/grant.rs` | the record and its CAS store |
| `functions/unattended.rs` | the policy and approval checks of any call with no one there to approve it |
