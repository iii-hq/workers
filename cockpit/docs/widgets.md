# The widgets that agents write

Small screens that an agent writes in a conversation and the iii app draws
there: how far a job got, numbers to compare, a choice to play with, a button.
A widget is one TSX file. It reads and observes by itself, and what changes
something waits for the person's finger and has the permissions of the
conversation, never more.

The [`cockpit`](../README.md) worker checks and compiles the file, keeps it, gives it
to the iii app, and makes the calls of its script. Nothing else that the script asks
for leaves the app.

## Table of contents

- [Install](#install)
- [Quickstart](#quickstart)
- [What a widget may do](#what-a-widget-may-do)
- [Keeping one up to date](#keeping-one-up-to-date)
- [In the Context](#in-the-context)
- [For who writes a worker](#for-who-writes-a-worker)
- [Functions](#functions)
- [Events](#events)
- [Limits](#limits)
- [Configuration](#configuration)
- [Permissions and safety](#permissions-and-safety)
- [The wire contract](#the-wire-contract)
- [Development](#development)

## Install

```bash
iii call compose::add worker=cockpit
iii call configuration::set --json '{"id":"default-cockpit","value":{"widgets":"on"}}'
```

They are off until somebody turns them on, here or in the iii app's Settings: until
then none of the functions below is there. The id is `<namespace>-cockpit` under
Compose, and `cockpit` when the worker runs alone.

It needs `harness` and `session-manager`, which don't come with it: the rules of a
conversation are the harness's to say. While they are away a widget is still drawn,
and each of its calls is refused with `gate_away`.

The harness must be the one that came out with this worker, or newer. An older one
lets an agent have a queue call `cockpit::widgets::*` for it, and the call arrives as
if it were the person's. Beside it, and until a harness has been there, whatever
names no conversation is refused: `harness_outdated` says to update it, `offline`
that there is none.

## Quickstart

Ask an agent of the engine: "show me the move of the photos in a widget, with a
button to pause it". It reads `cockpit::widgets::guide`, writes the file and sends
it:

```bash
iii call cockpit::widgets::write --json '{
  "session_id": "s_1a2b",
  "title": "Your photos on their way",
  "text": "Photos moving to Storage, 1,240 of 4,900",
  "calls": ["photos::progress", "photos::pause"],
  "observes": ["photos::on-progress"],
  "source": "import { Text, useCall } from …"
}'
# { "widget_id": "w_ad793fb6ec81457b", "version": 1, "title": "…", "can": [ … ] }
```

A mistake is answered with its place and what to do, and nothing is written:

```text
wont_compile: nothing was written: put one thing right and send the file again.
27:8 Slidr is not defined.
    | <Slidr min={1} max={100} step={1} value={seats()} onChange={setSeats} />
    Did you mean Slider?
```

The guide's three examples are in `crates/widget-compiler/native-ui/examples/`, and
so are those that it has for who asks: a page (`of: ["page"]`), and the three of the
Context (`of: ["context"]`), with the work of one of them in bash and in Python.

## What a widget may do

| | |
|---|---|
| Read | Any function of its `calls` that [only reads](#for-who-writes-a-worker), without a touch: 8 at once, then one a second |
| Observe | The event functions of its `observes` that [only tell](#for-who-writes-a-worker), while somebody looks at it. It hears what this conversation may, and nothing of what another one was answered |
| Change something | A function of its `calls`, within 5 seconds of a touch of the person on the widget |
| Never | `session`, `harness`, `approval`, `secrets`, `configuration`, `compose`, `widgets`, `widget`, what changes the engine, and functions that call others (`fp::pipe`, `queue::enqueue`, `code-runner::run`). No network, clipboard, microphone, files or other conversation |

Each call is judged by the harness as the agent's own would be, with the lists,
the approval gate and the hooks of the conversation. What the agent would be
asked about, the person is asked about, in a question that the app draws. In a
conversation with every permission a touch runs at once. Nobody is asked about
observing: where the agent would be, the widget is refused.

In a conversation of another harness (Claude Code, for example) and in a side
chat, a widget may only be a drawing: `cockpit::widgets::write` refuses `calls` and
`observes` there with `not_here`, so that nobody gets a button that does nothing.

A widget lives as long as its conversation. One that the person keeps somewhere,
on their Dashboard for example, stays; its calls are refused with
`no_conversation` from then on.

## Keeping one up to date

A widget may be written once and then told what is new, by the agent or by the script
of the work that it shows:

```bash
iii call cockpit::widgets::push widget_id=w_ad793fb6ec81457b session_id=s_1a2b \
  --no-follow --json '{"state":"running","line":"Built","progress":{"done":3,"all":8}}'
```

| | |
|---|---|
| `data` | Any JSON up to 32 KiB, for the script of the widget: `useData()` gives it, and it is replaced whole |
| `line` | Up to 120 characters of plain text, 4 KiB at most, for where the widget is one line |
| `progress` | `{ done, all }`, in whole numbers, `all` from 1 |
| `state` | `running`, `done` or `failed`, of what goes on and ends. `done` and `failed` have the time at which they were said |
| `within_s` | While it is running: how many seconds may pass until the next push. From 10 to 3600, 120 unless said, and it stays for as long as it runs. Past it the app says since when there is no news |

What a push leaves out stays as it was, and `null` takes it away. The app says the last
four by itself, around the widget and also where it isn't drawn, so a script that was
killed doesn't look as if it still ran. A push starts no turn and is no message.

- **One state**: with one of those in the call, which is answered when it is on the disk,
  `{ at_ms }`. 20 a second for a widget, and one more is refused (`too_often`). Keep the
  `--no-follow` in a script: without it `iii call` connects the script's own `stdin`, and a
  `while read` loop ends after one round.
- **Many, in one call**: with none of them it reads `stdin` until it ends, one state as JSON
  in each line. A wrong line is refused alone. The answer, which `iii call` prints with
  `--print-result`, is `{ taken, refused, first_refused?: { line, code, message } }`. With a
  state in the call, that one counts and `stdin` isn't read.

Both options of `iii call` are there since iii 0.27. `cockpit::widgets::write` answers
with the two commands, ids and all, when the file uses `useData`.

What comes by `stdin` is on the disk 5 seconds later at most, and at once where it says
`done` or `failed`. It is read at 4 MiB a second for a widget, and a line costs 100 bytes
more than it has: some 25,000 short ones. Who writes faster waits for it, so a script whose
work mustn't wait keeps the last state and writes that, as the two of the guide do. That
the input ends says nothing of the work: what was pushed last stands. The call ends with
`offline` when the widgets are turned off, and when its `stdin` breaks off: every whole
line before that counts, and a last one without its line feed only where the input ends by
itself. One that is open when the engine starts again never ends: give it a
`--timeout-ms`, and begin another when it is over.

**It goes by the permission of `cockpit::widgets::write`**: refused where that is refused,
and otherwise run, for the widget is there by a yes to it. A rule that names
`cockpit::widgets::push` counts for itself. That is said by `harness` and `approval-gate`,
newer than 1.29.7 and 1.3.3; with an older gate each push of an agent of iii is asked
about in `manual`. Nobody pushes to the widget of another conversation (`not_yours`).

What the person sets in a widget is kept too, when its script has it in `useKept`: by the
app, on that device alone. Nothing of it comes here or to an agent.

## In the Context

A widget with `context` in its `places` is in the pane beside its conversation, and in no
other one. So is one that the person put there.

- What the person chose counts for as long as the widget is there: what they took out
  stays out, whatever is pushed or written.
- Eight at most. The agent's ninth takes the place of its own oldest, and the person's
  ninth too, or that of their own oldest when all are theirs. What they put there makes
  way for nothing of an agent's.
- What made way loses `context` from its `places` and is in the conversation. A new version
  that leaves `places` out doesn't bring it back; one that says `context` again goes by the
  eight, as a new one.
- Whoever writes one that isn't there reads why, in the `warnings` of
  `cockpit::widgets::write` and in `out_of_context` of `cockpit::widgets::read`.

## For who writes a worker

A function that never changes anything may say so:

```rust
RegisterFunction::new_async(progress).metadata(json!({ "read_only": true }))
```

A widget then calls it without a touch, and `cockpit::widgets::write` tells the
person that it reads. Say it only of what has no effect at all, whatever it is given:
a query that takes any SQL has one, and so has a list that marks what it lists as
read. The functions of iii's own workers that only read are in
`crates/read-functions`, and everything else needs the finger.

You answer for that word. It does away with the touch, and so with the turn: a
widget calls the function while it is on the screen, up to once a second and for
hours, with no agent at work. It has to have no effect however often it is called.

A read that asks a service outside at each call, one that counts its calls or
charges for them, says that too, unless it keeps its answers for a while itself:

```rust
RegisterFunction::new_async(where_is)
    .metadata(json!({ "read_only": true, "spends_quota": true }))
```

Without a touch a widget then makes the same read once as it opens and once a minute
from there, and the widgets of a conversation have 30 of them in five minutes, all
together. The finger isn't held back. Of iii's own, these are most of `github::*`,
`storage::listObjects`, `storage::findObjects` and `storage::headObject`. Those of
`storage` don't say where a bucket is, so one on this computer is held back like one
in a cloud.

A read that does more when it is asked to names what it is asked with:

```rust
RegisterFunction::new_async(pending)
    .metadata(json!({ "read_only": true, "more_with": ["fresh"] }))
```

Given that, it needs the finger as well: a widget would ask for it anew once a
second, and what that takes (calls that GitHub counts, a model that is paid for) is
the person's. It is found wherever it stands in what the function is given, however
it is written, with any value but `false` and `null`.

An event function says `"tells_only": true` when observing it does nothing but
hear of its calls:

```rust
RegisterFunction::new(|event: Moved| Ok::<_, Error>(event))
    .metadata(json!({ "tells_only": true }))
    .private()
```

Don't say it when observing makes something (`http::on-request` makes a route,
`queue::on-message` takes a place in a queue, `database::on-row-changed` puts a
trigger on a table) or when an event waits for what its observers answer. A widget
that observes one that nobody says this of is refused as it is written. Those of
iii's own workers that only tell are in the same table. `more_with` counts here too:
with one of its names in `args`, the function isn't observed.

## Functions

Of agents:

| Function | Request | Response |
|---|---|---|
| `cockpit::widgets::guide` | `{ of?: string[] }` | `{ text }`: how a widget is written, with three examples, or the props and types of the names in `of` (`components`, `icons` and `common` list; `page` is how a page is written, with an example, and `context` one that is kept up to date beside the conversation, with three). A name that the SDK doesn't have is said beside the others |
| `cockpit::widgets::write` | `{ source, title, text, calls?, observes?, places?, widget_id?, version?, session_id? }` | `{ widget_id, session_id, version, title, places, can, push?, warnings? }`. `push` has the commands for a script, `{ one, many }`, where the file uses `useData`. With `widget_id` and the `version` that was read it writes the next version; what is left out stays as it was |
| `cockpit::widgets::read` | `{ widget_id, version?, session_id? }` | The widget with its `source`, the version that is (`of_version`), `trouble`: what went wrong on the person's screen, `pushed`, `now_ms`, this worker's clock, and `out_of_context` |
| `cockpit::widgets::push` | `{ widget_id, data?, line?, progress?, state?, within_s?, session_id? }`, or `stdin` | `{ at_ms }`, or `{ taken, refused, first_refused? }`: see [above](#keeping-one-up-to-date) |
| `cockpit::widgets::list` | `{ session_id? }` | `{ widgets, now_ms }`, newest first, without sources and without the `data` of what was pushed. An agent gets those of its conversation. Without a `session_id` it is for the iii app alone, and has `{ widget_id, session_id }` of every widget that there is: a script, another worker and an agent of no known conversation are refused |
| `cockpit::widgets::remove` | `{ widget_id, session_id? }` | `{ removed }` |

`session_id` is only for an agent that runs outside iii: `printenv
III_SESSION_ID`. The harness's own agents leave it out. `text` is what is read
where a widget can't be drawn: by a screen reader, by an older app, in a
notification.

`places` says where it was made to be drawn: `message` unless said, `context`,
`dashboard`, `page`. An answer has `message` beside a `context` without `page`, also
where its agent didn't write it: an app from before the Context draws nothing else. So
has one for `dashboard` alone that isn't there: only the person puts a widget on the
Dashboard, where it is a page, and `warnings` tells the agent so. Once it is there the
answers say `dashboard` and no more, and the message that it had stays: an app goes by
what the writing answered, and not by the list.

A page opens beside its conversation, as large as the person makes it, and has a card
there: a small picture of itself with `Open`. Its blocks have a `testTag` each, by which
they are spoken of; `warnings` says so when none has one. The person points at one, to
ask for a change or about it, and their message quotes it:
`> [what it says](iii://widget/<widget_id>#<testTag>)`, or without `#<testTag>` for the
whole page.

`can` says each function of the widget's lists, for the person: `{ function_id,
does: "reads" | "changes" | "observes", title?, here, new? }`. `here: false`: no
worker of this engine has it now. `new` is [the Dashboard's](#on-the-dashboard).

Codes: `wont_compile`, `changed_meanwhile` (somebody wrote it since: read it
again), `not_yours`, `not_found`, `not_here`, `too_big`, `bad_request`,
`offline`, `harness_outdated`, `too_often`, `disk`.

The iii app's are in [the wire contract](#the-wire-contract).

## Events

`cockpit::widgets::on-change` is called each time a widget is written or removed,
with `{ widget_id, session_id, version, removed?, context? }`. Filter on
`input.widget_id` or `input.session_id`. It says nothing of what is in the widget: open
it again. With `context: true` it is the same widget, in the Context or out of it: read
the list again and leave the widget as it is.

`cockpit::widgets::on-push` is called once a second at most for a widget that something
is pushed to, with `{ widget_id, session_id, pushed, now_ms }`: the last of all, without
its `data`. It is for the apps, and an observer of the harness's is refused. A program of
the person's own may observe it too, and hears of the widgets of every conversation.

An app that draws widgets observes `on-change` for as long as it is connected, with args
`{ draws, pages?, context? }`: the catalogue it draws, whether it opens pages, and
whether it has widgets in the Context, drawn or in words. When the only
ones connected are of before the widget's catalogue, the `warnings` of
`cockpit::widgets::write` tell the agent that the person reads its `text`, and when
none of them opens pages, that the person sees the page it wrote as a card, which
takes no touch; and when none has a Context, that what was written for it is in the
conversation. With none connected they say nothing: the widget is drawn when an
app opens.

## Limits

| | |
|---|---|
| A source | 64 KiB, nesting 400 deep, 5 s and 1 GiB for the compiler |
| `title`, `text` | 60 and 400 characters |
| `calls`, `observes` | 24 and 8 |
| Widgets of a conversation | 40: one more is refused. 8 in its Context |
| What is pushed | `data` 32 KiB, `line` 120 characters. 20 calls a second for a widget; by `stdin` 128 KiB for a line and 4 MiB a second |
| Widgets of one conversation together | 8 MB on the disk. Past it, a widget may still be written smaller than it is: its older versions go to make room |
| All widgets together | 512 MB on the disk. Past it, the ones that nobody keeps and nobody looked at for 7 days go, the oldest first; when that isn't enough, one more is refused and none goes |
| Versions of a widget | The last 3 |
| A widget nobody writes or opens | 90 days, unless it is on the Dashboard |
| Calls | Reads: 8, then one a second. Changes: 8 for one touch. 8 without an answer at once |
| Reads that [spend a quota](#for-who-writes-a-worker) | Without a touch: each one once as the widget opens, and the same again after 60 s. 30 in 5 minutes for a conversation |
| Events | 8 observers for a place, 500 in all, 20 a second for each, 64 KiB each |

## Configuration

The setting `widgets` of the worker, which is `off` at first: see its
[README](../README.md#configuration). The widgets are in `./data/widgets` of the engine's project, or in
`--data-dir`.

```text
w_ad793fb6ec81457b/
  widget.json      title, lists, conversation, versions, what the person saw on the Dashboard
  1.tsx            what the agent wrote
  1.js             the same, compiled
  pushed.json      the last of all that was pushed to it
sdk/<hash>.js      the SDK each version was written with, once for all
left.json          the widgets that are gone, and whose views are still on the Dashboard
```

## Permissions and safety

Agents may write, push to, read, list and remove the widgets of their own conversation.
What the app calls (`cockpit::widgets::open`, `context`, `kept`, `report`, `widget::*`) is
refused to them, and `code-runner` and `fp` don't reach `widget::*` for them either.

Which conversation calls is the harness's word: its mark on the call, or else the
turn behind it (`iii.session.id` in the baggage). An agent outside iii says it in
`session_id`, and in a conversation with limits the harness compares that before
its shell runs `iii call widgets::*`. In one without limits, the agent's own rules
are all that holds its shell: what it calls there reaches the engine as the
person's own programs do.

The source comes from an agent, which may have read a stranger's page. What
holds its script, from the outside in:

1. **The app's host.** The script runs in a VM without network, files or
   DOM, and the host lets it reach `widget::call` and `widget::feed` and
   nothing more. The widget, its version, the touch and the person's yes are
   filled in by the host; what the script says of them is thrown away.
2. **The broker, here.** Is the function in the widget's list, is it one that no
   widget calls, is it the version that is there now, did a finger ask for a
   change, isn't it too often.
3. **The harness.** The rules of the conversation, asked for each call as it
   runs, never copied. When the harness or the gate doesn't answer, nothing runs.
   It also observes in the widget's place (`harness::outside::feed`), by the rules
   of the agent's own `harness::observe`: every call an agent makes, in any
   conversation, comes from the harness, and only there is it known whose each was.
   While events come it asks the rules again: before the next one goes out when the
   harness heard that they changed, and at the latest after 3 seconds. Nothing runs
   in a conversation that is archived, not even a read, and it hears nothing more
   from then on in the same way. The one exception is a page that the person keeps
   [on the Dashboard](#on-the-dashboard): there it reads and observes, and changes
   nothing.

**The compiler is no wall.** It reads the names in the source and says what is wrong,
for the author. A name put together as the widget runs, it can't read; the broker
can. `tests/widgets/whole.rs` runs a widget that found a way past the SDK and tries
fourteen roads out.

**What the touch is worth.** The app says it, as it says everything the person
does: whoever has the engine's address and may connect to it already calls any
function. The touch holds the script, which can't make one, and not a hostile
app.

**The yes is the person's.** When the harness wants one, this worker gets the
name of a question and no more. The app reads the question from the harness,
shows it, and answers the harness. An answer is good for that very call, once,
for five minutes, and this worker can't give it.

**Whose widget it is** is the harness's word for its own agents. An agent of another
harness says its `session_id` itself, as it does to `canvas`: it calls `iii call
cockpit::widgets::write` from its shell, as a command of its own, which its rules
judge as the call that it is. There a widget only draws, so what the word is worth is
a drawing. Inside another call (`queue::enqueue`, `fp::pipe`, `code-runner`) no agent
calls `cockpit::widgets::*`.

A trace says who called: the conversation, and `widget:<widget_id>@<version>`.

The compiler runs in a process of its own with an empty environment, 1 GiB of
memory and 5 seconds. A source that nests without end takes that process with
it, and gets words back.

## The wire contract

For a host: the iii app on each platform. The worker's side is as it is built.
`tests/widgets/support/app.rs` with `rules.mjs` of the compiler's tests is a small
host that follows it, against the real functions; what only a screen can show (a
finger, a link, a card, two VMs) is for the tests of each host.

### Opening one

`cockpit::widgets::open { widget_id, place? }` answers what follows. `place` is
`"chat"` unless said, or [`"dashboard"`](#on-the-dashboard).

```jsonc
{
  "widget_id": "w_ad793fb6ec81457b",
  "version": 3,
  "session_id": "s_1a2b",
  "title": "Your photos on their way",
  "text": "Photos moving to Storage, 1,240 of 4,900",
  "calls": ["photos::progress", "photos::pause"],
  "observes": ["photos::on-progress"],
  "places": ["message"],
  "written_ms": 1798667994324,
  "kept": false,
  "pass": "wp_…",
  "bundle": { "path": "widget/<sha256>.js", "hash": "<sha256>", "size": 102400 },
  "catalog": 10,
  "can": [{ "function_id": "photos::pause", "does": "changes", "title": "Pause the move", "here": true }]
}
```

- `widget::native-ui { path }` gives `{ content, hash, size }`. Keep scripts by
  their hash, as those of the workers. The SDK is in the script: about 96 KB of
  it, the same in each.
- `catalog` is what the pieces that the widget uses need, 10 or more, and not
  what this worker's SDK has: the compiler reads it from the source, and it stays
  with the version. The script says the same in its `ready`. Higher than the
  app's: draw `text`, and say that a newer app shows the widget.
- In a conversation, mount the message `main` where `cockpit::widgets::write` was
  called, as a worker's own message is (catalogue 10): the root is a `Message`, with
  the widget's `text`. It is about one call that says nothing: `params: { calls: [{
  "fn": "widget::call", "input": {}, "output": null, "state": "done" }] }`.
- One with `page` in its places is a card in the conversation: the same message,
  under it a foot of the app's (its title, whether it is live, `Open`). The card
  takes no touch but the one that opens the page, wherever it is.
- The Context mounts the page `root` with `{ place: "context", width }`, in dp. A
  page mounts the same `root` with `{ place: "page" }` and no `width`, which `root`
  reads only once: without it the widget goes by the width in `env`, which follows
  the pane. Send `env` with the page's own width, not the window's.
- The app scrolls a page and gives it its ground and a margin. What the app says
  of it (a question, why it stopped) stands under it, and what the person may do
  with it over it, both always in sight and never in the page.
- A `Band` and a `Places` have the colour that a worker named as the widget's id
  would have: the same in the conversation, in the page and in each version. Never
  that of a place in the app, which is another one after a restart. A `Band` that
  stands on the page itself has the corners of a `Card`.
- The app draws the title, the frame with a margin of its own, and the menu
  ("What it can do", from `can`). A widget draws none of them.
- `not_found`: it was removed, or its conversation was deleted. Draw the `text`
  of the message.

`widget::native-ui` has `"native_ui": { "v": 1, "catalog": …, "bundles": "many" }`
in its metadata and lists no screen: it isn't a worker with an app of its own.
Its `catalog` is the least that any widget needs. Of each one it is
`cockpit::widgets::open` that says.

### A call

The script calls `widget::call { fn, payload }`. The host sends:

```jsonc
{ "pass": "wp_…", "fn": "photos::pause", "payload": {}, "tap": "t-81", "yes": "oa_…" }
```

- `pass` from `cockpit::widgets::open`, always.
- `tap`, only when the script called within **5 s** of a touch on this widget: a
  press, a choice, a switch, a slider let go, a field sent. Not a scroll, not the
  widget appearing, not a timer. One name for each touch, that no other has.
- `yes`, only when the same call is sent again after the person allowed it.

The answer goes to the script as it is, but for `asks` and `pass_gone`, which are
the host's to deal with:

| `outcome` | | |
|---|---|---|
| `done` | `value` | It ran |
| `failed` | `code`, `message` | It ran, and failed by itself. `no_answer`: it was sent and nobody knows what came of it |
| `refused` | `code`, `message`, `retry_ms` with `too_soon` | Nothing ran |
| `asks` | `ask_id`, `expires_ms` | The person has to allow this call |

What the host does for each `code` of a refusal, of a call or of
[what is observed](#what-is-observed):

| `code` | |
|---|---|
| `pass_gone` | This worker knows the pass no more: nobody used it for 12 hours, a thousand newer ones came, or this worker started again. Open the widget again, once, and send the call again, or observe again, with the new pass. The same `version`: the script stays as it is |
| `old_version` | Open the widget again and draw the new version |
| `needs_a_tap` | For the script. It means a mistake of the widget |
| `not_listed`, `not_allowed` | For the script |
| `too_often`, `still_running` | For the script. A button waits by itself, see below |
| `too_soon` | For the script: `retry_ms` says when it may ask again. Don't open the widget again for it. Over a minute, the app says so too, see below |
| `gate_away` | "This engine can't check what a widget may do now". Open the widget again when the harness or session-manager is back, and observe again what ended so |
| `archived`, `no_conversation` | "Its conversation is archived" and "is gone" |
| `not_kept` | On the Dashboard: the person took it off. Close it |
| `not_seen` | On the Dashboard: the function is new there, and waits for the person |
| `no_turn`, `another_harness`, `side_chat` | The conversation has no rules for a widget's calls |
| `yes_gone` | The question is too old, or was for something else. Ask again at the next touch |

`message` is written for the agent and the log. Show words of the app's own, in
the person's language, for the codes that the app shows.

**A question.** For `asks`, read the question from the harness and not from the
answer: `harness::outside::asked { ask_id }` → `{ waiting, by, card, expires_ms
}`. Check that `by` is `widget:<widget_id>@<version>` of this widget. `card` is
the permission object of a card in a conversation, and it is drawn with the same
component, outside the widget's frame, with the widget's title. Then
`harness::outside::answer { ask_id, allow }`, and:

- allowed: send the same call again with the same `pass`, `tap` and `payload`,
  and `yes: ask_id`. How long the person took doesn't matter.
- refused: answer the script with `{ outcome: "refused", code: "said_no",
  message: "The person said no." }`. Nothing is sent here.
- One question at a time for a widget. The rest get `still_running`.

**A touch that waits.** While a call has no answer, the app draws the control
that made it as busy and doesn't take a second touch on it; the rest of the
widget answers to touches. A call doesn't wait for a tool that runs in the
conversation. The person may give up: the script gets `{ outcome: "failed",
code: "no_answer" }` and what was sent may still run. By itself a call ends that
way after 120 s, so the host waits a little longer, 130 s, before it says so.

**What is from before.** While a read is held back, a widget goes on showing the
last answer to it. When such a read, one that was answered before in this run of
the script, gets `too_soon` with a `retry_ms` over 60,000, say under the widget
since when what it shows is: "Some of this is from 14:02", the time of that
answer. The line goes with the next answer to the same `fn` and `payload`. It goes
too when 10 s have passed since `retry_ms` was over and the script hasn't asked
again (`useCall` does so at once): it shows that no more. It is the app that says
it, for a script may forget to. On the Dashboard, where the page's conversation is
archived or its version can do more than the person saw, one line says both: "Its
conversation is archived, so its buttons are off. Some of this is from 14:02".

**The same touch twice.** An app that lost the answer sends the same call again
with the same `tap`: it runs once, and both get the same answer.

### What is observed

The script observes `widget::feed` with `args: { fn, args?, filters? }`. The host
puts `pass` in `args` and nothing else, and observes it on the engine with
`capture: ["output"]`. Each event is `{ event }`, which goes to the script as it
is. Refusals are the codes above, with `too_often` for a ninth observer. A refusal
may also come later, to an observer that was taken: it ends in `error` with
`not_allowed` when the rules were made tighter, `archived`, `no_conversation` or
`not_kept`, with the next event. But for `pass_gone` and `gate_away` that one is
over: don't observe again by yourself, and keep what is drawn.

- Observe while the widget is on the screen, and end it when it isn't.
- `visible` and `online` in `env` say whether events come. `visible`: the widget is on
  the screen, and observed. `online`: the line is there, and so are `cockpit` and the
  two it asks what a widget may do, `harness` and `session-manager`. What happens while
  either is false comes as no event, the last one ("done") neither, so `useCall` reads
  again when both are true after one wasn't.
- So say that it is true again last: open the widget again if its pass may be over,
  observe, and then send the word. The other way round, what happens between the two is
  in neither the read nor an event. Send `env` before you mount, too: a widget that comes
  into sight then reads once.
- An observer ends by itself when the widget is written again or is removed: open
  the widget, and observe with the new pass. It doesn't end because nothing
  happened for long, or because its pass wasn't used. When this worker starts
  again the engine brings it the observers there are, with passes it doesn't know,
  and each is refused with `pass_gone`.
- Events come as they happened, at most 20 a second; past 64 that wait, some are
  dropped. A widget reads once as it opens. While the gate doesn't answer none
  comes, and the observer stays.

### What was pushed

`useData` is one `widget::call` and one observer of `widget::feed` of a function that is
none of the engine's, `widget::data`. A host passes both on as any other, with the pass,
and has nothing to add: the broker answers them for the widget of that pass, without its
lists and without the harness, in the conversations of every harness.

Everything around the widget comes from `cockpit::widgets::list { session_id }`, where a
row also has `context: { shown?, open? }` and `pushed`, and from
`cockpit::widgets::on-push`, with no script at work:

- The age of a push is `now_ms` less `at_ms` at the moment it came, and the app's own clock
  counts from there. So a phone whose clock is wrong says no wrong age.
- With `state: "running"` and an age over `within_s` there is no news: say since when,
  outside the frame of what the script draws. Without a `state` say no time at all.
- `line` and `title` are plain text: no link and no Markdown in them.

### In the Context of a conversation

- A widget is there when `context.shown` is true, or when it isn't said and `places` has
  `context`. `context.open` is whether the person has it whole or as one line; the app
  decides where they never said.
- `cockpit::widgets::context { widget_id, shown?, open? }` keeps what the person chose, for
  every device, and answers `{ context, places }`. What is left out stays, `null` takes a
  choice back. Each widget that it changed comes by `cockpit::widgets::on-change` with
  `context: true`.
- It is a place of its own, with a VM and a pass of its own: `cockpit::widgets::open` with
  `place: "chat"`, and the page `root` with `{ place: "context", width }`.

### What the person set

`useKept` is `storageGet` and `storageSet` of the catalogue, by the name as the key. A host
that has them for a widget gives each widget **one file**, by the engine and the widget's
id, for all of its places: 16 names and 8 KiB in all, past which it answers `quota`. It goes
when the widget goes. A script that got something kept and then ends by an error is started
once more with nothing kept. A host that refuses them leaves the script with a signal.

The script asks for what is kept in the same batch as its first tree, so a host that holds
the picture until it answered shows the person what they set and nothing before it.

A widget may go while the app is closed. As it connects it asks `cockpit::widgets::list`
without a `session_id`, and forgets what it kept for the widgets of this engine that it knew
before it asked and that aren't in the answer. Only in an answer: with the widgets off
there is none, and they are all still there. To ask is no look at a widget, for the 90 days.

### Samples

[`vectors/widgets-context.json`](../vectors/widgets-context.json) has what this worker
answers and tells of the widgets in the Context, for an app to hold its own to. A test
writes it from an engine.

### When it changes or fails

- One observer of `cockpit::widgets::on-change` for the app, with args `{ draws,
  pages, context }`, for as long as it is connected. Its target is a function of the app: what
  the harness observes for an agent is refused, for this tells of every
  conversation's widgets. A change of a widget that is on the screen: open it again.
  Keep the last picture until the new one draws.
- `reportError`, fatal or not, and a script that breaks a limit: call
  `cockpit::widgets::report { widget_id, version, error }`. After a fatal one, which
  is also what a widget that can't be drawn says, stop it, keep its last picture (its
  `text` when there is none) with a way to run it again. An agent that is at work is
  told, once for a version. `{ told: false }`: it rests, so offer "Tell the agent",
  which reports again with `tell: true` and starts its turn.

### On the Dashboard

The person keeps a page there, and [the Dashboard](../README.md) has it: a view with
`page: "widgets/<widget_id>"` and `saw: { calls, observes }`, the lists of the widget
as the person saw them. It takes both from the person's apps and from nobody else.
What draws it reads `cockpit::dashboard::get` and observes
`cockpit::dashboard::on-changed`. What it learns there is all it goes by: an app that
says `place: "dashboard"` of a page that isn't there gets `not_kept`.

- Open it with `place: "dashboard"`, after the view is there. Its pass is of that
  place, and is worth nothing more once the view is off.
- A version that does more than the person saw goes on with what they did. What
  is new has `new: true` in `can`, and each call or observer of it is refused
  (`not_seen`), with a touch or without. When the person says yes, the app writes
  the new lists in the view (`set_view { view, saw }`) and opens the page again.
  To observe a function and to call it are two things.
- In two views it is one widget: a yes in either is one, and it is kept for as
  long as one of them is there.
- `archived` in the answer is the conversation that is in the archive: its own,
  or the one that its own was started from. Reads and observers go on, by the
  rules of the conversation as always. A change is refused (`archived`).
- Its conversation is deleted: the widget goes, and this worker takes its views off,
  by a change of the Dashboard as any other. While State is away, it stays to be
  done. Somebody may undo that change: the view is back with nothing in it, and
  `cockpit::widgets::open` says `not_found`.
- `cockpit::widgets::kept { session_ids }` → `{ widgets: [{ widget_id, session_id,
  title }] }`, the ones there that go with these conversations and with those started
  from them, for the question before a deletion. `{ archived: true }` is for the
  whole archive.

### What a host keeps, and the test each has

A host must refuse what the script asks for unless it is in this list, so that
what a later catalogue brings is refused until somebody thinks of it. Each line
is a test in every host, with `tests/widgets/widgets/escape.tsx` as the script or one
like it.

| The rule | The test |
|---|---|
| Of the requests, only `call` to `widget::call`, `on` to `widget::feed`, `off`, `toast` without an action, `focus` and `reportError`, and in a host that keeps [what the person set](#what-the-person-set) `storageGet` and `storageSet` | Each other request number is answered with `forbidden` and does nothing: another function, navigation, menus and dialogs, clipboard, share, open a link, save a file, chats, microphone, uploads |
| `pass`, `tap` and `yes` in what the script gives are thrown away | A script that sends a pass, a tap and a yes of its own gets `needs_a_tap` |
| The touch is the finger's | A call from a timer, or 6 s after a touch, goes without `tap`; so does one of another widget on the same screen |
| No `HtmlView`, `RemoteScreen`, `Video`, `Canvas`, `Compare`, no `file` of an `Image`, no password field | A script that creates one is stopped |
| What it draws is a list too, by the numbers of the catalogue: `native-ui/src/had.json` has the last of the props that every node has, and of each node that a widget may have the last prop of its own, the last slot and its events. The compiler goes by the same file, and a host has a copy. What a later catalogue brings isn't in it, in a host that draws it elsewhere too | A script is stopped that creates a node of a type that isn't there, sets the common prop 10 or the prop 19 of a `Band`, puts something in the slot 1 of a `Band`, or has a `Band` hear the event 2 |
| Nothing of a widget is over the app, where it could pass for a question of the app's: no `Page`, `ListDetail` or `Sheet` | A script that creates one is stopped |
| Back after it was away, it observes before it reads | `cockpit` starts again, then the harness, then the line goes and comes: `online` is false from there on, and true only after the widget was opened again and its observers asked for |
| What is from before doesn't pass for new | A read that was answered, and then gets `too_soon` with `retry_ms: 200000`: the line has the time of the answer, and goes with the next one. With `retry_ms: 40000` there is no line. Nothing asked again 210 s later: the line is gone |
| A link in a text is asked about | A touch on it shows the whole address first |
| A node is what it is in the host's tree, whatever the script says of it next. Each change is checked as it is applied, and the script stops at the first that no widget has | A script that creates a `Text`, and in the same batch sets a prop of a `Band` on it, or puts a node in a slot that a `Text` doesn't have, is stopped there, and what came before it is the last that was drawn |
| The script is the one that was named | A bundle with another hash doesn't run |
| One VM for each place, and none shared with a worker's own screens | Two widgets don't see each other's names |
| A page and its card are two places | Each has a VM and a pass of its own, and one goes on when the other crashes. `Stop it` is of the widget: both end, wherever it was said |
| The card of a page changes nothing | A touch on a button in it opens the page, and the script hears nothing |
| A page says something over the app only after the finger | A `toast` from a timer, or 6 s after the touch and the answer to what it asked for, isn't shown |
| On the Dashboard it does what the person saw, and no more | A version with one more function calls it from a button: the script gets `not_seen`, and its reads go on |
| While the person points at the page, a press is the app's | A press on a button of the page puts the block's quote in the message, and the script hears nothing |
| What is kept of a widget is its own | Two widgets that keep the same name, and the same widget in two places: the two widgets have each its own, and the places have the same |
| A question is the harness's | A card whose `by` is another widget isn't shown |

Every host already lets a script reach the functions of its own namespace and
no other. The namespace of these scripts is `widget`, which has those two
functions and no more, so a host that forgets the list above still holds the
calls.

## Development

```bash
cargo test --all-features                                     # here, and in crates/widget-compiler
cd ../crates/widget-compiler/native-ui && pnpm run build && pnpm test
```

- The compiler is a crate of its own, `crates/widget-compiler`, so that its tests
  run when it changes and not with each change of this worker.
- Its `build.rs` builds `native-ui/dist` with pnpm when it isn't there: the SDK the
  scripts run with, and `sdk.json`, the table of components, props and types that the
  compiler checks a source against and `cockpit::widgets::guide` shows. Both come
  from `packages/native-ui`.
- It reads with OXC and does Solid's part by itself.
  `tests/babel.rs` holds it to what Babel gives for the screens of this
  repository, byte for byte, and runs the corners and the examples in the SDK's
  test host built by both. It needs Node, which CI has; without it the test says
  that it was skipped.
- `tests/widgets/whole.rs` is the whole way on an engine: `III_ENGINE_BIN` or `iii`.
  With `WIDGETS_TEST_HARNESS=<url>` and `WIDGETS_TEST_SESSION=<id>` it runs against a
  real harness, and `WIDGETS_TEST_OTHER=<id>` is a second conversation there.
- `tests/golden/schemas/` are the schemas the engine gets: `UPDATE_GOLDENS=1
  cargo test --test widgets` writes them again.
