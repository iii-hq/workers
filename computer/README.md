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
`press` / `hotkey` with `keys`, e.g. `["cmd","c"]`) —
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
calling session's pick, else the judge hub's default. `computer::run` cannot
be observed (`NOT_OBSERVABLE`): its `inputs` carry what is typed into fields,
passwords included.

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
  sandbox_width: 1280        # sandbox virtual display width
  sandbox_height: 800        # sandbox virtual display height
  sandbox_network: true      # give the sandboxed desktop network access; false keeps it offline
  sandbox_memory_mb: 2048    # RAM of the sandbox VM; 0 = iii-sandbox's default (512); a browser needs ~2048
  sandbox_cpus: 2            # vCPUs of the sandbox VM; 0 = iii-sandbox's default (1)
  sandbox_idle_timeout_secs: 86400 # idle_timeout_secs for sandbox::create; kept high, the worker owns teardown
  screen_capture_preflight: true # macOS: ask for Screen Recording at native start, fail loud if denied
  judge_provider: ''         # judge-<provider> computer::run asks (clef, decider, typesafe…); empty = the session's pick, then the judge default
```

## Sandbox desktop image

The sandbox driver runs `Xvfb`, `xdpyinfo`, `setsid`, `pgrep`, `xdotool`,
ImageMagick's `import` and `base64` inside the guest, `xrandr` when the image
has it (without it the display keeps one size), then the image's own
desktop, the first it has: XFCE (`startxfce4`), mutter with a `tint2` panel, or
`openbox`. An image with none shows a black screen and frameless windows. Any
image with those tools, for arm64 (Apple Silicon) and amd64, works as is:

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

## Observable functions

Sibling workers (and the console page) observe session activity instead of
polling. Each event is a call of a private function whose handler returns the
event: only this worker calls them, anyone may observe them. A function
nobody observes costs nothing: the event is never built.

| Function | Args | Delivery | Event |
|---|---|---|---|
| `computer::on-session-started` | none; filter on `input.session_id` | iii's default | `{ session_id, endpoint, os, screen, timestamp }` when a session connected and is ready |
| `computer::on-session-stopped` | none; filter on `input.session_id` | iii's default | `{ session_id, reason: "stopped" \| "idle", timestamp }` when a session ended |
| `computer::on-activity` | none; filter on `input.session_id` | iii's default | `{ session_id, function, timestamp }` when a `computer::act` call reached a session, or a `computer::run` started on it |
| `computer::on-control-changed` | none; filter on `input.session_id` | iii's default | `{ session_id, controlled, timestamp }` when a person took control, released it, or their lease lapsed |
| `computer::on-frame-changed` | `{ session_id, include_image? }` (`session_id` required) | the worker's own, below | `{ session_id, epoch, frame_seq, change, width, height, mime?, bytes?, fingerprint?, timestamp, frame? }` |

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
skips frames instead of queueing them. A still screen sends nothing (the
capture goes on, so a change the desktop makes by itself shows within a
frame), and each `computer::act` asks for a capture right after it, so the
result of a click shows without waiting for the next tick.

Each viewer (the page, a corner preview, in any console window) calls `start`
when it opens and `stop` when it closes; the capture runs while one remains,
and one nobody follows any more (a window closed without a `stop`) stops by
itself after 10 seconds. A viewer may name itself with `viewer_id`: repeating
`start` with that id counts it once, one `stop` with it removes it, and a
session keeps at most 64 ids. Calls without an id are counted one by one.

With `include_image: true` in its args, an observer's notification also
carries `frame`, the base64 picture, attached when it is delivered: a slow
viewer gets the newest one, once, and every field describes that picture. Such
an observer gets no `cleared`, so it keeps the last picture on screen; a
`screencast::start` sends it the stored picture if it has not had it. The
picture never travels in the call of the function itself.

`computer::on-frame-changed` is called when a new frame was stored
(`change: "updated"`), or when the frame was dropped because the screencast or
session stopped (`change: "cleared"`). Its args `{ "session_id": "..." }` are
**required** (a viewer follows one desktop), and the worker delivers each
change itself:

- a change goes only to the observers of its session;
- each observer has one delivery slot: one call through the observer in
  flight (bounded by 5 s) and one pending notification, which a newer one
  replaces, so a slow viewer skips frames and never queues them;
- an observer's filters apply as usual; its target receives the notification
  itself, and the caller gets `{ offered }`, the number of observers it was
  offered to;
- at most 64 observers; the 65th is rejected with `OBSERVER_LIMIT`, and a
  blank `session_id` with `INVALID_ARGS`.

```ts
iii.observe(
  { function_id: 'computer::on-frame-changed', args: { session_id: 'c1' } },
  'my-worker::on-frame',
)
```

Order frames by `(epoch, frame_seq)`; `epoch` changes when the worker restarts
or restores the session. Observe first, then read `computer::frame` once for
the current frame; read it again after each notification (pass `since_frame`
to skip an unchanged image) and after a reconnect. These are internal console
plumbing rather than agent surface, and stay out of agent function lists.

## In the iii app

The worker also publishes a native app, `computer::native-ui`: a bundle built
from [`native-ui/`](native-ui) by `build.rs` (next to the console UI), embedded
in the binary and served by its hash. The iii app shows it as Computer, on a
phone, a tablet or a Mac:

- the open desktops, each with its picture and what agents did on it. An action
  after which the picture stayed the same says so, and three in a row warn that
  the agent may be stuck;
- one desktop live, and every action with the picture before and after it;
- taking control: the agent waits (see [A person in control](#a-person-in-control))
  while taps click, drags scroll and a long press offers the other clicks. A
  sandbox takes the shape of the screen, upright or on its side. The row of keys
  is the person's own, and can be put away;
- opening this machine, a sandbox or another computer, and one-sentence tasks
  (`computer::run`) that stop to ask for what they need.

What agents did is kept by the app only while it is open. How a worker ships
such an app is in [`docs/sops/native-ui.md`](../docs/sops/native-ui.md).

## A person in control

The app's live view lets a person drive a desktop. These are internal
functions, not agent surface, and calls of them cannot be observed (they carry
the control token).

| Function | Input | Output |
|---|---|---|
| `computer::control::take` | `{ session_id, token?, lease_ms? }` | `{ token, until_ms, width, height }` |
| `computer::control::release` | `{ session_id, token }` | `{ ok, was_held }` |
| `computer::resize` | `{ session_id, width, height, restore?, control_token }` | `{ ok, width, height, resized }` |

A lease lasts `lease_ms` (default 60000, clamped to 5000-120000) and is renewed
by calling `take` with its `token`; while somebody else holds it, `take` fails
with `CONTROL_HELD:`. It waits for an act in flight before it is granted. While
it lives, `computer::act`, `run`, `screenshot`, `observe` and `find` fail with
`PERSON_IN_CONTROL:` and touch nothing, unless an act carries the token as
`control_token`; a run already going ends as `interrupted`. A held lease counts
as use for the idle sweep. It is kept in memory: a worker restart frees every
desktop. The lock is per session: native sessions share one physical desktop,
so a lease on one does not stop another.

`computer::resize` gives a sandbox desktop the shape of the person's view
(`width` and `height` in points): the shorter side is at least 784 px, the
longer at most 2048, within 4:1. It needs the lease (`CONTROL_REQUIRED:`
without one), and the desktop returns to its own size on release, on lapse, or
with `restore: true`. Desktops that cannot resize answer `resized: false`;
`sessions::start` and `list` say so as `resizable`.

A live view also sends fractional `x`/`y` (rounded to the pixel) and scrolls by
distance: `scroll_px_x`/`scroll_px_y` on `action: "scroll"`, about 50 px a
notch, at most 20 notches a call, with the rest carried to the next call of
the same drag.
