# computer

Drive a full desktop on the iii bus. Where the
[browser](https://github.com/iii-hq/workers/tree/main/browser) worker gives an
agent a Chromium tab, `computer` gives it a whole screen: it hands the model a
screenshot, clicks and scrolls at the coordinates it reads off that image, and
types wherever the desktop's focus is. The harness discovers
`computer::*` as functions automatically, so a model sees the screen and acts on
it with no glue, and the console gets a live viewport of whatever the desktop is
doing.

The worker does the one thing no other worker can: capture the screen and move
the cursor. Three drivers sit behind one surface, picked per session:

- **native** (no `endpoint`, no `image`): drive the local machine this worker
  runs on, capture and input injection built in.
- **sandbox** (an `image`): boot a fresh desktop inside an
  [iii-sandbox](https://iii.dev/registry/workers/iii-sandbox) microVM
  and drive it through iii primitives alone (`sandbox::exec` / `sandbox::fs`),
  with no socket into the guest. A fixed virtual display means 1:1 coordinates,
  no HiDPI or multi-monitor ambiguity, and nothing to grant on the host.
- **remote** (an `endpoint`): drive an already-running desktop through the
  executor inside it, over a WebSocket. `computer` connects; that desktop boots
  out of band.

Everything else composes with workers that already exist: run commands and touch
files with the [shell](https://github.com/iii-hq/workers/tree/main/ide)
worker, persist with `state`, schedule with `cron`.

## Install

```bash
iii call compose::add worker=computer
```

To drive a throwaway desktop instead of your own machine, run the sandbox
adapter: the `sandbox-libkrun` worker serves the engine's `sandbox::*` calls in
the microVM the `image` driver runs in. `iii call compose::add worker=iii-sandbox`
installs it. To also name the desktop image, declare it yourself in
`worker-compose.yaml`; an unmarked container is yours, so Compose never removes
it:

```yaml
containers:
  sandbox-libkrun:
    worker: package://sandbox-libkrun
    version: '^0.3'
    config_override:
      auto_install: true
      image_allowlist: [desktop, anthropic]
      custom_images:
        desktop: ghcr.io/trycua/linux:24.04-slim-20261013-36bc520
        # Firefox and LibreOffice; give it computer's sandbox_memory_mb >= 2048.
        anthropic: ghcr.io/anthropics/anthropic-quickstarts:computer-use-demo-latest
```

`sandbox::catalog::list` shows what it can boot. For the image, see
[Sandbox desktop image](#sandbox-desktop-image).

**macOS, native driver only.** Capture and input are permission-gated and macOS
degrades both silently, so the worker checks and fails loud. Grant the app that
runs the worker **Screen Recording** (without it every screenshot is the
wallpaper with all windows stripped) and **Accessibility** (without it clicks and
typing are dropped) in System Settings > Privacy & Security, then restart it. The
sandbox driver needs neither.

**Linux, native driver.** On an X11 session (Xorg or Xvfb) a native session
captures and acts by coordinate like macOS/Windows; coordinates are physical
root pixels. Run a window manager: on a bare X server a click gives no keyboard
focus, so toolkits that wait for focus (egui, Bevy, Slint) ignore typed keys.
On a Wayland desktop (GNOME and KDE default to it) the session is
semantic-only: `sessions::start` reports `coordinates: { supported: false }`,
`screen` is 0x0, screenshots and coordinate actions are refused with
`unsupported_session`, and you read and act by ref. Ref actions need the
AT-SPI bus; when accessibility is off, `semantic.reason` carries a warning
with the command that turns it on for the login session (`gdbus call … IsEnabled
'<true>'`). The worker never runs it itself: it also persists
`toolkit-accessibility=true` in dconf. Chromium/Electron apps also need
`--force-renderer-accessibility`.

## Quickstart

Start a session, look at the screen, click what you see:

```bash
# drive this machine: a bare start picks the native driver when neither
# sandbox_image nor default_endpoint is configured; '{"native": true}' always does
iii call computer::sessions::start --json '{}'
# -> { "session_id": "c1", "endpoint": "native", "os": "macos", "screen": { "width": 1512, "height": 945 }, "semantic": { "supported": true } }

# see the screen: an image block the vision model renders inline
iii call computer::screenshot --json '{"session_id":"c1"}'

# click a pixel read off that screenshot (top-left origin)
iii call computer::act --json '{"session_id":"c1","action":"click","x":640,"y":360}'

iii call computer::sessions::stop --json '{"session_id":"c1"}'
```

Swap the first call for `{"image":"desktop"}` to boot a sandboxed Linux desktop
instead (see [Sandbox desktop image](#sandbox-desktop-image)), or
`{"endpoint":"ws://host:8000"}` to drive a remote one. Everything after that call
is identical: the session id is the only handle.

The same from a sibling worker:

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let started = iii
        .call(CallRequest {
            function_id: "computer::sessions::start".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await?;
    let session_id = started["session_id"].as_str().unwrap();

    iii.call(CallRequest {
        function_id: "computer::act".into(),
        payload: json!({ "session_id": session_id, "action": "click", "x": 640, "y": 360 }),
        action: None,
        timeout_ms: Some(10_000),
    })
    .await?;

    Ok(())
}
```

The rest of the surface: `computer::act` — pointer actions addressed by
coordinate (click, right_click, double_click, move, drag, scroll) and keyboard
actions that land wherever the desktop's focus is (`type` with `text`,
`press` / `hotkey` with `keys`, e.g. `["cmd","c"]`); a finger's drag scrolls
with `scroll_px: [x, y]`, in pixels of the screen, instead of `scroll_x` /
`scroll_y` —
`computer::observe` (a screenshot and, with `include_a11y`, an app's
accessibility tree), `computer::find`, `computer::displays`,
`computer::sessions::list` and `computer::sessions::stop`.

For commands and files, mind which machine you mean: on a native session the
desktop IS this host, so the
[shell](https://github.com/iii-hq/workers/tree/main/ide) worker is the right
tool. A sandboxed desktop is reached with `sandbox::exec` / `sandbox::fs`, and
a remote one through its own guest executor — `shell` would run on the host
instead, which is a different machine entirely.

On a native session the worker also acts **by element**:
`computer::observe { include_a11y: true, include_image: false }` or
`computer::find { selector: "button[name='Save']" }` return lines carrying
`[ref=…]`, and `computer::act { action: "invoke" | "set_value" | "toggle" |
"select", ref }` acts on that element through the OS accessibility API — the
worker moves no mouse, sends no keys and sets no focus. The effect is not
verified; confirm with another `find`. Refs live until an `observe` with
`include_a11y` or a `find` with matches replaces them, any coordinate or
keyboard action (`type`, `press`, `hotkey`, console input included) runs on
any native session (they share the desktop), a timed-out, cancelled or
crashed accessibility call resets the session's executor, or the session
stops or the worker restarts. macOS needs Accessibility **and** Screen
Recording for the process running the worker. On Windows a password field's
value is hidden only when its name looks like a password (or the app itself
masks it): xa11y does not expose UIA's `IsPassword`. On Linux a password field
is recognised by its AT-SPI role, whatever its name. Remote and sandbox
sessions stay coordinate-only.

`computer::run { app_name, goal, inputs }` drives one app toward a goal in a
single call: each step, the [judge](https://github.com/iii-hq/workers/tree/main/judge)
worker picks the next element and operation from the tree, the worker picks
the verb and acts by ref, and the run returns a status, its steps and the
tree with live refs. Text comes only from `inputs`, keyed by field label.
Without a judge worker it returns `judge_unavailable` and the tree; with a
dialog already open it returns `blocked` and touches nothing. The judge
it asks is `judge_provider` in this worker's configuration when set, else the
calling session's pick, else the judge hub's default. A run that stops at a
field no input was given for returns `needs_text`, and the person can answer
it in the [native app](#native-app): the answer starts the run again from
where the screen is, with the inputs it had.

## What is typed stays private

What `computer::act` types (`text`, and the characters among `keys`) and the
`inputs` of `computer::run` go to the desktop. This worker puts them in no
observer, trace, log, error or journal: those tell how many characters were
typed, never which.

**The `goal` of `computer::run` and the text of the app's window go to a model**,
through the [judge](https://github.com/iii-hq/workers/tree/main/judge), once per
step. Whoever runs that model gets them, and the judge's calls are in the
engine's traces. A field that is a password shows only that it is filled; any
other field shows its value there, one filled from `inputs` too.

**`computer::act` can no longer be observed.** Who observes it is refused with
`NOT_OBSERVABLE`, as with `computer::run`: an observer received every text
typed, passwords included. Observe
[`computer::on-acted`](#observable-functions) instead, which tells the action,
where, for which conversation, and whether the screen changed.

What else this does not cover:

- **On an iPhone or iPad**, the app's screens run in the `ui-runtime` worker,
  and what a person writes in them passes through it. A `ui-runtime` that keeps
  the payloads of its calls in the engine's traces keeps that text too, for as
  long as the engine keeps traces.
- A remote desktop at a `ws://` address, or at a bare `host:port`, gets
  everything without encryption: whoever is on that network can read it. The app
  says so where one types.
- Traces recorded by an older version of this worker keep what they hold, a chat
  keeps the arguments its agent called with, and a picture of the screen shows
  what the screen shows.

An address with credentials (`wss://user:password@host`, `?token=…`) is told
without them everywhere: `computer::sessions::list`, the journal, errors. They
stay in this process, so such a session is not opened again when the worker
restarts.

## Console

The worker ships its own console page (page `computer`): a session rail, a live
viewport fed by the live screencast, and click / type / scroll forwarding
straight into the desktop. With no desktop open (or after + in the rail) the
page shows a launcher: this machine, a sandbox picked from iii-sandbox's
catalog, or a remote endpoint. It is injected into any running console at
registration time — nothing to install, nothing to rebuild. Every `computer::*`
call in chat and traces renders through the same asset.

On a phone or tablet the viewport takes touch, in one of two modes picked
in the status bar (Touch | Trackpad; the choice is kept in this browser, and
without one a picture drawn under half its real size starts in Trackpad).
Touch: the picture is the desktop; tap to click (at once), tap twice to
double-click, press and hold (or tap with two fingers) to right-click, drag
with one finger, and scroll with two. Trackpad: the whole pane is a
trackpad and a drawn pointer shows where the next action lands; slide to
move it (a fast slide goes further; the desktop's own pointer follows at the
next action, so a slide never interrupts an agent's run), tap to click, tap
twice to double-click, tap with two fingers to right-click, hold then slide
to drag, and scroll with two fingers. The picture sits at the top with the
pad below it; in landscape, with no room below, the picture itself is the
pad.
In both, a pinch zooms the picture (up to 4×, back with Fit in the status
bar) to reach small targets; taps still land where they look, and on a
trackpad the zoomed picture follows the pointer. A desktop that takes no
screenshots (a Linux desktop on Wayland, semantic only) says so instead of
waiting for a picture. The keyboard button in the status bar opens the soft
keyboard, and what you type there goes to the desktop. On a narrow pane the
session list opens each desktop with one tap, and Stop sits in the open
desktop's header (at every width); stopping a sandbox, which throws its
desktop away, asks first. While the console's connection is down the viewport
says so and sends nothing, and a browser tab in the background (or a locked
phone) stops the screencast until it is shown again.

When an agent drives a session (`computer::act`, `computer::run`), a live
preview of it floats in a corner of the console, like the browser's and the
iOS simulator's: drag it, pinch or double-click to resize, tap to fan several
out, expand to open the page. A hidden card stays hidden while the agent keeps
acting, until two quiet minutes pass or a new `computer::run` starts. Nothing
pops for a session the page already shows in that window, or one without a
picture (Wayland).

## Who has the wheel

A person who opens a computer in the iii app can take the wheel
(`computer::sessions::hold`). Until it is given back, **only they act there**:
`computer::act` and `computer::run` without the wheel are refused with `busy: a
person has the wheel of this computer`, be it an agent, a script, the console or
another person. Nobody else reads the screen either: `computer::screenshot`,
`computer::observe` and `computer::find` are refused alike, since what a person
does there, and what they type, is not for an agent. The live picture stays:
another person may watch, a conversation gets none, nor may an agent observe
`computer::on-frame-event` (`NOT_FOR_AGENTS`). The kept pictures of what was
done are for people too, then and later: a conversation that asks
`computer::journal::picture` is refused.

An act under way when the wheel is taken ends first (or 5 seconds pass), and
those behind it are refused.
Whoever has the wheel says so with the `holder` of each act, a word their app
made up; from a conversation not even that word passes. It tells one
device from another and is no password: whoever may observe
`computer::sessions::hold` can read it. `computer::run` is refused for the holder
too: nothing acts by itself while a person drives.

**The wheel is of the desktop, not of the session.** Every session on the same
screen shares it: all the native ones, those of one sandbox, and those of one
remote address, however it is written. Two names that lead to one remote machine
count as two desktops, since one door can have several behind it. Its bare IP
address is the desktop of the one name that is open; with two names open, or by
a second name once the number has one, nobody can tell whose wheel it shares,
and `computer::sessions::start` refuses it and says which to close.

The hold ends by itself: at most 60 seconds, renewed while the screen that took
it is open. The app gives it back when its person closes the page or the computer.
So does the end of the last session on that screen, whoever ends it; with
another one still open there it lasts the 30 seconds it was last asked for, and
as long after an app that went away without a word. A device that was away does not
take it back: it renews only what is still its own (`renew`), and otherwise asks
the person. `computer::sessions::list` says that it is taken (and `yours`, for
the `holder` who asks), and `computer::on-session-changed` when that changes.
The console has no way to take the wheel: from there, use the iii app or
`iii call computer::sessions::hold`.

**It keeps out agents of a chat, not programs on this machine.** The engine says
for which conversation a call is made, also one that an agent's observer makes,
and none of those takes the wheel, watches while a person drives, answers for a
person or ends a run that is not its own. A call without a conversation is taken
for a person's: the engine doesn't tell the iii app from a terminal, and what a
caller says of itself proves nothing. So whatever can run `iii call` here, an
agent with a shell too, can watch, take the wheel over, answer a question and
stop a run, as it can already do whatever the person can on this machine. That
is why the app says "Something else took control" and never that it was
somebody, and why it says under the field to type in, before anything is typed,
that a program on the computer that runs iii can still watch.
Nor does the wheel stop whoever reaches the desktop another way: its own mouse,
a shell on that machine or another `computer` worker.

### The shape of the phone

A desktop of 1280 × 800 on a phone held upright is a strip with small words. So
a sandbox takes the shape of the screen it is driven from: the app calls
`computer::resize` with the size its picture has there, and the worker changes
the resolution of the sandbox to that shape, at least 784 pixels on the shorter
side, so that a page still has its room; a wide view gets about 1280 pixels across
and at least 600 down, so that its words can be read. It happens again when the phone is
turned, and not when its keyboard opens.

- **Only whoever has the wheel** may ask for it, never a conversation.
- **It gets its own size back** when they give the wheel back, when their hold
  ends without a word, and when somebody else takes it. An agent finds the size
  it knew.
- **Whoever wants the desktop's own shape** turns "Fit it to this screen" off in
  the menu; that phone remembers it.
- `resizable` in `computer::sessions::list` says which ones can. Those are the
  sandboxes whose image has `xrandr`; a real machine and a remote one keep their
  size.

### What a tap lands on

A phone's picture is a little late, and a dialog can open while the finger is
on its way. So the app sends each tap with the picture it was made on
(`seen_frame` of `computer::act`), and the worker looks at the place under the
finger, about a twentieth of the screen's height, right before it clicks:

- **It looks the same**: the click goes, however old the picture is and
  whatever moved elsewhere: a clock, a film beside the button, a caret that is a
  thin line.
- **It looks different** (a dialog, a page that moved, a block cursor that
  blinks under the finger): nothing is clicked, and the call fails with
  `screen_changed`. The app says "The screen changed, nothing was clicked" and
  shows the new picture.
- **It keeps looking different**: "This keeps moving. Tap again: it clicks unless
  something new appeared". The next tap there passes, once, on what that place has
  shown since then or in the 2 s before, up to 0.3 s before the tap: another step
  of the same spinner. A page or a dialog that came in its place is refused as
  changed, and so is one from earlier, which a dialog that closes uncovers again.
  A film that never shows the same again hardly ever takes such a tap: pause it
  with the app's Space key. The app shows the same words once in 5
  seconds, so this is said again only when it is read again: until then a tap
  there is refused like any other.
- **The screen has another size** than the picture, because it was turned or its
  resolution changed: nothing is clicked or scrolled.
- **It appeared less than 0.3 s before the tap**: nobody goes for what they
  have just been shown, so the picture before it counts.
- **The picture is gone** (older than 10 s and replaced since, or from before
  the worker restarted): nothing is clicked either.

The second tap of a double tap is held to the same: it goes on when the first
one only gave the place other colours, as a selected file has. Two taps that
arrive together were held up by the network: the first one gets the time to show
what it did, and the second is judged by that.

What is left: what appears after the look is clicked unseen, and a look takes
time, about 25 ms for a screen of 1280 × 800 and twice that for 1920 × 1080. Where
it takes over 50 ms, as in 4K, a picture up to 0.1 s old counts in its place.

Keys and typed text have no place: they go to whatever has the focus, as those
of a keyboard do. An agent sends no `seen_frame`; it aims in the pixels of its
last screenshot, and is refused with `screen_changed` when the screen has another
size since.

## The journal

The worker remembers what was done on each computer: the action, where, for
which conversation, and whether the screen changed; of typed text, only how
many characters. `computer::journal::list` answers it, and the native app shows
it. It keeps 7 days (`journal_days`), in files under `data_dir` that only the
worker's user can read (0600).

With each action go a picture from before it and one from after it
(`computer::journal::picture`). **They stay in memory**, 64 MB of them, and are
gone when the worker stops. Only when somebody turns on "Keep for 3 days" in
the native app (`computer::journal::keep`, or `journal_picture_days` in the
configuration) are they written to disk, in the same folder, for that many days
and at most `journal_picture_mb`; turned off again, those files are deleted.

A phone keeps a copy of the kept pictures it has shown, for up to 7 days.
Clearing or turning off the journal does not reach those copies: they last
until their days pass.

`journal: false` remembers nothing, and deletes what there is.

**Whether the screen changed** is told by comparing the picture from right
before the act with those up to 2 s after it. Any difference counts, however far
from the finger, but for what was moving by itself before the act and moves on: a
clock, a spinner, a film. Where that leaves nothing to go by, because the act was
made on what moves, most of the screen does, or the next act came too soon,
`changed` is absent and `unsure` says why.

## SnapShots

Press both Shift keys in any app on this Mac, and a picture of its front window
lands in the draft of the chat you used last. You write your question and send
it; nothing is sent by itself. It is off until you turn on **SnapShots** in the
worker's settings, where you can also pick Control, Option or Command.

- **Only that window**, never the whole screen. A larger one is scaled down to
  2560 × 1600. When it shows a dialog, the dialog alone.
- **macOS asks for Screen Recording** the first time. The worker sees which
  modifier keys are down and how many keys were typed, never which keys, so it
  needs no Input Monitoring. Two capitals typed with one Shift after the other
  don't count as the shortcut.
- **Its text**, if you turn that on too: a text file beside the picture, with
  what the window says to a screen reader. Password fields are left out, and so
  is the whole text when it can't be told which window it belongs to. It needs
  Accessibility; without it the picture comes alone. A picture shows what the
  window shows.
- **The apps of known password managers are never captured**, nor are the apps
  you name in the settings, nor a window whose app forbids pictures of it.
  Passwords shown elsewhere, such as in a browser's settings, are not known to
  be some.
- **When none can be taken** you hear macOS's error sound, and a notification
  says why. macOS lists it under Script Editor, and shows it if you allow that
  one to notify.
- **One console page gets it**, the one you used last. With none open it waits
  in the worker's memory, and lands in the draft of the next page you open.
  After an hour, or when the worker restarts, it is gone.
- **No agent can take one, or get one here.** Every `computer::snapshots::*`
  function and the event `computer::on-snapshot` refuse conversations. The
  functions also refuse calls through an observer, and by workers that call for
  others, such as `code-runner`, `mcp-server` and `queue`, and one that iii
  gives no name for. As everywhere in this worker, another program that connects
  to iii by itself counts as a person: iii tells no app from a script. In the
  draft it stays yours until you send it, as [any
  draft](../session-manager/README.md) does; from then on agents read it like
  any other attachment.

### Into another worker

A worker can take SnapShots too, such as one for bug reports. While there is
one, the console asks **Where should this SnapShot go?** each time: into the
chat, to that worker, or nowhere. Without one nobody is asked. Only the person
chooses, and nothing goes to a worker before that. Whoever closes or reloads the
page before they choose has to take it again.

A worker says that it takes them in the metadata of a function:

```js
// import { writeFile } from 'node:fs/promises'
const coming = new Map()
iii.registerFunction(
  'bugs::snapshot',
  async ({ id, app, title, mime, size, offset, data, text }) => {
    const parts = offset === 0 ? [] : coming.get(id)
    if (!parts) throw new Error('the first part is missing')
    parts.push(Buffer.from(data, 'base64'))
    coming.set(id, parts)
    if (offset + parts.at(-1).length < size) return {}
    coming.delete(id)
    // Named by its id: one that comes twice is one file.
    await writeFile(`bug-${id.replace(/[^\w-]/g, '')}.${mime === 'image/jpeg' ? 'jpg' : 'png'}`, Buffer.concat(parts))
    return {}
  },
  { description: 'Take a SnapShot for a bug report', metadata: { snapshot_receiver: { title: 'Bug reports' } } },
)
```

It is called once for each 512 KiB of the picture, in order, with the same `id`;
when the person tries again after an error, from `offset` 0. The same `id` is the
same SnapShot: a second one can only mean that the first answer got lost, so take
it as the same one. `text` comes only when the person turned that on. What the
function throws is shown to them.

### For pages

Pages use `waiting`, `claim { id, used_ms_ago }`, `read { id, claim, offset }`
with the `claim` of the answer, and `done { id }`. SnapShots need the worker on
the Mac itself, and the web console: the iii app has no way yet to get a file
into its draft. Windows and Linux can't take them for now.

## Configuration

Stored in the `configuration` worker under the `computer` key; every field is
editable live from the console. The screencast rate applies to running
sessions; everything a driver is built with — endpoint, OS label, timeouts,
capture limits, and the sandbox display and network settings — is read at
`sessions::start`, so a change reaches sessions started after it.

```yaml
computer:
  default_endpoint: ''      # guest-executor endpoint for a remote desktop; empty = drive the local machine
  os: linux                 # guest OS label recorded on sessions
  max_sessions: 2           # concurrent desktop connections
  idle_stop_ms: 300000      # stop sessions idle this long; 0 disables
  screencast_fps: 15        # live-view frame rate cap
  max_screenshot_dimension: 1280 # downscale screenshots/frames to this longest edge (native, remote; a sandbox is its display size)
  screenshot_quality: 70    # JPEG quality 1-100 (native, sandbox, remote)
  command_timeout_ms: 120000 # timeout for each driver action (fixed at connect)
  connect_timeout_ms: 15000  # driver connect timeout at session start
  sandbox_image: ''          # a name in iii-sandbox's catalog (custom_images) a bare sessions::start boots; empty = name it per call
  sandbox_width: 1280        # sandbox virtual display width; a person who drives it may change it meanwhile
  sandbox_height: 800        # sandbox virtual display height
  sandbox_network: true      # give the sandboxed desktop network access; false keeps it offline
  sandbox_memory_mb: 2048    # RAM of the sandbox VM; 0 = iii-sandbox's default (512); a browser needs ~2048
  sandbox_cpus: 2            # vCPUs of the sandbox VM; 0 = iii-sandbox's default (1)
  sandbox_idle_timeout_secs: 86400 # idle_timeout_secs for sandbox::create; kept high, the worker owns teardown
  screen_capture_preflight: true # macOS: ask for Screen Recording at native start, fail loud if denied
  judge_provider: ''         # judge-<provider> computer::run asks (clef, decider, typesafe…); empty = the session's pick, then the judge default
  journal: true              # remember what was done on each computer; false deletes it and takes no pictures
  journal_days: 7            # days the actions are kept (1-90)
  journal_picture_days: 0    # days the before/after pictures are kept on disk (0-30); 0 = in memory only
  journal_picture_mb: 512    # most those pictures take on disk; the oldest leave first
  data_dir: ./data/computer  # the journal's folder, relative to the project or absolute; read when the worker starts
  snapshots: false           # a shortcut in any Mac app puts a picture of its front window into your chat's draft
  snapshots_shortcut: shift  # the key to press on both sides at once: shift, control, option or command
  snapshots_text: false      # add what the window says as a text file, without its password fields
  snapshots_never: []        # more apps none is taken of, by name; password managers never are
```

## Sandbox desktop image

The sandbox driver runs `Xvfb`, `xdpyinfo`, `setsid`, `pgrep`, `xdotool`,
ImageMagick's `import` and `base64` inside the guest, then the image's own
desktop, the first it has: XFCE (`startxfce4`), mutter with a `tint2` panel, or
`openbox`. An image with none shows a black screen and frameless windows. Any
image with those tools, for arm64 (Apple Silicon) and amd64, works as is. With
`xrandr` too (Debian's `x11-xserver-utils`), the desktop takes [the shape of the
phone](#the-shape-of-the-phone) it is driven from; without it, it keeps its size:

- **Ready to use, nothing to build:** [`ghcr.io/trycua/linux:24.04-slim-20261013-36bc520`](https://github.com/trycua/cua)
  (MIT, about 490 MB, both architectures; pin a dated tag, `24.04-slim` moves).
  It boots into XFCE (panel, dock with a terminal, files and a browser).
  Verified with a sandbox session that opens a window and closes it by a click.
- **With a browser:** [`ghcr.io/anthropics/anthropic-quickstarts:computer-use-demo-latest`](https://github.com/anthropics/claude-quickstarts/tree/main/computer-use-demo)
  (MIT, about 2.9 GB unpacked) adds Firefox, LibreOffice and xcalc, and boots
  into mutter with its own tint2 launcher panel. Firefox is OOM-killed at iii-sandbox's 512 MB: keep
  `sandbox_memory_mb` at 2048 or more. Verified on Apple Silicon with xcalc
  driven by clicks and Firefox navigated by typing a URL; the first boot pulls
  the image (about 90 s), later ones take under a second.

Register the image as the `desktop` entry of `custom_images` (see
[Install](#install)), then start a session with `{ "image": "desktop" }`.
In the console, the computer worker's settings (Sandbox desktop) pick the
default image among iii-sandbox's `custom_images`, shown as `name — OCI ref`,
and size the VM (memory, CPUs); a new OCI image goes into `custom_images`
first, since iii-sandbox only boots names from its catalog.
iii-sandbox boots on macOS Apple Silicon (libkrun) and Linux (`/dev/kvm`).

## Native app

The worker publishes a native app for the iii app, `computer::native-ui`: a
bundle built from [`native-ui/`](native-ui) by `build.rs`, embedded in the
binary. It needs catalogue 6 of the app's components; an older iii app says it
needs a newer one.

- **Every screen**: the computer in use, large, a picture every 2 seconds, with what was last done on it
  and by whom, the others under it, and what was done on all of them. The ones
  that need the person come with a word about why: a task that asks for a text,
  or clicks that change nothing.
- **One computer**: its screen live, with the last action marked where it was
  made, and the actions as they come.
- **In control** (at the wheel): a tap clicks, a drag scrolls or moves the enlarged picture,
  and there are keys (Space pauses a film) and a field to type with; held upright
  or sideways. A sandbox takes [the shape of the phone](#the-shape-of-the-phone).
  Taking it over from something else asks first and says what that does. A tap that
  finds something else than the person saw clicks nothing: see [What a tap lands
  on](#what-a-tap-lands-on).
- **The trackpad**: one button makes a trackpad of the picture, which takes no
  room of its own: a drag moves the pointer, a tap anywhere clicks where the
  pointer is, and a finger held still right-clicks there. A slow finger is exact, a
  fast one goes further, and an enlarged picture goes along. What is under the
  pointer lights up once it rests. A second press goes back to touching the
  screen itself, which is also how one scrolls; the phone remembers which it was.
- **The keys**: one button puts them away, and the picture has their room; the
  phone remembers it. On a short screen, as a closed foldable's, they start away. Which keys there are, and in what order, is the person's:
  they take some away, drag them, and add their own (`ctrl+shift+t`).
- **What it did**: each action with the picture from before and from after it,
  and the part of the screen it touched. On a wide window, the last 24 hours as
  a lane per computer.
- **A task**: a goal and an app for `computer::run`, its steps, and the
  question it stops at.
- **Open a computer**: this machine, which it says is the real one, a sandbox, or
  a desktop by its address. It starts at this machine, and at a sandbox once that
  is open.
- **Widgets for Home**: the computer in use, who needs you, what they did,
  every computer, and the last 5 minutes.

On a wide window the computers, one of them and the actions stand side by side.
The app follows `computer::on-acted`, `computer::on-session-*` and the frames
of the screen it shows, while it is on screen. A widget reads a picture a
minute at most. Functions an older worker doesn't have hide their controls.

For hot reload, run `pnpm --dir computer/native-ui watch` and start the worker
with `III_COMPUTER_NATIVE_UI_WATCH=1`. Its tests (`pnpm --dir
computer/native-ui test`) run the bundle against a fake worker. How a worker
ships such an app is in [`docs/sops/native-ui.md`](../docs/sops/native-ui.md).

## Observable functions

Sibling workers (and the console page) observe session activity instead of
polling. Each event is a call of a private function whose handler returns the
event: only this worker calls them, anyone may observe them. A function
nobody observes costs nothing: the event is never built.

| Function | Args | Delivery | Event |
|---|---|---|---|
| `computer::on-session-started` | none; filter on `input.session_id` | iii's default | `{ session_id, endpoint, os, screen, timestamp }` when a session connected and is ready |
| `computer::on-session-stopped` | none; filter on `input.session_id` | iii's default | `{ session_id, reason: "stopped" \| "idle", timestamp }` when a session ended |
| `computer::on-activity` | none; filter on `input.session_id` | iii's default | `{ session_id, function, conversation?, timestamp }` when a `computer::act` call reached a session, or a `computer::run` started on it |
| `computer::on-acted` | none; filter on `input.session_id` | iii's default | one action: `{ id, session_id, computer, function, action, x?, y?, characters?, keys?, conversation?, run?, before?, after?, ok, settled, changed?, unsure?, timestamp, … }`. Told twice with the same `id`: as it lands, and once the screen settled (`settled: true`, with `changed`). What to observe instead of `computer::act` |
| `computer::on-session-changed` | none; filter on `input.session_id` | iii's default | `{ session_id, what: "hold" \| "run" \| "name" \| "screen", timestamp }` when what `computer::sessions::list` tells of it changed |
| `computer::on-pointer` | none; filter on `input.session_id` | iii's default | `{ session_id, x, y, width, height, moves, timestamp }`: where the pointer is, in pixels of a screen of that size, while a person uses the live picture as a trackpad; up to 30 a second, and the one with more `moves` is the newer. An agent's observer is refused (`NOT_FOR_AGENTS`) |
| `computer::on-snapshot` | none | iii's default | `{ event_id, id, timestamp }` when a person took a [SnapShot](#snapshots). For the page that puts it into a draft; an agent's observer is refused (`NOT_FOR_AGENTS`) |
| `computer::on-frame-changed` | `{ session_id }` (required) | the worker's own, below | `{ session_id, epoch, frame_seq, change, width, height, mime?, bytes?, timestamp }` |
| `computer::on-frame-event` | `{ session_id }` (required) | the worker's own, below | `{ session_id, epoch, frame_seq, frame, mime, width, height, timestamp }`: each new frame with the picture inside (base64), for a viewer that wants no second call |

```ts
// each target receives the Observed envelope; the event is its `output`

// every session that ends
iii.observe(
  { function_id: 'computer::on-session-stopped', capture: ['output'] },
  'my-worker::on-desktop-gone',
)

// what happens on one session
iii.observe(
  {
    function_id: 'computer::on-activity',
    filters: { 'input.session_id': { $eq: 'c1' } },
    capture: ['output'],
  },
  'my-worker::on-desktop-activity',
)
```

## Live screen

`computer::screencast::start` / `stop`, `computer::frame` and the observable
function `computer::on-frame-changed` drive the live viewport. The worker
captures at `screencast_fps` and keeps only the newest frame per session in
memory (no history). After each frame that differs from the last it calls
`computer::on-frame-changed` with a small, image-free notification; the viewer
reads the frame with `computer::frame` (notify, then fetch), so the console and
any number of watchers follow the desktop without polling, and a slow watcher
skips frames instead of queueing them. `computer::on-frame-event` works the same
way with the picture inside: the newest one, added as the delivery goes out. A
still screen sends nothing (the
capture goes on, so a change the desktop makes by itself shows within a
frame), and each `computer::act` asks for a capture right after it, so the
result of a click shows without waiting for the next tick.

Each viewer (the page, a corner preview, in any console window) calls `start`
when it opens and `stop` when it closes; the capture runs while one remains,
and one nobody follows any more (a window closed without a `stop`) stops by
itself after 10 seconds. A viewer that may vanish without a word (a phone)
gives itself an id and a lease instead (`viewer_id`, `lease_ms`): it renews it
while it watches, and the capture stops once the last lease ran out.

`computer::on-frame-changed` is called when a new frame was stored
(`change: "updated"`), or when the frame was dropped because the screencast or
session stopped (`change: "cleared"`). Its args `{ "session_id": "..." }` are
**required** (a viewer follows one desktop), and the worker delivers each
change itself:

- a change goes only to the observers of its session;
- each observer has one delivery slot: one call through the observer whose
  answer it waits for (5 s at most) and one pending notification, which a newer
  one replaces, so a slow viewer skips frames and never queues them;
- what a viewer didn't answer in time goes again after half a second, or the
  newer one that came meanwhile, then after twice as long each time, up to 8
  seconds: one that was away for a moment gets the screen as it is, also when it
  no longer changes. The same frame goes 6 times at most, and not again once it
  was answered, be it up to 30 s late. An agent's observer is told once, answered
  or not;
- an observer's filters apply as usual; its target receives the notification
  itself, and the caller gets `{ offered }`, the number of observers it was
  offered to;
- at most 64 observers, of both functions together, 16 of them agents'; the
  next one is rejected with `OBSERVER_LIMIT`, one of a session that is not open
  with `UNKNOWN_SESSION`, and a blank `session_id` with `INVALID_ARGS`.

```ts
iii.observe(
  { function_id: 'computer::on-frame-changed', args: { session_id: 'c1' } },
  'my-worker::on-frame',
)
```

Order frames by `(epoch, frame_seq)`; `epoch` changes when the worker restarts
or restores the session, and `frame_seq` goes on from it, so a number is never
used twice. Observe first, then read `computer::frame` once for
the current frame; read it again after each notification (pass `since_frame`
to skip an unchanged image) and after a reconnect. These are internal console
plumbing rather than agent surface, and stay out of agent function lists.
