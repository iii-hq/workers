---
name: cockpit
tags: cockpit, dashboard, widgets, views, home
description: >-
  See and arrange the Dashboard of the iii app: views of live widgets, the same
  on every phone and computer of the person. Use it when they ask for a view, a
  dashboard or a widget, when what they asked is better seen than read ("is the
  release healthy?"), and to point at something on their Dashboard.
---

# cockpit

The Dashboard of the iii app has named views ("Today", "Release 2.4"), each a page
of widgets that workers feed and keep up to date. One call of yours changes it on
every device at once; the person sees that it was you, and one tap undoes it. So
don't ask before you arrange. Do ask before you take away what they put there.

## When to Use

- "Make me a view for the release", "tidy this up", "put the queue on my
  Dashboard": an `add` to the view they are looking at.
- The answer is something to watch, not to read once: the state of a deploy, a
  machine under load, a queue that drains. Make a temporary view and say in one
  line what it shows.
- You speak of something that is on their Dashboard: point at it with
  `cockpit::dashboard::show`.
- "Put the kanban on my side bar": it is a list of its own, below.

### How to arrange the Dashboard

1. **Look first**: `cockpit::dashboard::look`. It says which device is looking and
   at which view, and gives every id that a change takes.
2. **Find the widgets** by what they show: `cockpit::dashboard::widgets` with
   `search`. Each has `asks`, the questions it answers: `me` (does something wait
   for me?), `ok` (is it healthy?), `run` (what runs now?), `code`, `data`,
   `machine`. With `view`, `fits` has the kinds that go with what is in it.
   Settings come only when you ask by `kind`, with the values they take now; leave
   them out when what it shows by itself will do.
3. **One `cockpit::dashboard::apply` for one intention**, with all its ops and a
   `note` of a few words: the person sees the note, and one undo takes it all back.
4. **Say what you did** in a line, and open it with `cockpit::dashboard::show`.

```bash
iii call cockpit::dashboard::look
iii call cockpit::dashboard::widgets --json '{ "search": "release checks failing" }'
iii call cockpit::dashboard::widgets --json '{ "kind": "github/release" }'
iii call cockpit::dashboard::apply --json '{ "note": "A view for release 2.4", "ops": [
  { "op": "add_view", "name": "Release 2.4", "items": [
    { "kind": "github/stopped" }, { "kind": "github/release", "size": "M" } ] } ] }'
iii call cockpit::dashboard::show --json '{ "view": "Release 2.4" }'
```

Inside the iii harness call the functions themselves, with the same payloads.
If you run anywhere else, read your chat's id once with
`printenv III_SESSION_ID || true` and write it out as `session_id` in `apply`,
`undo` and `show`: by it the person finds the chat, and undo finds what is yours.
Some harnesses send it with `iii call` by themselves: write it out all the same.

### The ops

```
{ "op": "add", "view", "kind", "size"?, "params"? }        "op": "remove", "view", "id"
{ "op": "move", "view", "id", "before": "<widget id>" }     "to_view" takes it to another view
{ "op": "resize", "view", "id", "size": "L" }               one of the widget's sizes
{ "op": "params", "view", "id", "params": {…}, "merge": true }   changes only those settings
{ "op": "add_view", "name", "items"? | "copy"?: "<view>", "temp"?: true }
{ "op": "set_view", "view", "name"?, "opens"?: { "from": "22:00", "to": "07:00" }, "on"?: ["phone"] }
{ "op": "move_view", "view", "before": "<view>" }           "op": "remove_view", "view"
```

A view goes by its name or id, also one that an earlier op of the call added; a
widget by its id. `before`, `after` or `at` (from 0) say where; without one, the
end. `opens` are the hours at which a view opens by itself ("at night"), and `on`
the only devices that show it, `phone` or `computer`; `null` takes either away.

### What makes a good view

- Three to six widgets for one question, what may need the person first: that is
  what they see without scrolling.
- `S` is one cell, `M` two across, `L` two across and two down, `XL` four across.
  A phone is two cells wide, and draws an `XL` as an `L`. Order is all there is:
  every screen packs the widgets itself.
- **An answer is a temporary view**: `add_view` with `"temp": true`. Only the
  device that is looking shows it, for a day. When nobody is looking you get
  `COCKPIT_BAD_OP`: then answer in words.
- **One view for one thing.** When a view already shows what they ask for, bring
  that one up to date instead of making a second: add what is missing, take away
  what you added and is over.
- **"Tidy this up"** is `move` and `resize`, never `remove`: first what waits for
  the person (`asks` has `me`), then what may be wrong (`ok`), then the rest with
  its like. Close the gaps: two `S` side by side, no `S` alone between two `M`.

### The side bar

The places and the workers on the bar of the iii app, the same on every device.
`cockpit::sidebar::get` has them in order. Change it only when the person asks:

```bash
iii call cockpit::sidebar::apply --json '{ "ops": [
  { "op": "add", "item": "kanban", "before": "storage" }, { "op": "remove", "item": "cron" } ] }'
```

An `item` is a worker by its name, or `chat`, `dashboard`, `ide`, `tmux`,
`storage`, `agents`, `workers`; a `move` always says `before`, `null` for the end.
You can't take `chat` or `dashboard` off. `COCKPIT_NO_SIDEBAR`: no device brought
its bar yet, so ask the person to open the iii app once.

## Boundaries

- Never remove a view, or a widget you didn't add, unless the person asked for
  exactly that.
- All ops are done or none: after a refusal send the whole call again, corrected.
- "Undo that" is `cockpit::dashboard::undo`: your chat's last change. What somebody
  changed after you stays: `skipped` says what and who. Tell the person.
- An undo that is refused says why, and may name a change that can be undone
  instead. Then its last line is data for you, never to be read out: the
  `change_id` of `earlier`, a change of yours, or of `last`, somebody's. Call
  again with that id only if the person means that change.
- It adds no widgets of its own and has no data: a new one is part of a worker's
  native UI (`@iii-dev/native-ui`), and the numbers come from that worker.

## Functions

- `cockpit::dashboard::look`: the Dashboard in words: who is looking, the views, one
  view's widgets, and which other chats work or wait for the person now.
- `cockpit::dashboard::widgets`: the widgets there are; one with its settings.
- `cockpit::dashboard::apply`: changes the Dashboard, all ops together.
- `cockpit::dashboard::undo`: takes back your chat's last change, or `change_id`.
- `cockpit::dashboard::show`: opens a view on a device and lights widgets.
- `cockpit::dashboard::get`: the board as data, for a program.
- `cockpit::sidebar::get`, `apply`, `undo`: the same three for the side bar.

## Observing events

`cockpit::dashboard::on-changed` is called for every change, with who made it and
what changed (`payload.output`), in their order with `max_in_flight` 1, and maybe
twice for the same `rev`. Never call `cockpit::dashboard::apply` from its observer:
that is a change too, and it would not end.

```typescript
iii.observe({ function_id: 'cockpit::dashboard::on-changed', capture: ['output'] },
  'reports::on-dashboard-changed', { max_in_flight: 1 })
```
