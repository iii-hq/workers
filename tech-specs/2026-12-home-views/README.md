# Home views: the `home` worker

Status: built on 2026-12-26 (`home` 0.1.0). The apps' side is in `projects/home-views` of the app repository
(`iii-hq/app`). Decisions H1 to H39 are below, each with the section it belongs to; Home's own chat is section 10, H42 to
H46, H50, H59 to H66, H69 and H76 to H79. What the harness and the agents' workers do for it is Part 9 of
[`2026-12-chat-harnesses`](../2026-12-chat-harnesses/README.md), which has the numbers in between.

Base: workers `main` at `e87cde3e0`.

## Why

The Home of the iii app was one page of widgets, laid out on each device by itself: what a person arranged on the
phone never reached the computer, and an agent could do nothing there. It becomes a set of views that the engine keeps.
Every device of the person shows the same ones, an agent changes them with the function a device uses, and every change
reaches every device at once as the list of what changed, so a device moves only that.

`home` depends on `state` alone. It draws nothing (the apps do), feeds no widget (the workers do) and adds none.

## 1. The board

```
Board  { v: 1, rev: u64, views: [View] }                      the views, in the order of the tabs
View   { id, name, items: [Item], on?: ["computer"|"phone"], opens?: {from: "HH:MM", to: "HH:MM"},
         temp?: {device, until}, made_by?: By, created_at, updated_at }
Item   { id, kind, size, params?, … }                         an item of the app's homeLayout v2, byte for byte
By     { kind: "person"|"agent"|"worker", device?: {id, name}, session_id?, harness? }
```

- `kind` is a built-in's key (`chat`) or `<ns>/<widgetId>`; `size` is `S`, `M`, `L` or `XL`; `params` is an object. The
  order of `items` is the only position there is: every screen packs them dense, first fit, in that order. No x, no y.
- Item ids are unique in their view. A built-in's id is its key, and a view has it once. A worker's widget gets eight
  characters of `[a-z0-9]` when the op brings no id.
- What the worker doesn't know (a kind, a size, a key) it keeps as it came, but for the keys that mean something (H38).
- `on` absent is everywhere. `phone` is a window under 600 dp or pt wide; everything else is `computer`.
- `opens` are the hours, by the device's clock, at which this view is the one that opens. `from` after `to` crosses
  midnight.
- `temp` is a view an answer brought. Only the device it names shows it. The worker deletes it at `until`, 24 h after it
  was made at most. A device has three and all of them 24: the first that came goes.
- The limits: 24 views (temporary ones apart), 60 items in a view, 200 ops in a call, a name of 1 to 40 characters after
  trimming, an id of 64, a kind of 128, eight names in `on`; 8 KB for the params of an item with the keys nobody knows
  of it, and for those of a view; 1 MB for the board; 32 objects and lists in one another in an op. Names are unique
  whatever their case: a second "Today" becomes "Today 2".

## 2. Functions

| Function | Input | Answers |
|---|---|---|
| `home::get` | `{}` | the Board |
| `home::look` | `{view?}` | `{rev, view, text, did, devices}`: Home in words for a model (section 6) |
| `home::widgets` | `{search?, kind?, view?, limit?}` | `{widgets, more?, fits?, nearest?}`: what can go on Home (section 7) |
| `home::apply` | `{ops, change_id?, note?, device?, strict?: true, if_rev?, session_id?}` | `{rev, prev_rev, change: {id, did?, rev, ops}, views, order, skipped: [{index, code, message, by?}]}` |
| `home::undo` | `{change_id?, device?, session_id?}` | as `apply` |
| `home::show` | `{view?, widgets?, for_ms?, device?, clear?, session_id?}` | `{device: {id, name} \| null, did}` (section 5) |
| `home::import` | `{device: {id, name?, form?}, items, saved}` | `{rev, view, board}`: a device's layout of before (section 8) |
| `home::here` | `{device: {id, name?, form?}, view?, visible, touched?}` | `{ok}` (section 5) |
| `home::on-changed` | the event | itself. Private: observe it |
| `home::on-show` | `{device, view?, widgets?, for_ms, clear, by}` | itself. Private: observe it |

`home::apply` is all or nothing by default, which is what an agent gets: one op that can't be done refuses the call and
names its index. A device sends `strict: false`: an op whose widget or view is gone is skipped and reported, unknown
kinds and sizes are kept, and the rest is done.

`change_id` (a line of up to 64 characters that doesn't begin with `home:`: those are for events that are no change's,
H16) makes a call safe to send again: a repeat gets the first answer, for the 200 changes that are kept. The same id
with other ops, or from another chat or device, is `HOME_BAD_OP`: the first answer would hide that nothing was done. The
ops are compared as they were sent, before a name in them is looked up: the device a repeat names may have left. The
worker makes an id when the call has none. **A device sends the `id` of every view and widget that it adds**: a call
sent again after those 200 is then skipped as one whose ids are taken. What was removed since, or moved to another view,
is not taken there any more, and is added again.

### Ops

```
{op: "add",         view, kind, size?, params?, id?, at?|before?|after?}
{op: "remove",      view, id}
{op: "move",        view, id, to_view?, at?|before?|after?}
{op: "resize",      view, id, size}
{op: "params",      view, id, params|null, merge?}
{op: "add_view",    name, id?, items?|copy?, on?, opens?, temp?, at?|before?|after?}
{op: "set_view",    view, name?, on?|null, opens?|null, temp?: false}
{op: "remove_view", view}
{op: "move_view",   view, at?|before?|after?}
```

`view` is an id or a name, also of a view that an earlier op of the call made. `at` is an index among the others, once
the op's own item is taken out; past the end is the end. The answer and the event carry the ops normalised: ids filled
in, `view` an id, the place `at`.

The reducer (`cockpit/src/dashboard/reduce.rs`) is pure. `cockpit/tests/dashboard/fixtures/ops.json` has its cases and `sync.json` those of what a
device does with what it hears; the three apps run both files against their own code.

- **H1** What changes nothing is not in the normalised ops. A call that changes nothing makes no revision and no event.
- **H2** A kind without `/` is a built-in, known or not: its id is its kind. A second one in the view, a taken id, or
  another kind under a built-in's key is `HOME_BAD_OP`.
- **H3** More than one of `at`, `before` and `after` is `HOME_BAD_OP`. Leniently, a neighbour that is gone means the
  end. Devices send `before` or `after`, which land right when somebody else changed the view meanwhile.
- **H4** `params: null` takes the settings away, with `merge` or without it. With `merge`, a null value takes that key
  away; without it, a null value is no setting: `HOME_BAD_PARAMS`, and leniently the key is left out, in `add` and `items`
  too. The normalised op has the whole params and never `merge`.
- **H5** One call is one revision. `updated_at` moves for each view whose content differs at the end of the call;
  `move_view` changes no view.
- **H6** The last view that isn't temporary can't be removed (`HOME_LAST_VIEW`).
- **H7** A fourth temporary view of a device, and a 25th of all, comes with the `remove_view` of the first that came, in
  the same change. `created_at` tells which that is: a temporary view's is at least one more than that of every other
  there, so that a clock that goes back changes nothing.
- **H8** `copy` gives workers' widgets new ids. `items` leniently leaves out what is no widget, or is there twice.
- **H9** Lenient ops keep the keys nobody knows, unless they are `null`. Strictly, `items` takes no key it doesn't know
  either.
- **H38 A key that means something is never one nobody knows.** Every field of the board and every key of an op is
  reserved, on views and widgets alike and in every op: `v, rev, views, id, name, items, on, opens, temp, made_by,
  created_at, updated_at, kind, size, params, op, view, to_view, merge, copy, at, before, after`. A lenient op that
  brings one where it means nothing (`items` in `set_view`, `before` in a widget of `add_view`) is done without it.
  Kept, it would be written twice in the same object: the view came back empty after a restart, and a widget with a
  `before` of its own couldn't be put back by an undo.
- **H10** Names count code points, and compare in lowercase. A number that makes one unique fits in the 40.

### Errors

`{code, message}`; the message is a sentence that says what to do. `HOME_UNKNOWN_VIEW` (with the names there are),
`HOME_UNKNOWN_WIDGET` (with the ids), `HOME_UNKNOWN_KIND` (with the three nearest), `HOME_BAD_SIZE`, `HOME_BAD_PARAMS`,
`HOME_BAD_OP`, `HOME_LIMIT`, `HOME_LAST_VIEW`, `HOME_STALE` (only with `if_rev`), `HOME_NOTHING_TO_UNDO`,
`HOME_PERSON_ONLY` (H21), `HOME_STATE_UNAVAILABLE`, and the chat's `HOME_BAD_CHOICE`, `HOME_HARNESS_UNAVAILABLE`,
`HOME_TALK_MISSING` and `HOME_TALK_OLD` (section 10).

What a program needs of a refusal beside the sentence is JSON in the error's `stacktrace`, the only field left of an error
on the wire. Today that is a `change_id` of `home::undo` (H18, H32). A model gets the message alone, so for an agent the
same JSON is the message's last line; an app shows the message as it is.

## 3. The event

`home::on-changed {rev, prev_rev, change_id, by, note?, did?, undo?, undo_of?, ops, views, removed, order, at}`: `views`
are the changed ones, whole; `order` has the ids of all there are. A board at `prev_rev` puts `views` on, keeps the ones in `order` and
sorts by it; any other asks `home::get`. The answer of a change follows the same rule.

- **H16 The same change may be told twice.** A worker that died between the board and the event would leave the devices
  behind, so a restarted one tells the last change again. `rev` says so. Otherwise the events go out in the order of the
  changes, each once the one before is out. An observer hears them so with `max_in_flight: 1`: the engine gives any other
  up to 64 at once. One whose record can't be read holds the ones after it for a minute, and is then left out: the gap
  makes devices ask. When it is the last, and when Home was made again (H39), the event is the board there is: every view
  in `views`, no `ops`, `by.kind` `worker`. The `change_id` of a Home made again is `home:` and the `rev`: no caller can
  give a change that one, or a device would take the event for the answer to its own.
  `home::on-show` is of the moment: what the engine isn't there for is not told later, nor what waited while it went and
  came back.
- **H76 `did` is what a call did, as a sentence for the person**, without a full stop: "Made the view Release 2.4, 8
  widgets", "Made Live (Queue) bigger", "Looked at Today, 14 widgets", "Pointed at Engine and 2 more". It is the line of
  an agent's transcript, and only this worker can write it: it knows the size there was, and the title of what is gone.
  A widget goes by its declared title, and with its worker's name as the apps show it when that title does not say by
  itself what it is ("Live", "Next step") or when another widget on Home has the same. The table says which ones do
  (`alone`): of one it does not know, the name is always there.
  Several ops of one call are one sentence for what was meant by them: what fills a new view is part of making it,
  moves and sizes in one view are "Rearranged Today", other ops of one view "Changed Today, 9 widgets"; of things that
  have nothing to do with each other, the first, "and 2 more changes". Titles and names are somebody's text: one line,
  160 characters in all, and what an undo puts around it. It is kept with the change, so a call sent again gets the
  same. A change nobody can say any more has none.
- **H78 `undo_of` is the `change_id` that an undo took back.** A screen that offers to undo that one stops offering it,
  whoever undid it and wherever. An undo reads "Undid “Made Live (Queue) bigger”", the undo of that one "Did “Made
  Live (Queue) bigger” again", and one that left something as somebody has it since "Undid part of “…”".

## 4. Keeping it

Two kinds of document in private scopes of State (`state::claim-namespace`, functions prefix `home`), all written by
compare-and-set with `durable: true`:

- `home_board`, key `board`: the board, the devices that imported, and the names of the last 200 changes.
- `home_changes_00` to `_15`: a ring of 201 records, each with the change's event, the ops it skipped and the ops that
  take it back.

A change writes its record first and then the board that names it. A crash between the two leaves a record nobody names,
which the next change writes over: nothing was done. When the board was changed by somebody else (another worker, by
mistake; two for a moment during an update), the worker takes theirs, tells their changes and puts its own on top. Two may
write a record of the same number, each before the other's board: the second keeps the first one's beside its own
(`beside`, 3 at most), and the board names one of them by the change's id.

State changes its memory before its disk. A write that failed to get to the disk is still what State answers, until it
stops: a board that is read after a write nobody confirmed is written over itself first, durably, and only then told,
answered or built on. With State's store in memory there is no disk: Home works, one line in the log says that it goes when
both stop, and nothing is refused.

A board made where there was none begins at a `rev` of the time in milliseconds, so that devices that knew a Home before
it hear of a later one: a `rev` never goes back, but for a clock set back or an older copy of State's files put in place
by hand (H13 is for those).

- **H17 One ring serves repeats and undo**, so both reach 200 changes back. It has one place more than the board names,
  so the record of a change that isn't made after all takes the place of none that is named. A place that already has a
  record of that number is written only when the board is still the one this worker knows.
- **H39 What is written is what is read.** A change whose board wouldn't read back as it is in memory is refused before
  anything is written. A stored board that can't be read all the same (not one of a newer worker: that is left alone) is
  copied to the key `unreadable` of `home_board`, logged, and made again: by a worker that has it in memory, of that;
  else each view as the newest record that changed it left it, and one no record has as the broken board has it. Its
  `rev` is above any seen, in memory, in the broken board and in the records, and not under the time in milliseconds, as
  a board made again leaves no record: so devices ask for it. Not the newest record with a whole board, as a record has
  only the views it changed. A record that no board named is left out: the names of the changes tell, or the board's
  `rev` when only that can be read. With neither, a change that was refused last may come back. It counts for the `rev`
  all the same, and the next change is numbered past it, or an older record would be taken for the newest one day.
- **H18 Undo.** Without an id: the last change of whoever asks (H32) that is not an undo, not undone, and not the
  worker's own housekeeping (an import, a temporary view whose time came). An undo is a change like any other, so
  undoing it does the change again. A second undo of the same change answers the first. A temporary view comes back with
  the `until` it had, or with a day if that passed.
  - **The later change of a thing wins**, whoever made it. The things: a widget's being there, its size, its settings,
    its place; a view's being there, its place and each of its keys. An inverse op is done only when no later change
    that still holds touched the same. The records say so (`src/since.rs` follows each thing through them, and a widget
    to the view it was moved to); comparing values would not, as two people can set the same size.
  - A view or a widget that the change made stays whole, with all that the change did to it, once a later change
    touched it or, for a view, anything in it.
  - What is left out is in `skipped`: `index` is the op's place in the change that is undone, `by` who made the later
    change (no other entry has it), and `message` says it in words. With nothing left the undo is refused and the change
    holds, so it can be undone once the later one is: `HOME_NOTHING_TO_UNDO`, with the same sentences. `HOME_LAST_VIEW`
    and `HOME_LIMIT` when only that is in the way (a view would be the last, a place is full: an undo pushes no temporary
    view off). An undo that did a part is done: the rest is not taken back later.
  - **A dead end shows the way out.** An older change is never undone in silence. When who asks has one, before the
    refused one, that can still be taken back and would be seen, the refusal names it ("Ana's phone changed the size of
    tmux since, so it stays. Your change before that, the size of Engine, can still be taken back.") and its data has
    `earlier: {change_id, note?}`.
  - **The words are for a person** (`src/said.rs`), as an agent may read them aloud: a widget by the title on its card,
    with its view or its worker's name only when another one on Home has the same; a view by the name that who asks
    knew; a device by its name, and who asks is "you". No id and no kind.
- **H32 "Undo that" is about one's own.** Without an id, an agent takes back the last change of its chat (`session_id`)
  and a person's app the last of its device. With none of its own left, `HOME_NOTHING_TO_UNDO`, whose message says the
  last change there is, who made it and when, and whose data has `last: {change_id, note?}`: another's is taken back only
  by naming it. A call that
  says no chat and no device (a bare `iii call`, a worker) has no change of its own, not even the one it just made: two
  such callers can't be told apart, so the first would take back the second's work. It gives the `change.id` that
  `home::apply` answered, or its `session_id`.
- **H19 Without State** Home is read from memory, as this worker had it last, and changes are refused with
  `HOME_STATE_UNAVAILABLE`. A worker that has no board yet refuses reading too, while State is away or can't get its board
  to the disk: an empty board would make the devices import again, and one that is lost later would have made them drop a
  change they still had. A State that comes back empty gets Home written to it again. The records are lost: nothing
  before can be undone, and a call of before that is sent again is a new one. A document with a `v` this worker doesn't
  know is left alone.
- **H20** A call that changes nothing is not remembered by its `change_id`: sent again, it is looked at again.

## 5. Who calls, who is looking, and pointing

`by` comes from what the engine says of the caller, never from the input, which can only make a call an agent's. The
person is only who is known to be one of their apps; whoever nobody knows is a `worker`.

| What the engine has of the call | Who that is | `by.kind` |
|---|---|---|
| The harness's mark in the metadata (`__harness_session`), which an agent can't write | an agent of the harness | `agent`, with that `session_id`, and its `harness` from `session::get` |
| Any name, with `session_id` in the input | an agent outside iii | `agent`, with that chat |
| `ide-android-…`, `ide-apple-…` | the iii app on Android; on iPhone, iPad and Mac | `person`, with the `device` it says |
| `iii-desktop-…` | the iii app for desktops | `person`, the same |
| `browser:…` | a page with the browser SDK, which the ADE is | `person`, the same |
| `iii-cli:call` | `iii call` where telemetry is on | `agent`, no chat known |
| `<host>:<process id>` | a program that gave the SDK no name: a script, and `iii call` where telemetry is off (`III_TELEMETRY_ENABLED=false`, CI) | `agent`, no chat known |
| `code-runner`, `sandbox-code-runner`, `sandbox-code-runner:…` | the code an agent runs there | `agent`, no chat known |
| Any other name; `iii-engine`, for what an observer calls | a worker | `worker` |
| No name | see below | `worker` |

These are the names an engine 0.28.1 gives, asked of one: `iii call` with and without telemetry, the SDKs of Rust, Node
and the browser, a guest of `code-runner`, an observer, and the first messages the Android and Apple apps send. An `iii
call` that the person types counts as an agent's: it can't be told from one, and that is the safe side.

A program calls before the engine has its name when its first call overtakes it: always with the Rust SDK, 3 times in
400 with the frames of the phone apps, never on a connection that was answered once. The worker then looks for the
connection in `engine::workers::list`, three times in 100 ms. That list leaves out who doesn't say a process id, as
phones don't: such a call stays a `worker`'s. The apps ask for the engine's functions before anything of Home, so theirs
have a name.

**What is trusted**: the mark. **What is only said**: `session_id`, which agents outside iii give (`printenv
III_SESSION_ID`), and which is refused when it differs from the mark; and `device`, a name to show (H34). **What a name
proves**: that the call came by the connection that took it, since the engine writes it and a call can't say another's.
**What it doesn't**: that the program is what it says. Any client chooses its name when it connects
(`III_WORKER_NAME=ide-android-x` is enough for a script), and any page may use the browser SDK. So these rules keep an
agent that goes the ordinary ways from passing for the person; they don't stop a program that means to. What hangs on
them: who a change is shown to be of, whose "undo that" it is (H32), the device it names (H34), and who may call
`home::import` and `home::here` (H21), and whatever else is only for the person's apps. Nothing that must hold against a
program that lies may.

**Not solved here**: any client of the engine can call State's accessors, `home::state::get` and `compare-and-set`, and
write the board behind this worker, as it can cron's: State gives them to whoever asks, so the answer is State's. The
same client can say another device's id. Both take a connection to the engine, with which worse can be done. The engine
floor is cron's, for the same reasons.

- **H21** `home::import` and `home::here`, where a device speaks for itself, answer `HOME_PERSON_ONLY` to everybody but
  the person's apps. The rules of `iii-permissions.yaml` refuse them to agents too, but a call by the CLI, or from a
  worker that runs an agent's code, passes no rules.
- **H34** `device` in `apply` and `undo` is taken as it comes from a person's app only. From anybody else it is a device
  that is known, under the name it is known by; `{id, name}` of another is left out, and a text that names none is
  `HOME_BAD_OP`.
- **H22** `fp::pipe` and `fp::batch` refuse every `home::*` but `get` and `look`: a step carries no mark. `widgets` is
  refused too, because the options of a setting depend on who asks.

A device calls `home::here` when Home shows, when it changes views, when it goes (`visible: false`) and every 60 s while
it shows. It is kept in memory and forgotten after 150 s.

- **H23** The device *looking last* is the one that came to a view last, or that said `touched: true`: the person just
  did something on it. The call of every 60 s says nothing about where the person is.
- **H24** A temporary view whose time came is gone for `apply` and `undo`, also when the worker's own timer is late (a
  machine that slept). One asked for without a device belongs to the device looking last. With nobody looking,
  `HOME_BAD_OP` says to name a device or make an ordinary view. `temp.device` and `device` take a name as well as an id,
  strictly or not; devices are known by `here` and by `import`. A person's app with `strict: false` may say an id that
  isn't known: its own.
- **H25** `home::show` without `device` goes to the one looking last, and answers `device: null` when no device shows
  Home. `on-show` with `widgets` lights them and dims the others for `for_ms` (500 to 120000, 8000 by default), until
  the next `on-show`, `clear`, or the person's first touch. With `view` it opens that view there. A device ignores what
  names another. The event is not kept: a device that is away misses it.

## 6. `home::look`

Under 6 KB of plain text, enough to act on without another call: the revision, who is looking and at which view, the
views in order with their counts, then one view's widgets in reading order, each with its id, title, kind, size,
settings and the worker that feeds it. What doesn't fit is counted in a last line. Without `view`, the one the device
looking last shows, else the first.

- **H33 What others wrote is one line.** Names, titles, kinds, ids, settings (keys and values), notes and refusals go
  into a sentence without line breaks, without what shows nothing (Unicode's default ignorables: marks of direction,
  spaces without width, tags) and cut: 64 characters for a name, a title or an id, 150 for a value, 400 for a widget's
  settings. What joins the letters of a script or an emoji stays. The names of views lose the same when an op writes
  them, and in the `view`, `to_view` and `copy` that find them; a name on two lines is `HOME_BAD_OP`. The devices'
  reducer doesn't do this: the view that comes back has the name as it is kept.

## 7. `home::widgets`

The app's own widgets (a table in `cockpit/src/dashboard/widgets.json`, the keys of the app's `WidgetKind`) and every widget the
engine's `<ns>::native-ui` functions declare, read again when the engine's functions change and once more when a call
names a kind nobody knows.

Each has `kind, worker, title, blurb, icon, sizes, size, asks, words, say?`:

- `asks`: the questions it answers, of `me` (does something wait for me?), `ok` (is it healthy?), `run` (what runs
  now?), `code`, `data` and `machine`.
- `words`: up to 16 lowercase words a person would type to find it, that its title and blurb don't have.
- `say`: its settings as one sentence (H35).

The table's rows have three more, for this worker alone. For H77, `ideas`, questions a person would ask with the widget
in sight, the first whose `{setting}` it has, and `make`, the view it makes one want. For H76, `alone`: its title says by
itself what it is.

The declaration's own `asks` and `say` win; then the table's row; then a guess: the words of the blurb, and
`Title: {key:}, label {key:}`, with the label where the value alone doesn't say what it is.

- **H35 The sentence.** `{key}` is a setting's value; `{key:}` is the same in the middle of a sentence; `{key:|words}`
  is that with words for its default; `{key:with it|without it}` words a toggle; `[ … {key} … ]` is a part that is there
  only while its settings are shown (`when`, `sizes`). How it is read, by the three apps too
  (`cockpit/tests/dashboard/fixtures/say.json`, the reference is `cockpit/tests/dashboard/say.mjs`):
  - A value reads as the label of its option; several as "CPU, memory and disk"; a text, trimmed; a number, as it is.
  - With `{key:}` a label has its first letter small, unless the second is a capital too ("CPU"). So for `one`, `many`
    and the default of a `from`; any other value of a `from` is a name, and stays.
  - A value of a `from` whose options didn't come, or that isn't among them, is itself, and `any` is "any" with the
    setting's label: "any schedule".
  - **Words for the default**: `{queue:|the queue with the longest wait}` reads so while the setting has its default,
    given or not; an empty value counts as the default where the default is empty, and then nothing is missing. Any
    other value reads as in `{key:}`. The worker's own label for its default ("Where the wait is longest") is a line of
    a list and comes late; these words are of the sentence, and are there at once.
  - **Nothing chosen** (an empty text, an empty list, a `from` at `""`), with no words and no option for it, asks:
    "which field", with the label, its first letter small. The last "." of the sentence is then a "?", one however many
    ask. The general sentence has no "." and gets no mark. Never the placeholder, which may be an example and would read
    as what is chosen.
  - The quotes “ ” around a setting are for a person's words, or a name: they go with the words for the default, and
    with "which …".
- **H36 The table and the other workers.** `cockpit/tests/dashboard/declared.mjs` runs in CI over the build of every native app of
  this repository. It finds a widget without a row, a sentence that doesn't name each setting once, one that says
  something else once the workers' lists came, one that asks for a setting the widget does without (what it really needs
  is in `NEEDED` there), and one that reads badly at a size, with a part, with another value or with nothing chosen;
  `--read` prints every reading. In a pull request that changes `home` these fail. In any other they are warnings that
  say which row to add: a widget without one works, with what its declaration says.
- **H26** `limit` is 40 by default, 10 with a `search`, and `more` counts the rest. A widget of the app whose worker
  isn't on the engine is left out. A search drops words like "what" and "the" and reads the others without their
  endings, half typed too.
- **H37 A search can be a question.** Words like "ok", "wrong", "needs", "now" ask one of `me`, `ok` and `run`, and are
  answered by the widgets that answer it ("is the shop ok"). The other words say what the search is about: once a widget
  has one of them, only those that do are answered, the ones that answer the question too first ("is the release
  healthy?"). When nothing is found, `widgets` is empty and `nearest` has the five whose words are spelt most like the
  search's: a slip of the hand, or another language. They may have nothing to do with it, and the field says so.
- **H27** With `kind`, the answer has `params`, and for a `from` the options its worker gives now (50 at most, 3 s). An
  agent's mark goes along with that call, so a worker that keeps names from agents keeps them here too. Only a function
  of the widget's own worker, or a list of the engine's, is called for them; for any other the field has `no_options`, a
  sentence for whoever fills it in, and the log says why: a declaration would otherwise have this worker call whatever it
  names.
- **H28** `fits`, with `view`: up to 8 kinds that are not in the view and go with it, three at most of one worker. First
  the same workers, then the same `asks`, then what waits for the person.

## 8. The layouts of before

A device imports once for each engine, with the layout it has; `saved` tells one the person changed from the one the app
came with. With no views yet it becomes the first, "Today". After that, one as it came is ignored, one equal to a view
(the same kinds, sizes and params in the same order) is that view, and any other becomes a view with the device's name.
The answer's `view` is the one this device opens, so nobody's Home changes on the day this arrives. A device that asks
again gets the same view.

- **H30** The view answered is one this device shows, however it was chosen: `on` has its `form`, or there is no `on`. A
  view that is equal but doesn't show there is no match, and the device's own one, once it doesn't show there any more,
  gives way to the first that does. With none, it is the first of all.
- **H31** A saved layout without widgets is ignored when there are views. When there are none it is "Today", empty, as
  the device had it.

- **H29** A device without a name is "Phone", "Tablet" or "Computer" by the `form` it says, and "Device" without one.
  `form: "tablet"` is only for that name: a tablet shows what a computer does. The last 200 devices are remembered.

## 9. The devices

The rules `sync.json` fixes, the same on the three apps:

- `base` is the last board from the worker, `pending` this device's changes that `base` doesn't have yet, both kept on
  the device for each engine. What is shown is `pending` put on `base`, leniently.
- **H11** One change is sent at a time, in order, with its `change_id` and `strict: false`. An answered one stays in
  `pending` with its `rev` until `base` gets there.
- **H12** The event and the answer are one rule: at `prev_rev` it goes on `base`; older is dropped; a gap asks
  `home::get`.
- **H13** A `home::get` that answers a `rev` under the one the device had when it asked comes from another store: it is
  taken.
- **H14** `HOME_STATE_UNAVAILABLE` is no refusal: the change is sent again. Any other drops it, and says so.
- **H15** While a finger or a mouse holds a widget, `base` moves and the screen doesn't.

## 10. Home's chat

One conversation for each engine, the same on every device, run by iii or by any harness there is. It is an ordinary
conversation of the harness: messages, cards, Stop, the queue and attachments go the way they go in Chats. `home` keeps
which one it is and what the person chose for it, and hands the app what to send. It is not in the way of a message, and
is asked nothing while the chat runs.

| Function | Input | Answers |
|---|---|---|
| `home::chat::get` | `{check?, device?}` | `Chat {rev, session_id, who, may, talk, send, always, gate?, problem?, began_at, ideas}` |
| `home::chat::set` | `{who?, may?, talk?, forget_always?, if_rev?}` | the Chat |
| `home::chat::fresh` | `{if_session_id?}` | the Chat, with another `session_id` |
| `home::chat::harnesses` | `{}` | `[{id, name, state, detail?, knows, knows_words, holds, words}]` (H59) |
| `home::chat::talk` | `{device?}` | `{session_id, conversation, pause_after_secs, voice?}` (H60) |
| `home::chat::on-changed` | `{rev, session_id, reason}` | itself. Private: observe it, then ask `get` |

- **H42 The choice is this worker's**, one record in its private State (`home_chat`), written as the board is. `who` is a
  harness, and a model with its provider and effort or the harness's own choice; for iii, the model new chats start with
  on the day the conversation began, which it keeps: another default is for the next one. Only while that model is gone
  from the engine's list and today's default is in it does the conversation go on with today's: the person chose that one
  too, and every message would fail until another chat began. Listed again, it is the conversation's again. A model is
  gone when its own provider lists others and not it; one that lists nothing could not be asked.
  `may` is the four lines (H50), `talk` how a call hangs up and its voice. Only the person's apps change it (H21); what
  reads it is for anybody, and says nothing that `session::get` doesn't. What does not answer in 3 seconds (the harness,
  the gate) is left out of a Chat, and stops nobody from writing; the models have 1. A check asks all it needs at once and
  is over in 3.5 seconds, as Home's bar waits for it. With `check`, `problem` says why the next message would
  fail and the way out: `who`, `sign_in` or `install`. A model that has left the list is one (`model_gone`), chosen or
  not. Nothing else is ever chosen by itself.
- **H43 The app sends what it is handed.** `send` is all that a `harness::send` takes besides the message, its key and
  `options.metadata`, whole with every message; the app's own policy isn't sent. `metadata.home` marks the conversation,
  and `title_manual` keeps its title: it is "Home" in Chats whoever runs it, where the harness, Codex or Claude Code
  would name it by the task. The person can rename it there.
  Its policy has the Chat's `rev` in it, so a message or a call that began before the person changed a line doesn't bring
  the old one back (Part 9, H49).
- **H44 A new conversation is only a new id**, `home-<uuid>`. Nothing is made until its first message and nothing is
  deleted. Another harness begins one, another model, effort or line doesn't. Two devices that begin at once get one
  (`if_session_id`). When session-manager tells that a conversation was deleted, and `session::get` says it is gone,
  another begins: a deleted id is never used again.
- **H77 `ideas` is what to ask of the Home in sight**, `[{text}]`, for the empty chat: three, the last of which changes
  Home ("Make a view for the next release"). They come from the table of the kinds (section 7), by the view that `device`
  shows, else the one looking last: two questions, then what to make. **What takes the most of the view goes first**, by
  the room of all the widgets that make one ask the same (S 1, M 2, L 4, XL 8), and then the view's order. A question has
  the setting of the largest of them in it when it has one ("Is the inventory.sync queue behind, and why?"), and never
  says as a fact what only the widget's data knows. The view to make is the next widgets', never of what the two
  questions are about, and **never one that is there**: a view, the open one or another, that has such a widget and gives
  more than half of its room to what answers the same question first (`asks`). Another device's temporary view is not
  there. A kind without a good question has none: a poor suggestion is worse. What is missing is filled with "What is
  waiting for me?", "What has happened since yesterday?" and "Make a view for what I'm working on". They cost nothing to
  make: the board is held, and nobody is asked.
- **H45** The app says `home::here` right before it sends, so an answer's temporary view goes to the device that asked.
- **H46 One text for every harness**, `send.options.system_prompt`, under 6 KB, made of this worker's own skill, so the two
  never differ: who it is, to look first, one `apply` for one intention, a temporary view for an answer. iii gets the
  contracts of the five functions, the others `iii call` commands of one line, with the chat's `session_id` in them (it
  finds what is the chat's own to undo). It is told to bring a view that is there up to date and not to make a second, as
  "Make a view for what I'm working on" stays among the ideas. What it may do is not in the text: it can change, the text
  is told once, and a refusal explains itself.
- **H69 It knows what is going on.** `home::look` ends with "Now": the chats that wait for the person, the longest first,
  and the ones that work, with title, harness, id and since when; 8, and the number of the others. "The longest first"
  is this worker's order, by the time each has waited. From
  `harness::needs-you::list` and `session::list`, in a second: without both answers the part isn't there, as half of it
  would say that nobody waits. Titles are one line of 80 characters under a sentence that says whose text it is, and a
  quote in one reads ’, so that none can end its line and begin another; names of views, devices and settings too. What was
  asked isn't told. Home's own chat and the one that looks are left out. The text's 6 KB count it.

### What it may do

- **H50 Four lines, made into lists here** (`src/chat/lines.rs`): the harness judges by them (`allow`, `ask`, `ask_each`,
  `deny`).
  - *Arrange Home*, *Read the engine* and *Act on the engine* are **exact ids**, as a name proves nothing: a test keeps
    each in one line and out of the fourth, and another against the repository's rules for agents. By itself they are in
    `allow`, else in `ask` or `deny`.
  - **By itself is what a person would not mind finding done while they made coffee.** What leaves the machine, is seen
    by others, costs money, runs later or runs what somebody else wrote is the fourth line, whatever its name. So Act is
    short: it pauses and skips schedules, stops a GitHub run or an observer, and keeps what is only the person's
    in order (the files they have seen of a pull request). To watch a pull request is not in it: that can make a webhook on
    the repository, and to stop deletes it.
  - *Spend, delete, send out, and run what it is given* is patterns, and never by itself (`HOME_BAD_CHOICE`). It is in
    `ask_each`: a card at every call, with no "always". It has what takes away, models and services, other agents
    (`harness::spawn`, `codex::run`), mail and messages, every write on GitHub and the board that others see or that
    starts something, what shows secrets, `harness::observe` (it runs its target at each event, and can be a loop: Part 9,
    H73), the redrives (they run what dead messages name), and everything that runs or calls what it is handed, now or
    later: shells, `code-runner::*`, `fp::pipe`, `cron::schedules::create|update|run|resume`, `queue::publish|enqueue`,
    `bridge.*`, terminals, and what takes an `output_function_id`. So is what writes files (`coder::create-file` as much as
    `shell::fs::write`), what other agents are told (skills, profiles, kits, a memory's rules), a value in State or an object
    in a bucket, who reaches the machine (`tailscale::*` that changes something, `mesh::join::*`), whose account pays, and
    `database::explain`, which with `ANALYZE` runs what it explains.
  - **`cockpit/tests/golden/lines.txt` has the functions whose schema the repository keeps, with their lines**: one that
    moves to another line shows there in a diff. A new one is not written there by the pull request that brings it, as
    many are open at once and all would change the same file: CI asks on its schema file instead whether it belongs among
    those that are asked about every time (`.github/scripts/new_for_home.py`), and it joins the list when somebody writes
    that again. Functions of workers without such files (cron, database, kanban, queue, state, storage, voice, web and a
    few more) are not in it, and were read once by hand.
  - **What nobody classified asks**, also when it acts by itself, with "Always allow this here"; when it may not act it
    is refused, since nobody can tell it from an act. Web pages, logs and traces (they hold what every call was given),
    what Sentinel keeps of one error, for the same reason (`sentinel::groups::list` and `sentinel::status` are read:
    titles with their values taken out, counts and states, what its widgets show), what a queue's messages carry, what
    is written in other chats or not sent there yet (`session::list` and `session::get` give a chat's draft),
    `state::set` and the tools of MCP servers are such.
  - Never, whatever the lines say: `home::chat::*`, `home::import`, `home::here`, `approval::*`, writes of
    `configuration::*`, `harness::send`, `session::store::*` and the other writes of a chat, `voice::talk::*`.
  - Not to read is not to look either: with Read at "never" the chat arranges a Home it can't see.
- **`gate`**, only for iii's own loop, as no other agent's calls meet approval-gate: the call
  (`approval::let-through {session_id, limits: true}`, Part 9, H67) that the app makes once, before a conversation's first
  message; `{old: true}` when the gate is older. It says that these lines do the asking, not which ids they let through,
  so a change of `may` needs no other. This worker never makes it: it would approve itself.
- **H59 What each harness is held to**, in this worker's words, so that every app says the same and no more than is true:
  `holds` is `all` (iii), `calls` (what Claude Code and Codex call on this engine; their other commands ask by their own
  rules), `partly` (iii with an older harness: what it does by itself, and it can't ask) or `none`. `knows` is `told` or
  `note`.
- **H79 One that holds nothing runs the chat only by the person's word.** The harness refuses a message under these lines
  to a harness that doesn't hold them, unless its policy says `unheld: true` (Part 9, H57). `home::chat::set {who}` keeps
  that the one chosen was shown as `none`, and `send` has the word for as long as that choice stands: it is never a
  reading of today, or an older worker put back would be let through by the next `get`. Then `problem` is `not_held`, and
  so is the message's refusal; choosing the same harness again is the yes, in the same conversation. One that holds them
  again loses the word at the next `check`, so that the next time is seen too. While its worker is away or starting
  nobody can say: nothing is kept or taken back, and `problem` is `harness_gone`. A call with such a one says that
  whoever is near the microphone can ask for things, whatever the lines say. Where the harness's worker says why it
  holds nothing now (`limits_detail`: a rule of the person's in Codex, Part 9, H56), `words` and the problem's message
  have that sentence, so that the way out is in it.

### Talking

A call is GPT-Live with the chat behind it, by the voice worker's `voice::talk::*`, which takes a conversation that is no
side chat since this change (`conversation`).

- **H60** `home::chat::talk` answers what `voice::talk::start` takes: the chat's `send`, `brief` (the text of
  `home::look` at that `device`), `about` (what the brief tells, for the question to the person), the names, and the
  silence and voice chosen. Only the person's apps may ask (H21), and voice starts such a call for the same names; a
  connection without a name, as an older app's, is a screen for voice, and for Home nobody it knows. It refuses before
  anybody is asked for a yes that costs money: `HOME_TALK_MISSING`,
  `HOME_TALK_OLD` (read off the request schemas that the engine has: `voice::talk::start` without `conversation`,
  `harness::side-chat::said` without `own` or not there at all; the data names the worker to update), and
  `HOME_HARNESS_UNAVAILABLE` with the `problem` in its data. It starts nothing.
- **H74 A paid call is the person's.** No agent calls `voice::talk::*`, in any chat. `start` with a `conversation` is only
  for the person's apps, told by name as in section 5 (`only_the_person`). `more` counts once the call has said that it
  ends (`ends_in_secs`, 5 minutes before), and once for each time it says so: a push that always asks for more moves
  nothing.
- **H61 The yes is for who talks alone.** The question names what goes to it: the voice, what Home shows and the titles
  of the chats that work or wait, the last 12 messages, and every answer, even to what is typed; and its price. The harness has the
  conversation already. When Act is by itself it also says "Whoever is near the microphone can ask for things."
- **H62 Nothing is sent before the words are whole**: a second without speaking, two and a half when the microphone heard
  something. In a side chat a request goes at once and is taken back, because it only reads; here what was half said
  could act. What is said while the harness works joins its turn as a message. **To listen for in the first real call**:
  the two times (`SETTLE_SECS`, `LOUD_SETTLE_SECS`, beside each other in `voice/src/talk/machine.rs`) were never heard
  with a person. If somebody who thinks in the middle of a sentence has half of it sent ("Take off the…"), one second is
  too short; if a room with people or a fan makes every request wait, two and a half is counted from the wrong sound.
- **H75 "Stop talking" ends that answer.** What the harness still writes of a message the person stopped the voice in is
  not sent to GPT-Live, and is on the screen; the next message is told. The work goes on: Stop is another button.
- **H63 It lands in the chat.** Requests are ordinary messages of the person. What was said and not sent is written with
  `harness::side-chat::said` (`own: true`), never into a turn that runs; before the first request it makes the
  conversation. iii reads those lines in its transcript. Another harness gets them once, **beside** the next message, which
  goes as the person wrote it: Claude Code shows its model a long paste as pasted text, so their own words under a record
  read as something they had copied. A harness that declares `capabilities.said` takes them in `said` of a turn or a
  steer, marked as a record and as no instruction, and as heard by a microphone: the words may be anybody's, so they are
  "Said aloud", never the person's: provider-claude-code gives them to Claude Code by its prompt hook
  (`additionalContext`, which the screen doesn't show), acp-client as a block of its own after the message, since Codex
  names its session after the first. An older one gets them at the head of the message. A command (`/compact`) carries
  none.
- **H64 A card waits for a tap.** While one waits, a spoken message is refused (`waits_for_person`) in any conversation,
  and nothing that is said answers it. iii is told so where a chat has limits: to call what was asked for and leave the
  asking to the card, not to ask aloud for a yes that wouldn't count. The voice says once that it waits, and what comes
  after the tap (a yes, a no, a choice, on any device) as any other answer. Claude Code's turn ends as its card opens, and
  iii's when its agent asks something (`open_asks` of `harness::on-turn-completed`): there it is the answer of the next turn.
- **H65** It hangs up after 60, 180 or 600 seconds with nobody speaking and nothing being done; there is no "never", as
  silence is billed. What an agent does counts for 5 minutes after its last sign: a harness that went away in the middle
  ends no turn. If it was only slow, its answer is in the chat without the call. It ends at the setting `talk.limit_minutes` of voice (1 to 55, 30 by default), and a tap gives as
  long again. One call at a time on an engine. When Home's chat becomes another during a call (another harness, a new
  conversation, a deleted one), the app hangs up and says so: the voice would go on in the old one.
- **H66** Home moves meanwhile by its own events. Nothing of the call is needed for that.

### What was tried

On an engine 0.28.1 with approval-gate, stand-ins for the models, Claude Code 2.1.358 and codex-acp 2.13.0, on no
account: the text reaching each of the three, and "Now" reaching iii; a view made by the chat and undone by it, with its
name on it, by all three; `set` refused to a worker, to `iii call`, to the chat, and to the chat through `fp::pipe`; a
card with "always here", one without, and none after a yes for good, all with approval-gate in `manual`, its default; a
message with the lines of before; an observer that stays, told of what a phone arranged and not of what the chat did;
Act at "never" holding the next message; the same conversation sent to with Chats' `allow: ["*"]`; the chat deleted and
followed by another; each command of the text judged as the function it names; what was said aloud reaching Claude Code
and Codex once, beside the person's words and apart from them, for Claude Code also in the middle of a turn; a spoken
"Allow once" leaving the card open; `home::chat::talk` with no voice worker, with an old one, with an old harness and
with these, whose `options` took the answer; both refused to another worker. **Not tried**: a call with GPT-Live, and
any of the agents on an account.

### What stays possible

- Everything under "What it does not hold" of Part 9: what a script does that a yes let run, what the person's own rules
  in Claude Code or Codex let through, and MCP servers.
- **A yes to the fourth line is a yes to what the card shows**, and a shell's can be anything the machine's user can do.
- With Act by itself the chat pauses schedules and stops runs without a card.
- **Whoever is near the microphone is the person.** Nothing knows whose voice it is, and a television is one too. What
  they ask for goes by the four lines; a card still waits for a tap.
- A loop through another worker (Part 9): the chat observes what follows from its own work. `harness::observe` asks each
  time, and its card says what it observes and what it calls.
- Whoever connects to the engine under the name of one of the person's apps may choose for the person (section 5).
- `home::apply` by itself is for any widget the person has: one that shows secrets shows them, and to nobody else.
- The chat reads what others wrote (names, titles, messages, web pages) and may be talked into something by it. It is
  told that they are data; what holds is the four lines.
- Titles in "Now" and in the brief of a call are of the person's other chats: the model that runs Home's chat reads them,
  and in a call OpenAI does.

## Not done here

- `defineWidget` of `@iii-dev/native-ui` keeps only the keys it knows, so a native app can't declare `asks` or `say`
  yet; the worker reads them when they are there.
- One `home` for each engine. Two at once lose nothing, but each tells its changes and knows only the devices that spoke
  to it.
