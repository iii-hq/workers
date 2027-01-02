# computer — integration

For calling the worker from an agent, a sibling worker, or the console.

## Functions

Every session-scoped call takes the `session_id` that `sessions::start`
returned; `sessions::list` and `displays` are the two that do not.

| Function | In | Out |
|---|---|---|
| `computer::sessions::start` | `image?`, `endpoint?`, `os?`, `monitor?`, `native?` (this machine despite configured defaults) | `session_id`, `endpoint`, `os`, `screen`, `resizable`, `semantic` |
| `computer::sessions::list` | — | `sessions[]` with endpoint, os, screen, `resizable`, timestamps, screencast state, `semantic`, `computer` (its id in the journal), `name?`, `hold?` (a person has the wheel), `run?` (the last `computer::run`); `now_ms` |
| `computer::sessions::rename` | `session_id`, `name` (empty takes it away) | `ok`, `name?` |
| `computer::sessions::hold` | `session_id`, `seconds` (0-60; 0 gives it back), `holder` (a word only the holder knows; never told), `renew?` (only go on with a hold that is still theirs) | `hold?` (`since_ms`, `until_ms`, `yours`) |
| `computer::resize` | `session_id`, `width?` and `height?` (the view it is shown in; neither: its own size), `holder` | `width`, `height`, `resized` |
| `computer::sessions::stop` | `session_id` | `ok`, `was_running` (idempotent) |
| `computer::displays` | — | local `displays[]`; empty off a desktop host |
| `computer::screenshot` | `session_id` | image + text content blocks, `details.width/height/mime` |
| `computer::observe` | `session_id`, `include_image?` (true), `include_a11y?` (false), `app_pid?`/`app_name?`/`root_ref?`, `max_nodes?` (≤256), `max_depth?` (≤12) | image (optional) + text content; with `include_a11y`, the tree as `[ref=…]` lines |
| `computer::find` | `session_id`, `selector`, `app_pid?`/`app_name?`/`root_ref?`, `max_nodes?`, `max_depth?`, `timeout_ms?` (≤30000) | `tree`, `matches`, `truncated`, `waited_ms` |
| `computer::act` | `session_id`, `action`, coordinates / `text` / `keys` / `scroll_px`, or `ref`; `seen_frame?` with what a person did on a live picture, `holder?` from whoever has the wheel | `ok`, `detail` |
| `computer::run` | `session_id`, `goal`, `app_name?`/`app_pid?` (one required), `inputs?`, `max_steps?` (≤60), `timeout_ms?` (≤240000), `background?`, `answers?` (the run that asked: its goal, its app and what it had stay; only `inputs` go with it) | `status`, `reason?`, `steps[]`, `needs_text?`, `tree`, `judge_requests`, `elapsed_ms` |
| `computer::run::status` | `session_id` | `run?`: goal, app, stage (`running` \| `asking` \| `ended`), what it asks for, how it ended; long texts cut |
| `computer::run::stop` | `session_id`, `run?` (that run only) | `ok`, `was_running` |
| `computer::journal::list` | `computer?`, `session_id?`, `since?`, `until?`, `before?` or `after?` (the page before, or after, that act), `limit?` (≤500) | `acts[]` (newest first), `computers[]`, `more`, `keeps`, `now_ms` |
| `computer::journal::picture` | `id`, `offset?`, `length?` | `data` (base64), `size`, `mime`; `not_found` once no longer kept |
| `computer::journal::keep` | `enabled?`, `picture_days?` | what is kept: `enabled`, `days`, `picture_days`, `picture_mb` |
| `computer::look` | `session_id`, `max_age_ms?` | `picture?` (its bytes come from `journal::picture`) |

`act` actions: `click` (`left_click`), `right_click`, `double_click`, `move`,
`drag` (`to_x`/`to_y`), `scroll` (`scroll_x`/`scroll_y`), `type` (`text`),
`press` / `hotkey` (`keys`, e.g. `["cmd","c"]`).

For the person who has the wheel, `move` with `pointer_px: [x, y]` pushes the
pointer as a trackpad does, and a click with `at_pointer: true` is made where it
is: see internals.md "The picture as a trackpad".

**Coordinates are the screenshot's pixels**, top-left origin. That is the whole
contract: screenshot, read a position off the image, act on it. After anything
that changes the screen, screenshot again before acting — a stale coordinate is
a click somewhere else.

**By ref** (native sessions): `invoke`, `set_value` (`text`),
`toggle`, `select`, on a ref from `observe` (with `include_a11y`) or `find`.
Refusals come back as errors with a stable code — `invalid_input`,
`invalid_selector`, `stale_ref`, `not_supported`, `busy`,
`permission_denied`, `unsupported_session`, `backend_error`, `screen_changed` —
none of which
had any effect; `effect_unknown` means the action may or may not have
happened. With `include_image=true`, `observe` still returns the image when the
tree cannot be read right now (`unsupported_session`, `permission_denied`,
`backend_error`, `busy`), with an appended `a11y tree unavailable: <code>: …`
line; a wrong request (`invalid_input`, `stale_ref`) is an error either way,
except that an empty foreground (no `app_*`/`root_ref` and no app in front)
also degrades to that line.
Every tree starts with the untrusted-content marker and an
`app "<name>" pid <n>` line. `find` with `timeout_ms` also waits for an
`app_name` that is not running yet, or for any app to reach the foreground.
All native sessions share one desktop: a coordinate or keyboard action on any
of them kills the refs of all of them. On Windows
`invoke` falls through Invoke → Toggle → Select → ExpandCollapse.
`sessions::start` and `sessions::list` report `semantic: { supported,
reason? }` per session.
They also report `coordinates: { supported, reason? }`: false only on a native
Linux session on Wayland, where every screenshot and coordinate action
(including `type`, `press`, `hotkey` and the console screencast) is refused
with `unsupported_session`. On a native Linux session `semantic.reason` can be
set while `supported` is true: a warning that accessibility is off. There
`semantic.supported` is false when the AT-SPI bus is missing or did not answer
within 1.5 s; every `sessions::list` asks the bus again, so tell the user and
re-check with it. Remote and sandbox sessions no longer return a tree:
`observe` with `include_a11y` appends
`a11y tree unavailable: unsupported_session` (or fails with that code when
`include_image` is false).

`computer::screencast::start` / `stop`, `computer::frame` and `computer::look`
are plumbing of the console and the iii app (flagged internal, denied in
`iii-permissions.yaml`). Agents use `screenshot`. `sessions::hold`, `resize`,
`journal::picture` and `journal::keep` are for people and denied to agents too:
from a conversation the worker refuses them itself (`invalid_input`).

**While a person has the wheel** (`hold` in `sessions::list`), everybody else's
`act`, `run`, `screenshot`, `observe` and `find` and, from a conversation,
`sessions::stop`, `sessions::rename`, `frame` and `look` fail with `busy: a
person has the wheel of this computer`, on every session of that desktop. Wait
until `hold` is gone, then read the screen again: they may have changed it. Only
an `act` with their `holder`, outside a conversation, passes. A call that an
agent's observer makes counts as its conversation's. Any caller without one
counts as a person: the engine tells no app from a script.

**A run that asks a person** (`run.stage: "asking"`) waits for them: another
`run` on that session fails with `busy`, and `answers` takes `inputs` only, from a
person or the conversation the run works for. `run::stop` from a conversation
ends its own runs only, and `sessions::stop` closes no computer on which a run
of somebody else's works or waits (`busy`).

**After the screen changed its size**, an agent's coordinates from an older
screenshot fail with `screen_changed`: take a new one. A sandbox that a person
drove from a phone has its own size again before `hold` is gone when they give
it back, so the pixels an agent knew still fit. When the hold runs out, as with a
phone that vanished, the size comes back right after; one that doesn't come back
is tried again until it does.

## Observable functions

Each is private (only this worker calls it) and its handler returns the
event: observers observe that event. A function nobody observes is never
called.

| Function | Called when | Event |
|---|---|---|
| `computer::on-session-started` | A session connected and probed | `session_id`, `endpoint`, `os`, `screen`, `timestamp` |
| `computer::on-session-stopped` | A session ended | `session_id`, `reason` (`stopped` \| `idle`), `timestamp` |
| `computer::on-activity` | A `computer::act` call reached a session, or a `computer::run` started on it | `session_id`, `function`, `conversation` (absent when none made the call), `timestamp` |
| `computer::on-acted` | An action was made, by `act` or by a step of a run: once as it lands, once the screen settled (same `id`) | an act of `journal::list`; typed text only as `characters` |
| `computer::on-session-changed` | What `sessions::list` tells of a session changed | `session_id`, `what` (`hold` \| `run` \| `name` \| `screen`), `timestamp` |
| `computer::on-pointer` | A person who uses the live picture as a trackpad moved the pointer; an agent's observer is refused (`NOT_FOR_AGENTS`) | `session_id`, `x`, `y`, `width`, `height`, `moves` (the greater one is the newer place), `timestamp` |

`computer::act`, `computer::run` and `computer::run::status` cannot be observed
(`NOT_OBSERVABLE`): what they are called with can be a password. Observe
`computer::on-acted`. Nor can `computer::frame`, `computer::look` and
`computer::journal::picture`: they answer with somebody's screen. The same goes
for `computer::snapshots::*`, with which a console page fetches a person's own
pictures of their windows. They refuse conversations, observers and workers that
call for others. `computer::on-snapshot`, which tells the page that there is a
new one, refuses conversations.

None takes args; select a session with a filter on `input.session_id`
(`{ "input.session_id": { "$eq": "c1" } }`). Observe them instead of polling
`sessions::list`.

| Function | Called when | Event |
|---|---|---|
| `computer::on-frame-changed` | The stored newest frame of a session changed: `change` is `updated` (new frame) or `cleared` (screencast/session stopped, capture failed) | `session_id`, `epoch`, `frame_seq`, `change`, `width`, `height`, `mime?`, `bytes?`, `timestamp` |
| `computer::on-frame-event` | The same, only for new frames | `session_id`, `epoch`, `frame_seq`, `frame` (base64), `mime`, `width`, `height`, `timestamp` |

Args `{ "session_id": "..." }` are required by both; unknown keys are rejected
(`INVALID_ARGS`), and so is a session that is not open (`UNKNOWN_SESSION`). At
most 64 observers, of both together, 16 of them agents' (`OBSERVER_LIMIT`).
An agent's observer of `on-frame-event` is refused (`NOT_FOR_AGENTS`): it would
see the screen while a person drives.
The worker delivers each change itself, to the observers of its session whose
filters match, and their target receives the event as is, without iii's
envelope. `on-frame-changed` carries no image: read it with `computer::frame`
(`since_frame` = the `frame_seq` you already have). The picture of
`on-frame-event` is added as the delivery goes out, so it is the newest one
then. Order by `(epoch, frame_seq)`. Delivery is latest-state only:
while a call through an observer is in flight, newer notifications replace the
pending one, so a slow consumer sees fewer notifications, never a backlog. One
that failed or wasn't answered within 5 s goes again, or the newer one, after
0.5 s and then twice as long each time, up to 8 s: the same one 6 times at most,
and no more once it was answered, up to 30 s late. An agent's observer gets it
once.
Nothing is stored or replayed: observe first, then read `computer::frame` for
the current frame, and read again after a reconnect.

## The guardrail split (read this before wiring an agent)

`computer::act` has **no** confirm step, denylist, or read-only mode. That is
deliberate, and it is the same split the browser worker uses: device-level
limits live in the worker, action-level policy lives above it.

| Layer | Lives in | Examples |
|---|---|---|
| Device limits | this worker | permission preflight, `max_sessions`, capture downscale, command timeouts |
| Action policy | engine + harness | dispatch policy (`options.functions`), the approval gate on `computer::act` and `computer::run`, permission profiles |

`computer::run` asks the judge named by `judge_provider` in this worker's
configuration, else the calling session's (`iii.judge.provider` baggage), else
the hub's default; a desktop tree is large, so pin a judge that holds one.

A raw `act` does what it is told, on a real machine. `computer::run` acts
in-process, so approving one run approves every accessibility action it
takes; there is no per-step gate. Anything that should ask a
human first belongs in an approval-gate `harness::hook::on-pre-call` observer or a dispatch
allow-list, where the human-facing surface (the console renders every capture
inline) already is.

## What not to do

- Do not use this worker to open a URL. That is the
  [browser](https://github.com/iii-hq/workers/tree/main/browser) worker, which
  gives you a DOM instead of pixels.
- Do not use it to run commands or move files. That is `shell` for a native
  session, `sandbox::exec` / `sandbox::fs` inside a sandboxed desktop, and the
  guest executor for a remote one — `shell` runs on the worker's host, which
  is not the guest. This worker sees the screen and drives the cursor, nothing
  else.
- Do not screenshot after every action. Captures are large and land in the
  transcript; `act` returns a `detail` line that says what happened.
- Do not hold a session open across unrelated work. The cap is small by design;
  stop it and start another.
