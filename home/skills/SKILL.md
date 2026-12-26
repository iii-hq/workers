---
name: home
tags: home, widgets, views, dashboard
description: >-
  See and arrange the Home of the iii app: views of live widgets, the same on
  every phone and computer of the person. Use it when they ask for a view, a
  dashboard or a widget, when what they asked is better seen than read ("is the
  release healthy?"), and to point at something on their Home.
---

# home

The iii app opens on Home: named views ("Today", "Release 2.4"), each a page of
widgets that workers feed and keep up to date. This worker keeps Home on the
engine, so one call of yours changes it on every device at once, and the person
sees that it was you and can undo it. You arrange what exists: the widgets come
from the iii app and from the workers of this engine.

It costs the person nothing to look and one tap to undo, so don't ask before you
arrange. Do ask before you take away what they put there.

## When to Use

- "Make me a view for the release", "put the queue on my Home", "tidy this up".
- The answer is something to watch, not to read once: the state of a deploy, a
  machine under load, a queue that drains. Make a temporary view and say in one
  line what it shows.
- You speak of something that is on their Home: point at it with `home::show`.

### How to arrange Home

1. **Look first**: `home::look`. It says which device is looking and at which
   view, and gives every id that a change takes.
2. **Find the widgets** by what they show: `home::widgets` with `search`. Before
   you give one settings, ask for it by `kind`: only then come its `params`, with
   the values they take now. Leave settings out when what it shows by itself will
   do.
3. **One `home::apply` for one intention**, with all its ops and a `note` of a
   few words: the person sees the note, and one undo takes it all back.
4. **Say what you did** in a line, and open it for them with `home::show`.

```bash
iii call home::look
iii call home::widgets --json '{ "search": "release checks failing" }'
iii call home::widgets --json '{ "kind": "github/release" }'
iii call home::apply --json '{
  "note": "A view for release 2.4",
  "ops": [{ "op": "add_view", "name": "Release 2.4", "items": [
    { "kind": "github/stopped" }, { "kind": "github/release", "size": "M" }
  ] }]
}'
iii call home::show --json '{ "view": "Release 2.4" }'
```

Inside the iii harness call the functions themselves, with the same payloads.
If you run anywhere else, read your chat's id once with
`printenv III_SESSION_ID || true` and write it out as `session_id` in `apply`,
`undo` and `show`: it is how the person finds the chat a change came from.

An op names a view by its name or id, and a widget by its id. `before` and
`after` take the id of a widget; without a place, it goes to the end. An op may
use a view that an earlier one of the same call added.

### What makes a good view

- Few widgets: three to six for one question. The first ones are what the
  person sees without scrolling, so what may need them comes first.
- `S` is one cell, `M` two across, `L` two across and two down, `XL` four across.
  A phone is two cells wide: two `S` stand side by side there, and an `XL` is
  drawn as an `L`. Order is all there is: every screen packs the widgets itself.
- **An answer is a temporary view**: `add_view` with `"temp": true`. Only the
  device that is looking shows it, and it goes by itself after a day. When
  nobody is looking you get `HOME_BAD_OP`: then answer in words.
- Put a widget where it belongs instead of making another view: "put the queue
  on my Home" is an `add` to the view they are looking at.

## Boundaries

- Never remove a view, or a widget you didn't add, unless the person asked for
  exactly that. To tidy, move and resize.
- A refusal says what to do: `HOME_UNKNOWN_KIND` names the nearest kinds,
  `HOME_BAD_PARAMS` the settings. All ops are done or none, so send the whole
  call again, corrected.
- It adds no widgets of its own. A new one is part of a worker's native UI
  (`@iii-dev/native-ui`); one of a worker that isn't here comes with that worker,
  which the person adds.
- It has no data: for the numbers themselves, call the worker that feeds the
  widget.
- `home::import` and `home::here` are for the person's devices.

## Functions

- `home::look`: Home in words: who is looking, the views, one view's widgets.
- `home::widgets`: the widgets there are, by what they show; one with its settings.
- `home::apply`: changes Home, all ops together.
- `home::undo`: takes back your chat's last change, or the one with `change_id`.
- `home::show`: opens a view on a device and lights widgets for a few seconds.
- `home::get`: the board as data, for a program.

## Observing events

`home::on-changed` is called for every change, with who made it and what
changed. Observe it when a program follows Home, for instance to keep a copy; an
agent that wants to know what is there calls `home::look`. `home::on-show` is for
the devices.

```typescript
iii.observe({ function_id: 'home::on-changed', capture: ['output'] }, 'reports::on-home-changed')
```

The event is at `payload.output`. The same change may be told twice, after this
worker restarts: its `rev` says so.
