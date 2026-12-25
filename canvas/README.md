# canvas

Screens an agent draws, where a person sees them side by side at their real
size, plays them, points at a place and writes what should change. The notes go
to the agent together, as one message; it draws, answers each one in a line,
and the round is kept: what was asked, what changed, and how it was before.

A screen is a page of HTML that needs nothing from the network, or a picture.
Each canvas is a folder of plain files that you can open, copy and keep under
version control. The screens of this worker, where a canvas is seen, played and
noted, are in the iii app.

## Table of contents

- [Install](#install)
- [Quickstart](#quickstart)
- [A round](#a-round)
- [The agent of a canvas](#the-agent-of-a-canvas)
- [The folder](#the-folder)
- [Pictures, and what looks wrong](#pictures-and-what-looks-wrong)
- [Functions](#functions)
- [Events](#events)
- [Configuration](#configuration)
- [Permissions and safety](#permissions-and-safety)
- [Skills](#skills)
- [From 0.x](#from-0x)
- [Development](#development)

## Install

```bash
iii call compose::add worker=canvas
```

It comes with the `browser` worker, which makes the pictures. On a machine
without Chrome or Chromium, `canvas::pictures` with `{"install": true}` brings
one, as the button in the iii app does.

`harness` and `session-manager` carry the notes to an agent. They aren't
installed with it: without them the canvas still draws, plays and keeps the
notes, and says that nobody hears them.

## Quickstart

Ask an agent of the engine: "draw a checkout in one page on a canvas". Or do by
hand what it does:

```bash
iii call canvas::create title="Checkout in one page"
# { "canvas_id": "checkout-in-one-page-7f3a", "folder": "…", "notes": { … } }

iii call canvas::board::write --json '{
  "canvas_id": "checkout-in-one-page-7f3a",
  "board": "cart",
  "html": "<!doctype html><h1>Cart</h1><a href=\"payment.html\">Pay R$ 84,90</a>"
}'

iii call canvas::look canvas_id=checkout-in-one-page-7f3a
iii call canvas::rounds::finish canvas_id=checkout-in-one-page-7f3a summary="The cart."
```

Open the canvas in the iii app to see it, play it and write notes.

## A round

A round is what was asked, what was answered and what changed.

| State | |
|---|---|
| `sent` | The person sent their notes. Nobody read them yet |
| `drawing` | The agent read them, or began to draw |
| `done` | It ended, with a line from the agent and the list of what changed |
| `stopped` | The canvas went to another agent in the middle |

- One round is open at a time. Notes sent while the agent draws are the next
  one: `canvas::rounds::finish` returns them in `next`, and if the agent ends
  its turn without reading them, it is told then. Two batches never cost two
  turns when one is enough.
- For something asked in the conversation, `canvas::rounds::start` begins a
  round with the person's words. A change nobody announced opens one by itself,
  and it ends when the conversation goes idle.
- `canvas::rounds::finish` is refused once while a note has no answer. Called
  again it ends the round, and the person sees those notes as "Not answered". It
  names in `not_looked_at` the screens that changed after the last
  `canvas::look`.
- **A call whose answer was lost can be made again.** `canvas::notes::add`,
  `canvas::notes::send` and `canvas::hand` take a `request_id` of up to 64
  letters: the same one within a day gets the first answer again and does
  nothing else, also after the worker restarted. For something else it is
  refused, and each canvas remembers the last 2,000. `finish` on a round that is
  done answers with it again (`already`), and `send` with nothing left to send,
  within a minute, with the batch that went (`nothing_new`).
- `canvas::rounds::bring-back` makes the screens as they were after an earlier
  round, all or one of them, as a new round: nothing is lost on the way.

## The agent of a canvas

The conversation that creates a canvas gets its notes. The worker puts one
observer on [`canvas::on-notes`](#events) in that conversation, and each batch
takes one turn.

**No note is lost.** An agent that is busy with something else reads them when
that ends; after ten minutes the round says since when it is busy. If a round is still unread 20 seconds after it was told
and the conversation is idle, the worker puts the observer back if it is gone
and says it once more. If the conversation was deleted, the canvas says so, and
the person gives it to another one with `canvas::hand`: an open conversation, or
a new one on a harness, an account and a model. The new agent is told what the
canvas is for, what was agreed, every round so far and the notes that wait. The
old one can't draw there any more; every other conversation may, and a round
keeps what was there before.

Which conversation is calling comes from the engine. An agent that isn't one of
the harness's own (Claude Code, for example) says it in `session_id`: what
`printenv III_SESSION_ID` prints. An agent with no conversation in this engine
runs `canvas::notes::wait` in the background, which ends when a batch comes.

## The folder

```text
checkout-in-one-page-7f3a/
  canvas.json        title, project, tags, places, sections, who draws it
  boards/cart.html   a live screen
  boards/poster.png  a still one
  assets/            what the pages use, by relative address
  agreed.md          what was decided ("Prices always with R$")
  rounds/004.json    what was asked, answered and changed
  objects/           the bytes of every version, by sha256
  shots/             pictures of the screens; can be deleted
```

The files are the truth. Edit `boards/cart.html` with any tool, or put a new
page in `boards/`, and the canvas sees it at the next call. Pictures, styles,
scripts, JSON and fonts go in `assets/`, by hand or with `assets` in
`canvas::board::write`, which also takes a file of the engine's machine by its
`path`: [from where](#permissions-and-safety) depends on who asks.

A canvas may go to another machine, so nothing new gets a name that Windows keeps
for a device (`con`, `nul`, `aux`, `com1`…), with any extension. A file that has
one already, on a machine where it can, is read and drawn as any other.

Save a screen in the very moment the worker writes it, and nothing is lost: an
edit is made again on what you saved, and a change that was made for an older
version is refused. So is an edit that meets a program that never stops saving,
after a few tries. A whole new screen takes the place, and the bytes of yours
stay in `objects/` until a day after the round, also when the worker is killed
right then: its next start says in the log which they are. What can't be kept
there, over 8 MB or a folder, stays beside its place as `cart.html.found-…`,
and takes no name that is there already.

That is sure of tools that put a new file in the place of the old one, as most
editors do, on a disk where two files can change places or one can have two
names. A tool that empties the file and writes it again can lose the save of
that instant, and so can any tool on a disk with neither, such as FAT.

A round keeps how every screen was when it began and when it ended. What the
agent drew in between can be gone back to until a day after the round, and then
it goes. `canvas::get` says how much the history takes once it is over 500 MB.

**With a full disk everything can still be looked at**: the answers show the
canvas as it was the last time something could be written, and `disk_trouble`
says so. A change is refused with nothing changed, or answers with what is in
place and what isn't. A canvas or a round whose file is broken is listed in
`unreadable`, with the file and what is wrong with it.

In a page, addresses under `assets/` and Google Fonts work (a font that is only
named is drawn in each device's own letters, and `canvas::check` says so), and
`<a href="payment.html">` goes to that screen while it plays. Nothing else is
fetched, ever: `canvas::check` says what won't load.

## Pictures, and what looks wrong

`canvas::look` makes up to six pictures in one call. The harness's own agents
see them in the answer; anybody else gets the `path` of each on the engine's
machine, and the bytes with `"bytes": true`. `canvas::notes::read` does the same
with the place each note points at. With them comes what was measured in the
page:

- what goes past the sides of the frame, words cut or under 11 px, and words
  over other words;
- contrast under 4.5:1, or 3:1 for large text;
- things to press smaller than 44 points, or 32 on a computer's screen, and
  what can't be pressed because something is over it;
- links that lead nowhere, addresses that won't load, errors of the page's
  script.

What is wrong only if nobody meant it is said apart, in `remarks`: a page that
goes on below the screen, a button or a list cut there, a button whose
words aren't in its middle, a lower half with nothing in it.

It is measured in whichever browser the engine's machine has: Chromium 114 or
later does all of it. What another one has no way to check costs only that
check, and `cant_tell` says which it was, beside what only somebody who looks
can tell.

`canvas::check` says the same of up to 40 screens, without the pictures.

When a round ends, the pictures nobody asked for yet are made, one at a time and
only while nobody waits for another: a person waits at most for the one that is
being made. The canvas then opens with all of them, also when the browser isn't
there.

## Functions

`iii call engine::functions::info function_id=canvas::board::write` gives the
schema of any of them.

| Function | What |
|---|---|
| `canvas::create`, `canvas::update`, `canvas::delete` | Start a canvas; its title, project and tags; delete it for good |
| `canvas::list`, `canvas::get`, `canvas::find` | All of them, in a short row each for an agent; one as it is now or after a round; the screens that say some words |
| `canvas::plan` | The screens about to be drawn or changed |
| `canvas::board::write`, `::edit`, `::read` | A whole screen, exact pieces of it, its lines |
| `canvas::board::place`, `::remove` | Places, sizes, titles and sections, or everything in rows with `tidy` |
| `canvas::look`, `canvas::check` | Pictures with what looks wrong; only what looks wrong |
| `canvas::rounds::start`, `::finish`, `::list`, `::get`, `::bring-back` | [Rounds](#a-round) |
| `canvas::notes::add`, `::edit`, `::remove`, `::list`, `::send` | The person's notes |
| `canvas::notes::read`, `::answer`, `::wait` | The agent's side of them |
| `canvas::agreed::read`, `::write` | What was decided |
| `canvas::agents`, `canvas::hand` | Who can take a canvas; give it |
| `canvas::export` | `png`, `html` in one file, a `folder` for a repository, or a `zip` |
| `canvas::pictures` | Whether pictures can be made, and the install of what makes them |
| `canvas::settings`, `canvas::file` | [Settings](#configuration); the bytes the iii app shows |

## Events

Both are private functions to observe; neither is called by anybody else.

| Event | When | Filter on |
|---|---|---|
| `canvas::on-change` | Something of a canvas changed: `canvas`, `boards`, `places`, `round`, `notes`, `agreed`, `agent` or `pictures` | `input.canvas_id`, `input.what` |
| `canvas::on-notes` | Notes wait for the agent. `text` says it in a line, and `read` is the call that reads them | `input.canvas_id` |

```typescript
iii.observe(
  { function_id: 'canvas::on-change', filters: { 'input.what': { $eq: 'round' } } },
  'gallery::refresh',
)
```

## Configuration

The settings are the `canvas` entry of the engine's configuration, and in the
iii app. All but the folder of the canvases take effect at once. A supervisor
gives the entry another id in `III_CONFIG_NAME` (`config_name` in
`worker-compose.yaml`). When that entry is another worker's, nothing is written
in it, and this worker says so and doesn't start. The one called `canvas` is
always this worker's, and under compose so is the one named after this very
container, `<namespace>-<container>`, whoever wrote in it before. It starts with
them whatever is there: a setting with a value it can't use gets its default,
and the log says which.

| Setting | Default | |
|---|---|---|
| `keep_days` | `90` | How long the screens of old rounds can be seen and brought back. The last 20 rounds always can |
| `fetch_google_fonts` | `true` | Fetch the Google fonts a screen asks for, once, and keep them with the canvas |
| `exports_folder` | none | Where `canvas::export` writes when it isn't told where |
| `data_dir` | `data/canvas` | Where the canvases are. Read when the worker starts |

## Permissions and safety

- A page is somebody's script. This worker reads it and never runs it: it runs
  in the iii app's sealed view and in the browser worker's sealed page, where
  nothing reaches the network, a file or another page.
- **Whoever reaches the engine directly is trusted by it.** The harness marks
  the calls of its agents, and an agent outside iii says its conversation in
  `session_id`. A call with neither is taken for the person's: the engine can't
  tell a program on your machine from you. Don't open the engine's port to
  anybody you wouldn't hand the keyboard.
- Deleting, giving a canvas away, changing, removing and sending notes,
  installing the browser and the settings are a person's: the worker refuses
  them to any call that says it is an agent's, whatever the rules say.
- [`iii-permissions.yaml`](iii-permissions.yaml) lets agents draw, look and
  answer, and has no rule for `canvas::export` and `canvas::notes::add`: they
  wait for a person's yes. In the approval gate's mode `full` nothing waits but
  what its settings name. To hold both there too, set
  `always_ask: ["canvas::export", "canvas::notes::add"]` in them.
- A conversation held to a folder draws from the pages and pictures in it, and
  exports into it. One that another conversation started is held to the folders
  of both. **By `path`, one that is held to no folder names only what is in the
  canvas's own folder**, and sends the bytes of anything else. What is in that
  folder counts as the canvas's, also a second name (a hard link) of a file
  elsewhere: who can make one there can read that file anyway.
- `canvas::export` with `to` writes in any folder the engine's user can, for a
  conversation that isn't held to one, and says when a file is there already.
  So the person is asked first, with the folder in the question, and it doesn't
  pass in a pipe.
- In a pipe or a batch of the `fp` worker only what reads a canvas passes: a
  step doesn't say who calls, and would be taken for the person.
- `canvas::export` follows no link, at any level: a link in `to` is refused,
  with the place it leads to. Only the settings' own folder may be behind one.
- What an agent is given of titles, notes and answers says who wrote each. A
  name is one short line in quotes, the rest is quoted line by line, and the
  message that starts a turn has neither: it says which canvas and how many
  notes.
- Each canvas has its limits (300 screens, 500 notes in a round, 8 MB a file),
  and all of them together have none: how much of the disk they take is yours to
  watch.
- The worker's traces carry no payload: a canvas may hold a product before it
  is public.

## Skills

[`skills/SKILL.md`](skills/SKILL.md) is how an agent works with a canvas, and
[`skills/craft.md`](skills/craft.md) how to draw screens worth looking at. With
`iii-directory`, agents read them as `canvas` and `canvas/craft`.

## From 0.x

Version 1.0 is another worker under the same name. The 0.x one drew diagrams:
none of its functions is here, and what it kept is neither read nor deleted.
Settings it left in the engine's configuration stay there, with a warning in the
log at each start: this one doesn't read them, and you can remove them. One that
has a name this version uses too is kept when its value fits, and gets its
default when it doesn't.

## Development

```bash
cargo test
```

Run it against an engine of its own, never the one you work with: this worker
takes the name `canvas` there, and draws in that engine's folder. In an empty
folder, with this in `config.yaml`:

```yaml
workers:
  - name: iii-worker-manager
    config: { host: 127.0.0.1, port: 49200 }
  - name: configuration
```

```bash
iii --config config.yaml
cargo run --manifest-path <this repository>/canvas/Cargo.toml -- --url ws://127.0.0.1:49200
III_URL=ws://127.0.0.1:49200 iii call canvas::list
```

`tests/measure.rs` runs what `canvas::check` measures in a real Chromium, and is
skipped where there is none; `CANVAS_TEST_REQUIRE_CHROMIUM=1` makes it fail
instead, and `CANVAS_TEST_CHROMIUM=<path>` says which to use. `UPDATE_GOLDENS=1 cargo test --test schemas` writes the schemas in
`tests/golden/` again.

`src/share` packs a canvas for another engine, sealed with
[`crates/sealed-package`](../crates/sealed-package), and takes one in. **No
function calls it yet**: nothing leaves an engine or arrives at one. What goes is
a list of fields, in `src/share/wire.rs`; pages, pictures and words go as they
are, with whatever is written in them. A package takes 200 MB at most, and all the
canvases of one sender 5 GB of the disk they arrive on, unless who calls it says
other numbers. What the functions to come have to keep to is at the top of
`src/share/mod.rs`. `cargo test --release --test share_large -- --ignored
--nocapture` measures it with 200 MB.

The screens are in [`native-ui/`](native-ui): `pnpm --dir canvas/native-ui
watch`, and the worker with `III_CANVAS_NATIVE_UI_WATCH=1`.
