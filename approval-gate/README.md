# approval-gate

The policy and decision surface for human-held function calls
([spec](https://github.com/iii-hq/workers/blob/main/tech-specs/2026-06-agentic/approval-gate.md)). Four surfaces, one
worker:

1. **The gate** — `approval::gate`, a `pre_call` hook. At startup the
   worker observes the harness's `harness::hook::on-pre-call` with it. It
   evaluates per-session mode, allow-lists, inline config `rules` and, when
   one is configured, a policy function, and answers `continue`, `deny`, or
   `hold`.
2. **The filesystem-access watch** — `approval::filesystem-access-watch`, a
   `post_call` hook: the worker observes `harness::hook::on-post-call` with it
   for `shell::*` / `coder::*`. It watches for a jail-scope
   `filesystem_access_request` on a dispatch failure and converts it into a
   `filesystem_access` hold, so the raw rejection does not reach the model.
   See [Folder-access grant watch](#folder-access-grant-watch) below.
3. **The decision plane** — `approval::resolve` plus the per-session settings
   RPCs (`set_mode`, `add_always_allow`, `approve_always`, …). Human/console
   only.
4. **The pending inbox** — an **ephemeral** index of held calls
   (`approval::list-pending` / `approval::get-pending`) plus three event
   functions (`approval::on-pending-created` /
   `approval::on-pending-resolved` / `approval::on-answered`) that
   notification workers and UIs observe. `PendingApprovalRecord.kind` (`"function"` |
   `"filesystem_access"`) tells a console which prompt to render.

The worker keeps **no resolved-approval history**: a record exists only while
a call is held; every record has an explicit deletion path (resolve, turn
abort, session delete). The transcript's `function_result` and the calls of
`approval::on-pending-resolved` are the audit trail. Holds do not expire:
they wait until a human resolves or the turn/session is purged.

## Standalone caveat

This worker codes against the harness contracts
(`harness::hook::on-pre-call`, `harness::hook::on-post-call`,
`harness::function::resolve`, `harness::on-turn-completed`,
`harness::filesystem::grant`/`grants` — see harness.md § Hooks / § API
Reference) and session-manager's `session::on-deleted`. Its observers of the
harness and session-manager functions stay `pending` while a sibling is not
running and become active when the sibling registers its function, so start
order does not matter: the worker boots and serves its RPCs either way.
Lacking `harness::filesystem::grant`/`grants` specifically degrades
`approval::filesystem-access-watch` alone (see
[Folder-access grant watch](#folder-access-grant-watch)) — it never holds,
the rest of the worker is unaffected. The `configuration` worker is the one
hard dependency — it is enabled by default in the engine, and a failed
register/fetch aborts boot. The integration suite exercises the harness
surface against in-process fakes and, when the harness binary is available,
the real harness worker.

## Install

```bash
iii call compose::add worker=approval-gate
```

## Quickstart

```bash
cargo build
./target/debug/approval-gate --url ws://127.0.0.1:49134
```

The authoritative config lives in the engine's `configuration` worker (no
committed `config.yaml`); pass `--config <file>.yaml` only to seed the entry on
its very first registration. A seed that fails to load (it cannot be read,
parsed or validated) is skipped with a warning when an entry is already
stored, as on a restart, and boot goes on with that entry. On a first boot,
with nothing stored, boot fails instead: registering would seed the
built-in defaults, not what the file was for. On a restart the stored entry
wins over a seed that loads, too; when the seed's `never`, `always_ask` or
`policy` differ from it, the gate logs that they were not applied. Change a
running gate's floor with `configuration::set`, not with its seed.

Hold → decide → release, from any client:

```bash
# A held call shows up in the inbox…
iii call approval::list-pending
# …a human allows it (the harness runs the released call)…
iii call approval::resolve session_id=s_1 function_call_id=c_1 decision=allow
# …or denies it with a reason the model can adapt to.
iii call approval::resolve session_id=s_1 function_call_id=c_1 decision=deny reason="not on prod"
```

## Permission model

Per-session mode plus two allow-lists, under a deployment floor no mode
lifts, evaluated in this order (steps 4-7 ported unchanged from the proven
implementation):

1. `approval::*` target → **deny** (`human_only_function`, even under
   `full` — self-escalation defense). `configuration::*` is not human-only:
   see step 2 and [Agent exposure](#agent-exposure)
2. **`never`** match → **deny**, in every mode; no grant lifts it. While
   `never` or `always_ask` lists anything, a configuration write → **deny**
   too, in every mode (`floor_protects_itself`, below)
3. **`always_ask`** match → **hold**, in every mode, unless the first
   inline rule to match the call is a `deny`, or no inline rule matches and
   the `policy` denies it or cannot answer (it stays denied, over any grant:
   the floor only ever makes the gate stricter), or an `approved_always`
   grant covers that exact function (see below for who can make one) and
   the `rules` list is valid as a whole;
   `always_allow`, `allow` rules and a policy `allow` do not lift it
4. mode `full` → allow
5. `approved_always` hit → allow (**every** mode — remembered human decisions)
6. mode `auto` **and** `always_allow` hit → allow (dormant under `manual`)
7. fall through to configuration **`rules`** (first match wins):
   `allow` → allow · `deny` → deny
8. no rule matched: ask the configured **`policy`** function —
   `allow` → allow · `deny` → deny · `needs_approval` → **hold**; a
   reply without a valid `decision` → **hold**; a failed or timed-out call →
   **deny** (`gate_unavailable`). With no `policy` configured → **hold**,
   unless the call only reads, a fix the person began covers it, it puts a
   ready fix live, or the person left the asking to the session's own limits
   (all below)

**What only reads does not ask**, with no rule and no `policy` that decides
it, in every mode, for a call in the conversation's own namespace.

In any conversation:

- what the machine has to offer: `engine::functions::info` and `list`,
  `directory::skills::index`, `list` and `get`, `directory::search_functions`
  and `coder::info`;
- where iii cloud stands: `iii-cloud::status` (`refresh: true` reads GitHub
  and iii cloud again and changes nothing in either),
  `iii-cloud::machine::status`, `iii-cloud::alerts`, `iii-cloud::check::get`,
  what a log said (`iii-cloud::logs::said` and `lines`), what is different
  between two versions (`iii-cloud::version::changes` and `file`) and
  `iii-cloud::check::read`, unless `left`, or the `path` of `version::file`,
  names a file that is closed by the list below;
- `fp`'s transforms (`fp::get`, `fp::pick`, `fp::when`, …), which only work
  out a value.

In a conversation the person opened (the Console's chat, the app, a terminal
or iii cloud), their work on this machine: `control-plane::summary::get`,
`control-plane::attention::list` and `get`, and of `control-plane::activities`,
`list`, `get`, `graph`, `explain`, `result` and `transcript`, what was said in
another conversation. The agent there reads what they read. The gate asks `control-plane::authority::of` whether they opened it, and
only a clear `opened_by_person: true` lets the read go on: a sub-agent, a side
chat, a fix, a channel, a ticket and a schedule ask, as they always did. So does
`session::messages` in any of them; its card says `Read the conversation “X”`.

In a conversation of a project, the files of its folder, since the person
sent the agent to work there: `coder::read-file`, `shell::fs::read`, the
listings (`coder::list-folder`, `coder::tree`, `shell::fs::ls`,
`shell::fs::stat`) and `coder::search`, when every path is inside the folder
the harness stamped on the call. These still ask:

- a file whose name says it holds a key (`.env`, `prod.env`, `*.pem`,
  `*.key`, `id_rsa`, `credentials.json`, `secrets/…`, `*.tfstate`, …);
- a hidden file or folder, but for `.github`, `.gitignore`,
  `.gitattributes`, `.editorconfig` and `.dockerignore`;
- anything in a `config` or `data` folder: iii keeps its workers' settings
  and what they store there, keys in plain text among them;
- `shell::fs::grep`, which may print a line of any of those;
- a file in a conversation with no project, whose folder is the one iii
  runs in.

A `coder::search` that passes runs with `open_files_only: true`, which the
gate adds: it looks into none of the files above, and its `notice` tells the
agent to name one in `path` to search it, which asks. With an `ide` worker
older than that argument, a search asks.

An `fp::batch` or `fp::pipe` passes when each of its steps would pass alone,
by the ladder or by the above. One that would not makes the whole ask; so
does a pipe's step that gets the answer of the step before as a path, or
that a rule judges by its arguments. So a pipe that reads and picks a few
fields passes, and one that ends in a write asks.

The gate goes by the names; the `ide` worker resolves links, refuses what
leaves the folder and keeps its own list of protected files. To be asked
about one of these reads, list its function in `always_ask`.

**What a fix the person began does not ask**, when nothing above decided the
call and it does not only read. The press of "Fix with your agent" or
"Do it for me" on this machine, or of "Fix on <machine>" in iii cloud, is the OK for everything up to
an open pull request. Two kinds of call are asked about, in the conversation's
own namespace:

- `coder::create-file`, `coder::update-file`, `coder::delete-file` and
  `coder::move`, for the files of the fix's own copy of the code;
- `iii-cloud::handoff::push`, which sends that fix.

The gate knows nothing of fixes. It asks `iii-cloud::handoff::allows`, with
the session, the turn and, for a sub-agent, the turn that spawned it, all as
the harness says them; that worker answers from the record it keeps of the
fix (its README, "What a fix does without asking"). Only a clear
`allowed: true` that names the fix lets the call go on. No such worker, an
error, no answer in 2 seconds or an invalid `rules` list: the call holds, as
any other. A step of an `fp::batch` or `fp::pipe` is not asked about, so the
whole asks. `never`, `always_ask`, a rule, the `policy` and what the person
chose for the conversation come first; to be asked about each of these calls
again, list its function in `always_ask`.

**"Deploy the fix" asks nothing here.** `control-plane::attention::respond`
with `action_id: "deploy"` for a ready fix goes on: the control plane takes it
only from the person, or from the agent of a conversation they opened when they
ask for it there in their own words, and refuses every other caller.

**A sending that would do nothing asks nobody.** The same worker may answer
`unreadable` with a reason, when the arguments of `iii-cloud::handoff::push`
are not what that function takes, when the fix has nothing new to send, or when
it is the fix of another chat. The hook denies the call with that reason, and the
agent goes on from it. It holds for a call that `always_ask` or the `policy` sends to a person too, and never lets a call go on.

**A sending that a person decides is written for them.** Which fix it is and what
became of its pull request only that worker knows, so its answer says it in
`sends`: a title ("Send Fix #10 to GitHub and open its pull request"), each
change with its files and whether it was tested, what can be taken back, and the
repository, the branch and the commit's message. The record keeps it as `sends`,
with the title as its `words`. Without that answer `words` is the commit's first
line. Either way `words_cut` is true: the files are not in the line.

A call that goes on this way is what the fix did, not what the person
approved: the hook answers `continue` with `annotations.without_ok`
(`{ did, handoff_id }`), which the harness keeps with the result. So is a
change of files (these four functions and `shell::fs::write`) or a sending
that a rule, the conversation's mode, a grant or the `policy` let go on: nobody
was asked about it either. The gate asks the same worker, with `decided: true`,
only whose fix it is. That never holds or denies the call: with no answer in
half a second it goes on without the annotation.

Step 8 restores the spec's policy step
([§ Yaml policy dependency](https://github.com/iii-hq/workers/blob/main/tech-specs/2026-06-agentic/approval-gate.md#yaml-policy-dependency)).
Inline `rules` are the operator's explicit lines and always win; the policy
decides the rest, so it can judge what a glob cannot (a call's arguments,
which functions write). `approval::*` targets never reach it.
The gate calls the policy function in its own namespace with

```jsonc
{ "function_id": "mail::send", "namespace": "laptop", "session_id": "s_1", "args": { /* whole, credentials replaced */ } }
```

`namespace` is omitted when the harness sends none. `args` are the call's
arguments with the values under credential-named keys replaced by
`"<redacted>"`: a key is trimmed, lowercased and stripped of `-` and `_`,
then matched on its ending (`password`, `passcode`, `secret`, `secrets`,
`token`, `jwt`, `bearer`, `apikey`, `privatekey`, `sshkey`, `auth`,
`authorization`, `authheader`, `credentials`, `cookie`, …), so
`accessToken`, `x-api-key` and `Set-Cookie` are caught while `max_tokens`
is not. A page token (`pageToken`, `next_page_token`) is a cursor and stays,
and so does a `true`, `false` or `null` under a credential-named key
(`skip_auth: true`). The called function's own contract counts too: before
it asks, the gate reads the function's registered request schema
(`engine::functions::info`, within the policy's budget: at most 500 ms, and
at most half of `timeout_ms`), and a value under a property marked
`"writeOnly": true` is replaced as well, however its key is named
(`secrets::set` marks its `value` so). The schema is read in the namespace
the call runs in, and followed through `$ref`, `allOf` / `anyOf` / `oneOf`,
nested properties and array items. When it cannot be read in time, holds a
reference the gate cannot resolve, marks values under keywords the gate does
not follow (`patternProperties`, `if` / `then` / `else`, …), is too large to
walk, or is walked into deeper than 64 levels by the arguments, every
argument value is replaced and only the keys reach the policy, with
`args_withheld: true` on the request; an `allow` from a policy that saw no
values then holds the call instead. A
function that registers no schema is judged by key names alone. When only
some values are withheld, the policy's answer stands: it decides without
them, so a policy that must judge a value should not let it sit under a
credential-named key or a marked property. A function whose worker predates
its marks (a `secrets` older than the one that marks `value`) is judged by
key names only. A
credential inside a value is not caught: a header
in a shell command or a token in a URL reaches the policy as written. Nothing else is clipped or
cut: a policy that judges arguments must see all of them, or a call padded
past a clip would slip by it. It expects

```jsonc
{ "decision": "allow" | "deny" | "needs_approval", "reason": "…", "rule_id": "…", "matched_constraint": { … } }
```

Only `decision` decides, and only as one of those three strings: a reply
without one (a map such as `{"allow": null}` included) holds the call, and an
optional field of the wrong type is dropped, so it never turns a `deny`
into a hold. A `deny` uses the permissions envelope: `rule_id` names the
rule (the policy function's id when the reply has none usable) and `reason`
goes into the message the model sees, both put on one line and clipped to
256 characters; a `matched_constraint`'s field, operator and value reach it
too, each string in them made one line the same way, and a value longer
than that as one clipped line. When the constraint's field names a
credential (`password`, `args.apiKey`) or an argument the contract marks,
its value is replaced by `"<redacted>"`. A failed or timed-out call tells the model only that the
policy did not answer; the error goes to the gate's log. Unknown reply
fields are ignored. The gate waits `timeout_ms` and no longer; the policy call
gets the same deadline and runs as a task of its own, so it still ends there
and drops its waiting reply after the gate has stopped waiting. `approval::evaluate` asks the
policy the same way, so keep a policy free of side effects; for a probe, a
policy `allow` counts as `needs_approval`, since a probe's arguments (a
placeholder, an observer's binding) are not those of the call that will run,
and a policy may judge arguments. With a policy configured, a redelivered
step for a call that is already held finds its pending record and holds
again without asking the policy a second time; two copies of the same step
running at once may both ask it. A stored value that does not parse as a
record counts as held too: the call holds and the policy is not asked. No
one can clear such a value through the gate: the inbox does not show it,
`approval::resolve` does not find it and the purges skip it. The harness
never expires a call a hook holds, so the call waits until its turn is
stopped (`harness::stop`), and the value stays in state until an operator
removes it: `iii call state::delete scope=approval_pending
key=<session_id>/<function_call_id>`. If the read itself fails,
the call is denied (`gate_unavailable`) rather than put to the policy again.
A held call a person allowed, reaching a later binding of the gate in the
same turn, is not put to the policy again either; `never`, the
configuration-write guard and an inline deny still deny it. A call that
`never` (or the configuration-write guard below) denies by then is denied
instead: the floor's denials run before that check, and they run again when
a person allows a held call through `approval::resolve`, which then delivers
the floor's denial instead of running it. Without a policy, a redelivered step
walks the ladder again, as it always has.

Steps 2 and 3 are for functions a deployment keeps away from agents in every
mode (secrets, settings, raw state) or wants a person to approve every time
(a shell, a browser). `never` wins over `always_ask` when both match, and a
call `always_ask` covers is still denied when the first inline rule to match
it is a `deny` (a `deny` an earlier `allow` shadows does not count), or, when
no inline rule matches it, when the `policy` denies it or cannot answer: a
grant does not lift those. Their
patterns use the `rules` grammar without `!` and without whitespace (globs, the `<namespace>/`
qualifier, the same compile errors), and a qualified pattern also covers a
call that names no namespace. A list with an invalid pattern is refused as a
whole: dropping it the way a bad `rules` list is dropped would lift the
floor, so the worker does not boot with it as its stored value, a `--config`
seed with one is a seed that fails to load (above), and a hot reload keeps
the last good configuration. A reload that finds the entry `null` keeps it
too: the built-in default, with empty lists, applies only on a first boot
before anything is stored. The configuration schema
refuses the common mistakes too (`!shell::*`, `*/x`, `peer::…`), so the form
rejects them before they are stored.

The floor protects itself. The human-only check covers only `approval::*`,
so without more an agent in mode `full` could call `configuration::set` on
the gate's own entry and drop `never` and `always_ask`. While either list is
non-empty, the gate denies `configuration::set`, `configuration::ensure`,
`configuration::register` and `configuration::migrate` in every mode and
every namespace, whatever the grants, `rules` or `policy` (rule
`floor_protects_itself`). Reads such as `configuration::get` go through the
ladder as usual. This covers the configuration worker's write functions
only: whatever else can change the stored entry (its files under the `fs`
adapter, through a shell) can drop the floor, so keep those away from agents
or in `never`, as with `state::*` writes below. A person changes the floor
with `configuration::set`, whose
calls do not pass through the gate; the console's form for this entry has
fields for `default_mode`, `grant_reask_limit` and `rules`, not yet for
`never`, `always_ask` or `policy`, and saving it keeps them as they are. With both lists empty the gate does not guard
configuration writes at all.

What lifts `always_ask` is an `approved_always` grant for that exact function
and namespace in the session, whenever it was made: a grant from before the
function was added to `always_ask` lifts it too. A `rules` list that is not
valid as a whole (below) lifts nothing: the call holds, grant or not. Grants are written by
`approval::approve-always`, which a console calls when a person picks
"approve always" on a prompt. The gate denies that function to agents
(human-only), but any caller outside the agent's turn that can reach it, and
anything that can write the `approval_settings` state scope, can make a
grant; keep `state::*` writes away from agents (or in `never`) on a
deployment that relies on `always_ask`. A pending record does not say why a
call was held, so a console cannot tell an `always_ask` hold from any other.
To make a function ask every time again in a session that has a grant for
it, clear the session's settings (`approval::clear-settings`).

`approval::let-through { session_id, limits: true }` is how the person says
once that a conversation's own limits (the harness's `functions.ask`, which
say what runs by itself and what waits for a yes) do the asking in it: a
client calls it for such a conversation, so that a deployment in the default
mode does not ask first, on a card that can't keep the answer. It is no
grant: it answers only the hold of step 8, of a call that `never`,
`always_ask`, the mode and the `rules` all left undecided, with no `policy`
configured and a `rules` list valid as a whole, and only while the harness
says with the call that the session has limits (`limited: true` in the hook's
input and in `approval::evaluate`): it judges the call by them right after the
gate. In such a session the mode is what the limits stand in for, so `manual`
asks about nothing they don't. `limits: false`, or clearing the session's
settings, takes it back. A sub-agent's session is its own: the gate asks
there as before. Human-only, as the rest of `approval::*`.

| Mode | `never` | `always_ask` | `always_ask` + `approved_always` | `rules` `allow` | `approved_always` | `always_allow` | `rules` `deny` | otherwise (`policy`, else hold) |
|---|---|---|---|---|---|---|---|---|
| `manual` | deny | hold | allow¹ | allow | allow | dormant | deny | policy / hold |
| `auto` | deny | hold | allow¹ | allow | allow | allow | deny | policy / hold |
| `full` | deny | hold | allow¹ | allow | allow | allow | allow | allow |

¹ Unless the `policy` denies it, or the `rules` list is not valid as a whole
(below), which holds the call. An `approval::evaluate` probe of such a call
reports a hold while a policy applies, or while a `rules` line for the
function constrains arguments: the probe's arguments are not the call's,
which may meet a deny or the policy the probe did not.

A call both `always_ask` and a `rules` `deny` cover is denied in every mode,
and so is an `always_ask` call no `rules` entry matches that the `policy`
denies or cannot answer for, granted or not.

One call is part of the floor too: `harness::spawn` that names a `harness`
other than `iii` (a sub-agent in another harness, the harness's
chat-harnesses H32) is **held** for the person in every mode, past an allow
rule, a trust entry, an "approve always" grant and the `policy`'s allow. A
`never` match, a `rules` `deny` (the first rule to match it), or, when no
rule matches, the `policy`'s deny or its failure still deny it. Its agent
runs with the person's own permissions in that harness (their Claude Code
rules), so the person approves each one; the harness starts it only on the
release of this hold. `approval::evaluate` answers `needs_approval` for it
(or `deny`).
Without approval-gate on the engine, delegation follows the engine's trust
like every other agent call: the harness starts it with no approval, and
its permission questions still come to the person as cards.

When the configuration entry omits `rules`, the gate denies only this
worker's own `approval::*` surface; every other call **holds**. On startup the
worker seeds/backfills the stored entry so `rules` are editable in the console.

Rule patterns may name an engine namespace: prefix `<namespace>/` to match
one namespace (`laptop/shell::*`); a bare pattern matches every namespace.
The qualifier must be a plain, non-empty namespace: `*/shell::exec` or
`/shell::exec` is a compile error, as is a doubled slash (`laptop//shell::exec`), and the list is then not valid as a whole. Nor is a list with an entry
the gate cannot read (an unknown key, `action`, mode or constraint kind, a
`rule_id` that is not a string). Such a list runs only its readable `deny`
lines (each that compiles), so a typo in one line never loosens another's
deny; the list itself allows nothing (a call a deny line matches is denied,
even one an earlier `allow` shadowed; any other holds), a
grant does not lift `always_ask`, and nothing is seeded into auto mode; mode
`full`, grants and auto-mode trust already stored still apply as they do
before any list, while a session first stored during that time starts with
no auto-mode trust and keeps none after the list is fixed. The gate logs which entry broke it by its place in the
list, never its content. The
`policy` function is not asked about an unmatched call then (it would decide
calls the broken lines meant to deny); on the `always_ask` path, where it
can only deny, it still is.
For a call that names no namespace (an older harness), a qualified `deny`
still matches and a qualified `allow` does not, so it fails closed.
A pattern whose id starts with `hub::` or `peer::` uses a mesh id prefix that
no longer exists. A mesh function keeps its id and lives in the namespace of
its machine: write `<namespace>/<function id>`. `peer::laptop::shell::exec`
becomes `laptop/shell::exec`, `hub::shell::exec` becomes `hub/shell::exec`,
and `peer::*` becomes one rule per machine, such as `laptop/*`. One such rule
stops the whole list from loading, and the gate then asks for every call.
A bare `deny` written for a mesh id's old spelling (`!laptop::shell::exec`,
`!*::shell::pty::*`) still denies the call in another namespace, ahead of
every allow, for now: a call to `shell::exec` in namespace `laptop` is also
checked as `laptop::shell::exec`. An `allow` in that spelling matches nothing,
so the call asks. Write `<namespace>/<pattern>` instead; a later release drops
the old spelling.
"Approve always" grants take no `<namespace>/` qualifier: the namespace is a
separate field and is compared exactly, so a grant never covers another
namespace. The grant's `function_id` is compared exactly too: an approval
prompt stores the held call's own id, and a `*` in it is a plain character (a
grant for `shell::*` allows a call to `shell::*`, never `shell::exec`). A glob
belongs in an `allow` rule or an auto-mode `add-always-allow` entry, both
written by an operator. A grant stored before namespaces existed
covers only the namespace a call without `namespace` runs in. Modes are
unchanged.

## Event functions

All are private functions: only this worker calls them, anyone may observe
them, and each handler returns the event it is called with. Neither takes
args; observers select events with filters on the event's fields. The worker
calls each function only while something observes it. iii delivers each call
to every observer whose filters match: fire-and-forget, at-most-once (drops
are counted per function and reason) and unordered. Reconcile with one
`approval::list-pending` call after a restart or a gap.

| Function | Args | Called when | Event (`input` and `output`) |
|---|---|---|---|
| `approval::on-pending-created` | none; filter on `input.session_id`, `input.session_metadata.<key>` | a call was held and its inbox record written (async, off the hook's hot path) | `PendingApprovalRecord & { status: "pending" }` — redacted args, session context: self-sufficient for notification copy. `words` says what the call does, and to what, in one line, for the person who decides; it may carry a command or a path, so a channel leaves it out. `sends`: of a fix's sending, all of what the person decides on |
| `approval::on-pending-resolved` | none; filter on `input.session_id`, `input.session_metadata.<key>` | a pending call left the inbox (exactly once per record) | `PendingResolvedEvent { session_id, turn_id, function_call_id, function_id, pending_at, outcome: "allow" \| "deny" \| "aborted", reason?, session_metadata?, resolved_at }` — `reason` is the operator's, on deny; `pending_at` tells which hold ended, since the same call can be held again |
| `approval::on-answered` | none; filter on `input.session_id`, `input.session_metadata.<key>` | a person answered a held call through `approval::resolve`, from any surface (once for each hold, also when the allowed call is held again for something else; never for a call a rule let through or a purge) | `AnsweredEvent { session_id, function_call_id, pending_at, decision: "allow" \| "deny", session_metadata?, answered_at }` — what the person said, with nothing of what was asked |

A multi-tenant notification worker observes only its own sessions by
filtering on the record's denormalized `session_metadata`, and reads the
event from the envelope's output with `capture: ['output']`:

```ts
iii.observe(
  {
    function_id: 'approval::on-pending-created',
    filters: { 'input.session_metadata.owner': { $eq: 'u_1' } },
    capture: ['output'],   // the target reads the event as payload.output
  },
  'notify::approval-requested',
)
```

```rust
iii.observe(
    Source::function("approval::on-pending-resolved")
        .filters(json!({ "input.session_id": { "$eq": session_id } }))
        .capture([Capture::Output]),
    "notify::approval-cleared",
);
```

The worker calls each function only while something observes it.

## Folder-access grant watch

When a `shell::*` / `coder::*` call fails with a jail-scope error (`S215`,
`S220`, `C215`, `C220`) whose message carries a `filesystem_access_request=<json>` tail,
`approval::filesystem-access-watch` (a `post_call` hook, observed with
`on_error: "fail_open"` so a crashed/absent watch never turns an
already-decided result into a stuck call) converts the failure into a
`kind: "filesystem_access"` pending record instead of letting the raw denial
reach the model. The record's
`access_request: { requested_root, attempted_path, error_code }` is what the console
shows: "allow access to `requested_root`?".

Before holding, the watch stands down (delivers the original error, no
prompt) whenever:

- the offending dir **is** the session's own workspace (`metadata.working_dir`)
  or under it — that is a harness stamp hole, not something a grant fixes;
- the harness already reports a durable grant covering the dir
  (`harness::filesystem::grants`) — shell rejecting anyway is a store/stamp
  skew, not something a re-ask resolves. This holds only for a call in its
  implicit namespace: the harness stamps a stored grant on those calls only,
  so a call in another namespace is asked for the folder again;
- the user already **denied** this dir earlier in the session
  (`approval_filesystem_access_denied/<session_id>`);
- the call has already been re-asked `grant_reask_limit` times (default `3`,
  configurable — see below);
- the harness doesn't implement the workspace-grant control plane at all
  (`harness::filesystem::grants` fails) — the watch stands down entirely
  rather than looping.

Resolving a `filesystem_access` record's `allow` decision takes an additional
`grant_scope` (`once` | `session` | `always`, default `once`):

| Scope | Effect |
|---|---|
| `once` | The release carries `extra_roots: [dir]` — trusted for just this one call. |
| `session` | `harness::filesystem::grant` first (durable for the rest of the session), THEN release with no `extra_roots` — the harness stamps the grant on every subsequent call itself. Falls back to `once`-style `extra_roots` if the grant call fails, so the user's click still works. |
| `always` | Same as `session`, PLUS a best-effort append of `dir` to the `shell` deployment configuration's `fs.host_roots` (`configuration::get`/`configuration::set {id: "shell"}`). A persist failure is logged and never blocks the release. |

For a call held in another namespace, session and always last one call: the folder grant never reaches this namespace's shell or session roots.

`deny` records the dir in `approval_filesystem_access_denied/<session_id>` (so the same
session won't be re-asked about it again) before delivering a denial whose
default reason mentions folder access specifically (`"user denied folder
access to <dir>"` unless the operator supplies their own).

**Degraded modes** — the watch is entirely additive and fails toward "do
nothing, deliver the original error":

- **No shell `filesystem_access_request` support** (older shell/coder): the ladder never
  finds a hint, so `filesystem-access-watch` never holds — behaves as if it did not
  observe the hook at all.
- **No harness workspace-grant control plane** (older harness): the
  "already granted?" check fails, so every candidate stands down — no holds,
  no prompts, just the original error.
- **Harness/console down when the hook fires**: `on_error: "fail_open"`
  delivers the original error unchanged; nothing is stuck.

## Configuration

The whole config — runtime wiring **and** deployment approval defaults — lives
in the single engine configuration entry **`approval-gate`** (operator-edited
through its explicit form in the Console's global Settings modal; reactive reload, no polling). There is
**no committed `config.yaml`**. On first boot the worker seeds the entry with
the built-in defaults (including `rules`) so the editor is pre-filled; existing
stored values are never overwritten except to add a missing `rules` field.

```jsonc
{
  "default_mode": "manual",        // manual | auto | full — sessions with no stored settings
  "rules": [                       // first match wins; no match → hold
    "!approval::*",
    { "function": "state::get", "action": "allow", "modes": ["auto"] }
  ],
  "grant_reask_limit": 3,          // approval::filesystem-access-watch re-asks per held call before standing down
  "policy": {                      // optional; absent or null → a call no rule matched holds
    "function_id": "policy::check_permissions",
    "timeout_ms": 2000             // default 2000, at most 3999; a slower answer denies the call
  },
  "never": ["secrets::*"],         // denied in every mode; no grant lifts it (default [])
  "always_ask": ["shell::*"]       // held in every mode unless "approve always" (default [])
}
```

`policy.timeout_ms` counts against the gate hook's own 5 s budget
(`harness::hook::on-pre-call`, `fail_closed`): after the policy answers
`needs_approval`, the gate still reads the session and writes the pending
record before it can return `hold`, and past 5 s the harness denies the
call. The gate keeps one deadline for the whole hook: the session read gets
what is left of the 5 s after time is kept back for the write, at most 1 s;
when nothing is left the call is denied (`gate_unavailable`) and no record
is written. So `timeout_ms` must be below 4000 (the schema's `maximum` is
3999), and the default is 2000. An empty `policy.function_id`, an `approval::*` one (asking
`approval::evaluate` would ask the policy again, without end), or a
`timeout_ms` of 0 or of 4000 and more is refused like any other invalid
value: boot fails, and a hot reload keeps the last good configuration.

`configuration` is a **required boot dependency**: the worker registers the
schema and fetches the authoritative value at startup, and a failed
register/fetch aborts boot (the gate must run on a known, authoritative policy
surface, never a guessed one). When no value is stored yet the built-in
defaults above are seeded and used. **Every field hot-reloads on
`configuration::set` — nothing requires a restart**.

## Agent exposure

Deny **all** `approval::*` and `configuration::*` functions to in-run agents:
`resolve` would let an agent approve its own held calls, the settings RPCs
are self-escalation, and a configuration write can rewrite the gate's own
entry. The gate backs up only part of this: its `human_only_function` rule
denies every `approval::*` call, in every mode, and while `never` or
`always_ask` lists anything it denies the `configuration::*` writes
(`set`, `ensure`, `register`, `migrate`) in every mode as well. Without a
floor, a `configuration::*` call goes through the ladder like any other
function, so mode `full`, a grant, an `allow` rule or the policy can let it
through: keeping it off agent allow-lists is then the only defense.
`list_pending` / `get_pending` are read-only and redacted, but they
enumerate held calls **across sessions** — keep them off agent allow-lists
too.

## Local development & testing

```bash
cargo test                                   # lib suites: pure unit + engine-backed handlers
cargo test --test integration               # engine-backed; self-skips without the engine and state binaries
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
./target/debug/approval-gate --manifest      # registry-publish manifest
```

The engine-backed suites spawn a real engine (`III_ENGINE_BIN` or `iii` on
PATH) with its `configuration` worker, run this repo's standalone `state`
worker beside it (`III_STATE_BIN`, built with `cargo build` in `state/`),
register the production surface in-process, and fake sibling RPCs where noted
(`session::get`). With `CARGO_BIN_EXE_harness` pointing at a built harness
binary, `tests/harness_integration.rs` additionally boots the real harness
worker for cross-worker hold / sweep / resolve checks.

```bash
III_ENGINE_BIN=$(command -v iii) III_STATE_BIN=../state/target/debug/state cargo test
```

## Architecture documentation

Deep documentation lives in [architecture/](architecture/):
[internals.md](architecture/internals.md) for maintainers (evaluation order,
the emit-gate deletion mechanics, lazy seeding, engine facts the code
depends on) and [integration.md](architecture/integration.md) for consumers
(the full function and event contract, the harness handoff, deployment
notes, what not to do).
