# A widget in the Context

A widget with `places: ["context"]`. It stays in the pane beside this conversation, and in no other one. Write it when the
person will want to look at something again while you work together: how far a run is, what was decided, which causes are
ruled out, numbers to try. What is read once is an answer, in your message.

Bring the one there is up to date before you make another. Eight are there at most.

## Keeping it up to date

- `const data = useData<T>()`: `data()` is what was pushed last, `undefined` until some was: draw that too. So write the
  widget once, to draw `data`, and then push: other numbers are no new version.
- `cockpit::widgets::push { "widget_id", "data": … }` from you, each time that something changes. `data` is any JSON up to
  32 KiB, and is replaced whole. What you leave out stays, and `null` takes it away.
- The app says three things by itself around the widget, also where it isn't drawn, so don't draw them: `line`, up to 120
  characters of plain text with what matters now; `progress: { "done", "all" }`, whole numbers; and `state`.
- `state` is for what goes on and ends: `"running"`, `"done"` or `"failed"`. Say none for what was decided or found: it
  isn't late an hour from now. While it is running the person reads "No news since …" when nothing came for `within_s`
  seconds: 120, unless you say from 10 to 3600. Say it where a step is longer.
- A push starts no turn and is no message. To know how it stands, `cockpit::widgets::read`.
- `calls` and `observes` keep a widget up to date without you, where a worker has what it shows.
- The person may take it out of the Context, or there was no room: `cockpit::widgets::write` and `cockpit::widgets::read`
  say so. Then go on without one.

## From a script

For a file that uses `useData`, `cockpit::widgets::write` answers with `push`: two commands with both ids written out. Keep
the ids, for a script doesn't know its conversation.

- `one` is for one state: add `--json '{"line":"Built"}'` to it. Without its `--no-follow` a `while read` loop around it
  ends after one round.
- `many` is for what goes on: one call that stays open, and reads a state as JSON in each line of its `stdin`. A line that
  is wrong is refused alone, and the answer at the end says how many were, the first of them, and why. With a state in the
  command it takes that one and reads nothing.

**The work never waits for its widget and never fails by it.** What it says goes to something beside it that has the last
state alone, calls again when the call ended, and then sends that one first. So each state is whole, and each call has a
`--timeout-ms`, or it waits for ever once the engine started again. The two scripts below do that. Put yours in a file and
run the file.

In Codex a command in the sandbox doesn't reach the engine. Start the script outside of it, which the person is asked
about. When they say no, run the work without the widget and say so.

## What the person sets in it

`useKept(name, initial, may?)` is `createSignal` under a name, kept on the person's device: it is there when they open the
pane again, and in the next version. What no longer has the shape of `initial` is left out, and so is what `may` says no
to. 16 names and 8 KiB for a widget. Never a password or a key.

No function gives you what they set. Draw it in words that they can say to you, like "25% off, sells at $33.75", and
don't tell them that you see it.
