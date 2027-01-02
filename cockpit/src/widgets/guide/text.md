# A widget in the conversation

One TSX file that you write and the iii app draws where your message is, on the person's phone or computer. Use one when
the person will look at it again, try something in it or press something: a thing that is running, numbers to compare, a
choice to play with, a switch. For an answer that is read once, write words, or a Markdown table. One widget for one
question. When the person means to come back to it, or the answers are several and belong together, write a page:
`cockpit::widgets::guide { "of": ["page"] }` says how. When they will want to look at it again while you work together, like
how far a long run is or what was decided, keep one in the Context: `cockpit::widgets::guide { "of": ["context"] }`.

## The file

- It imports from `@iii-dev/native-ui` (Solid 1.9, no DOM, no CSS) and ends with `export default function Main() { … }`.
  Nothing else is exported, nothing else is imported.
- Solid, not React: `createSignal`, `createMemo`, and read a signal where it is drawn, as `seats()`. `Main` runs once.
  Don't destructure props. `<Show>` and `<For>` in place of `&&` and `.map`.
- `Main` gets `{ place, width() }`: `place` is `'message'`, `'context'`, `'dashboard'` or `'page'`, `width()` how wide it
  is, from about 280 on a phone.
- At most 64 KiB. Data that a function gives is read with `iii.call`, never pasted in the file: a paste is old the next
  day. What is yours alone, like a comparison you worked out, goes in the file.

## The engine

- `useCall('orders::by-day', () => ({ weeks: 4 }))` reads when it opens and when what it is given changes.
  `iii.call(fn, payload)` calls from a handler. `useObserve(fn, () => ({}), handler)` hears each call of an event
  function: wherever there is one, observe it and don't read again, by a timer or a button; what comes from a service
  outside, like GitHub, is read at most once a minute, and `useCall` shows the last answer meanwhile.
  `engine::functions::list { "prefix": "orders::" }` shows whether a worker has one, `engine::functions::info` what it
  takes. Only of one that does nothing but tell: `state::on-changed`, `kanban::on-change` and the like, or one with
  `tells_only: true` in its metadata. `http::on-request`, `queue::on-message` and others that make something as they are
  observed are refused.
- List every function in `calls`, and what it observes in `observes`, each by its whole name written out in the file.
  Read their schemas first, and call one once to see what it answers. Not the names in the examples: they are invented.
- By itself a widget only reads. A function that changes something runs from `onPress`, within 5 seconds of the touch, and
  has the permissions of this conversation: what you would be asked about, the person is asked about. Say what a button
  does on the button. A read that is told to do more, like `fresh: true` of `github::*`, needs the touch too.
- `iii.call` fails with an `IiiError`. With the `code` `said_no` the person answered no: draw things as they were and say
  nothing. For any other, draw its `message`.
- A widget has no network, no files and no clipboard. A signal is gone once it is closed: `useKept` keeps one. It never asks for a key, a
  password or an address: that is `secrets::form::ask`, which you call.

## What it looks like

- The app draws the title and the frame. Start with a `Column`, without a title, a `Card` or a padding around everything.
- One thing is large: the number or the state the person came for (`role="display"`), then what explains it in
  `tone="muted"`, then at most one `Button` of `kind="primary"`.
- Colours are names, `tone` and `hue`, and mean something: `success`, `warning`, `danger`. Dark and light come by
  themselves.
- Draw waiting, nothing and failure as well: `fallback` of `<Show>`, one muted line each.
- Words as you would say them to the person, in their language.

## Afterwards

- A mistake comes back with its line and what to do; nothing is shown until it compiles.
- Don't describe the widget in your answer: the person sees it. Say what it doesn't. Don't offer it in another place, the
  Dashboard for example: where it can be kept is the app's to show.
- To change it, `cockpit::widgets::write` with its `widget_id`, the `version` you read and the whole file. The person sees the new one where you wrote it last.
- If it fails on the person's screen you get a message that begins with `[widgets]`.

`cockpit::widgets::guide { "of": ["Chart", "useCall"] }` gives the props and the types; `["components"]`, `["icons"]` and
`["common"]` (what every component takes) list what there is.
