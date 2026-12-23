# computer — internals

For changing the worker. Consumers want [`integration.md`](integration.md).

## Driver selection

`sessions::start` resolves exactly one driver, in this order (`session.rs`):

1. **`image`** (argument, else the configured `sandbox_image`) — boot a desktop
   in an iii-sandbox microVM. Endpoint label: `sandbox:<sandbox_id>`, guest OS
   `linux`.
2. **`endpoint`** (argument, else the configured `default_endpoint`) — connect
   to the desktop's guest executor. Endpoint label: the normalized url.
3. **neither** — the native driver, this machine. Endpoint label: `native`.

`native: true` skips 1 and 2's configured defaults and goes straight to 3 (the
console's "this machine"); it is refused with an `image` or `endpoint`.

An image beats an endpoint deliberately: a caller who names an image wants a
fresh desktop, not whatever the operator configured as a default target.

Selection ends with a `screen_size` probe. A driver that connects but cannot
report a screen is not a session — the start fails there instead of handing
back an id that breaks on first use.

## Capture pipeline

`Shot` carries encoded bytes plus the mime **detected from the magic bytes**,
never assumed: a driver returns whatever it encodes, and the content block
advertises the truth to the model.

The remote driver fits the guest's frame the way the native driver fits its
own (the wire's `screenshot` takes no parameters): decode, downscale to
`max_screenshot_dimension`, JPEG at `screenshot_quality`, and scale every
pointer coordinate back to the guest's pixels. A guest frame whose bytes match
the last one reuses that fit, so an idle desktop costs no decode or encode
(1080p: ~64 ms refitted, ~7 ms reused, in release). The sandbox driver encodes at
`screenshot_quality` in the guest (`import`) and never downscales: its frame is
the Xvfb display, sized by `sandbox_width`/`sandbox_height`, 1:1 with input.
Where the image has `xrandr`, Xvfb starts at 2048 × 2048, the most it can take
later, and a mode of that size is set before the desktop starts
(`Driver::resize` sets others). Without it, or when it fails, Xvfb starts at the
size itself and the session is not `resizable`.

The native driver does the work no guest does for it:

- One display per session, chosen at first capture (the display under the
  cursor unless `monitor` names one) and then pinned by id, so coordinates stay
  stable for the life of the session.
- Downscale to `max_screenshot_dimension` and JPEG-encode at
  `screenshot_quality`. A full Retina frame is tens of megabytes of PNG; that
  floods both the model context and the live viewport.
- Input maps back through the display's size and global origin as the OS half
  reports them — **logical points on macOS, physical pixels on Windows** (the
  process is per-monitor-v2 DPI aware) **and on Linux** (X11 root pixels:
  RandR, GetImage and XTest share them) — the space that OS's input injection
  uses, so a click on a scaled display lands where the model saw it. Never
  multiply by a scale factor, and never click by AT-SPI bounds (GTK4 reports
  (0,0) for every element).
- On macOS the pointer goes straight through CoreGraphics, every event
  carrying its own position, and a drag posts dragged events between press
  and release. `enigo` 0.3 reads the pointer back through
  `NSEvent::mouseLocation`, which lags a synthetic move and, in a process
  with no AppKit run loop, keeps the screen geometry from launch (clicks miss
  after a display change), and it posts a drag as plain moves. The keyboard
  and Windows stay on `enigo`.

### Linux

`detect()` decides once per session: `WAYLAND_DISPLAY` set, or an X server
that advertises `XWAYLAND`, is a Wayland desktop (semantic-only driver); a
plain X server gets the X11 driver; no display refuses the session. The X11
driver keeps one connection per session, and every X call is bounded by 10 s,
so a hung X server fails the call instead of wedging the session. Text is
typed as keysyms; a character missing from the keyboard map is bound to a
spare keycode for that call (per segment, as many distinct characters as
there are free keycodes), with a 150 ms settle before typing and before
restoring the map. A client that re-reads the map after the restore drops that
character (xdotool's race), and the map is server-global: another client can
compete for the same free keycodes. `type_text` turns Caps Lock off for the
duration of the call and back on afterwards (it refuses when it cannot). Every
press is released by a guard, error or not.

The sandbox driver sidesteps all of it with one fixed virtual display: 1:1
coordinates, no HiDPI, no multi-monitor ambiguity.

## Semantic layer

`src/semantic/` sits beside the `Driver`. Each native session owns a
`SemanticSession`: one executor thread that alone builds and uses xa11y
providers (COM is initialised there on Windows). Every snapshot not scoped by
`root_ref` creates a fresh provider (a `root_ref` snapshot reuses the active
one's, whose handle cache holds that element, and keeps that root's ref so a
scoped find can be repeated to confirm an act). An observe with `include_a11y`
always becomes the session's **active snapshot**; a find does only when it
matches, so a find without matches keeps the old refs. Replacing the snapshot
drops its provider, which frees xa11y's handle cache and kills the old refs.
Every native session drives the same desktop, so all of them share one
invalidation counter and one `act_lock`. A coordinate or keyboard action on
any of them bumps the counter before the input and again when it returns,
fails or is cancelled (a drop guard), so refs read before or during it are
refused; the next semantic call drops the invalidated snapshot and its
provider.

The executor runs one operation per session, taken with `try_lock`: an
observe/find/act that meets another operation gets `busy` (find retries it
within `timeout_ms`), never a queue. Acts also hold the desktop's `act_lock`,
so a ref act waits behind a running coordinate or ref act instead of failing.
A call whose deadline (walk 5 s, act 10 s, +1 s grace) passes, or whose caller
cancels it, is never dispatched later: its executor is discarded along with
the active snapshot, and the next call starts a fresh thread and provider.

Observe walks breadth-first; find lets xa11y's matcher drive the same
memoized, budgeted children closure (real providers mint a fresh handle on
every fetch, so children are fetched once per parent). Walks are bounded by
node count, absolute depth and a 5 s deadline. Secret values are dropped
before the selector sees them (macOS `AXSecureTextField`, or a macOS element
whose `AXSubrole` read went unanswered, the AT-SPI password role, and a
password-like name everywhere; on Linux the vendored provider never even reads
a password field's text), and selectors are restricted to normalized attribute
names, because xa11y resolves unknown names against the unredacted `raw` map.
Before a write the macOS provider (vendored, `vendor/xa11y-macos/PATCHES.md`)
re-reads the element's `AXRole`, refuses `select` on an element that exposed
no `AXSelected` and `set_value` where `AXValue` is not settable; the engine
refuses `set_value` on a text field observed read-only (Windows, Linux). On
Windows the process is pinned to per-monitor-v2 DPI awareness before any
capture, input or accessibility call.

## Known limits

- **macOS writes AppKit drops.** AppKit answers success to an `AXSelected` or
  `AXValue` write the element refuses, and settability is true for any class
  that overrides the setter, AccessKit's included. So on macOS an AccessKit
  read-only field, or an item that is not selectable, still answers
  `dispatched … effect not verified`: the write is sent, AppKit drops it, and
  the app sees no request; `find` is the check.
  The fix belongs upstream in accesskit_macos.
- **Windows passwords.** A password field's value is hidden only when its
  name looks like a password (or the app masks it): xa11y does not read UIA's
  `IsPassword`. The fix belongs upstream.
- **Pathological selectors.** A 1 KiB selector such as `* * * …` is bounded
  by the walk's 5 s deadline, not by its size.
- **Parent cycles.** The walker keeps no visited set; AX and UIA mint a fresh
  handle per fetch, so a cycle cannot form there.
- **Old Windows.** The DPI pin links Windows 10 1607+ APIs; older Windows
  cannot load the worker.
- **Bidi controls.** xa11y strips them from name, value and description; the
  tree text escapes control characters and line separators, not bidi
  formatting beyond that.
- **Late cancel.** A caller cancelled after the executor replied, but before
  it read the reply, still discards the executor (conservative).
- **Cancelled input.** A coordinate action cancelled mid-dispatch may still
  land after its invalidation bump and after `act_lock` is released.
- **Wayland.** No screenshots, pointer or keyboard: text goes in only through
  `set_value` (AT-SPI `EditableText`), so terminals and fields without it take
  no text.
- **No window manager.** On a bare X server (Xvfb/Xorg alone) a click does not
  give keyboard focus, so toolkits that wait for focus (winit/AccessKit apps:
  egui, Bevy, Slint) ignore typed keys; run a window manager.
- **No gate on the accessibility bus.** Any process of the same user reads
  and drives every app's tree; redaction by role and name covers passwords,
  and there is no app allowlist.
- **IsEnabled on at-spi2-core ≥ 2.61** falls back to false when the last
  listener (e.g. Orca) leaves; the warning reappears on the next `list`.
- **Flatpak.** An app behind `xdg-dbus-proxy` may report the proxy's pid, so
  `app_pid` scoping can miss it (unverified).
- **computer::run's reach.** Semantic verbs only: no keyboard, scrolling or
  menus (the menu bar is never offered), combo boxes are never typed into,
  and a field with no accessible name returns `needs_text` unless its
  description alone names an `inputs` key as a whole word. On Linux
  a filled password field never reads `(set)` (its text is never read), so a
  run may type it again until the repeat rule stops it. A modal
  printed past the 32 KiB cap does not narrow the targets.
- **computer::run and other people's dialogs.** A dialog open before the run
  starts stops it as `blocked` without a judge call: on BambuStudio the judge,
  narrowed to an open "Send print job" dialog, clicked its Cancel. A dialog
  the app opens by itself mid-run is still driven like one the run opened.
- **computer::run's settle.** After an act it reads until the tree changes,
  for at most 2 s, comparing exactly: a ticking clock reads as change, so
  such an app never stalls and stops at `max_steps`. There is no hardware
  input-idle abort; a click in the console viewport or `sessions::stop` ends
  a run.
- **Per-snapshot cost on Linux.** Every snapshot builds a provider (two D-Bus
  connections and an X one): about 32 ms per find attempt, measured in the e2e
  (`snapshot_cost_is_measured`).

## Durability and the screencast

Sessions are mirrored into `state` (scope `computer_sessions`) on start and
deleted on stop; `Sessions::restore` reconnects them at boot, so a worker
restart usually costs nothing. It is best-effort by design: a desktop that went
away in the meantime fails to reconnect and its record is dropped, and restore
never displaces a session that started while it was running. Callers should be
ready to start a new session rather than assume an id survives.

The screencast pump is one task per session. It captures at `screencast_fps`
and stores each frame that differs from the stored one (by a hash of the
encoded bytes; the same pixels encode to the same bytes) in the session's
single `latest_frame` slot, replacing (and freeing) the previous one. A
capture equal to the stored frame is dropped unannounced, so a still screen
costs viewers nothing. The pump keeps capturing at the fps while the screen
is still, so a change the desktop makes by itself (a page that loads, a
window that opens late) shows within one frame; an idle slowdown to 4 a
second (0.2.9) made those changes up to 250 ms late and was dropped. Every
`computer::act` prompts the pump (`Session::frame_soon`) to capture about 30 ms
later, never faster than the fps. Resident frame memory
is at most one frame per live session (`max_sessions` caps sessions), and
there is no frame history.
Only AFTER the slot holds the new frame does it call `computer::on-frame-changed`
(`frames.rs`), so a viewer that reads `computer::frame` on a notification
always finds that frame or a newer one. The notification is ~200 bytes and
carries no image on purpose: frames are 60-250 KB of JPEG (native, sandbox) up
to 0.5-2 MB of PNG (remote executors), 15 times a second, and copying them
into every observer's payload would turn a slow viewer into a backlog.
`computer::on-frame-event` is called with as little; its slot adds the newest
picture as a delivery goes out.

`frames.rs` keeps the fan-out bounded: at most 64 observers, 16 of them agents'
(the added hook rejects more with `OBSERVER_LIMIT`), only of sessions that are
open (`UNKNOWN_SESSION`; so the hooks are registered after the sessions of
before were restored), a required `session_id` arg that the match
hook files each observer under, and per observer one coalescing slot (one
delivery waited for, one pending notification; newer replaces pending), opened
by the added hook and closed by the removed hook. The deliver hook offers each
change to the slots of the matched observers whose filters match; each slot
calls through its observer and waits 5 s for the answer, so a slow consumer
keeps its slot busy and only loses intermediate notifications; the pump never
waits on a viewer. A delivery that failed is not the last word, since the screen
may never change again: the slot takes it back and offers the newest one after
0.5 s, twice as long after each failure, up to 8 s. The call itself goes on for
30 s, and its answer ends that, however late; so does the sixth try of the same
frame. A late answer doesn't shorten the pause: a line that is that slow would
get more than it can carry. What goes to the harness goes once, as an agent's
function would run each time. The engine applies each observer's target namespace and metadata. A
screencast whose session has had no observer for 10 seconds stops itself.

`epoch` (ms when this process created or restored the session object) orders
frames across worker restarts; `frame_seq` counts up from it, so no number comes
back, for whoever orders by it alone. A capture
failure stops the pump rather than looping on a broken driver;
`stop_screencast` (also run by session stop, idle stop and worker shutdown)
and a capture failure clear the slot and call it with `change: "cleared"`, so a
stopped session never leaves a multi-megabyte image resident.

## What is typed, and the journal

`typed.rs` reads `text` and `keys` so that no message names a character: a
wrong type says what was expected, never what came. `ActInput` and `RunInput`
print counts. `computer::act`, `computer::run` and the functions that carry a
goal, and those that answer with a picture of the live or the kept screen, are
registered `observable(false)`, which also keeps their payload out of
the engine's traces (not out of the judge's: a run sends it the goal and the
app's tree). `tests/typed_text.rs` types a marked text by every way in
and looks for it in everything an observer, a trace exporter, the log and the
journal's folder get.

`journal.rs` files an act when it starts and completes it once the screen
settled: a picture from right before (the newest when it is at most 1 s old,
else a capture, else none where a capture takes over 250 ms), and looks at 0.3,
0.9 and 2 s after it. The same pixels encode to the same bytes, so an equal
picture costs no more than its digest. Only when one differs does `motion.rs`
open them: the session keeps up to four pictures of the screen at rest (1.8 s
after an act, 1.3 s apart), what differs between those moves by itself, and what
differs after the act anywhere else is its doing. A place that was moving counts
once it comes to rest on something new. `changed` is absent, never false, when
there was nothing to compare with, and with `unsure` when that can't be said.
Repeated moves
and scrolls of one gesture are one act. Acts go to `data_dir` by day (0600, the
folder 0700), and pictures stay in a 64 MB ring in memory unless
`journal_picture_days` says otherwise. An act is told twice by
`computer::on-acted`, with one `id`.

## The desktop several sessions share

`desktop.rs` keeps one `Desktop` per screen: the act lock, the hold and the
sessions on it. `desktop::at(place)` finds it by what a session drives: this
machine, a sandbox by its id, a remote address by host, port and path (as
`url` writes them, `/ws` added to the path, without credentials and query), or
by who answered there when one of the two was asked for by a bare IP address.
Each desktop keeps every address it was reached by; a place that fits two of
them, or brings a second name to one, is refused. It stays known while a session
or a hold does. `Desktop::hold` and `give_back` tell every session on it, and
closing its last session gives the wheel back; with another one open the app has
to, and does before it closes one. `refuse_if_held` runs under the
act lock, and again right before the input: the picture from before an act takes
a while. A run waits for its judge and for whoever ends it at once.
`sessions::hold` answers once it could take that lock itself: the act under way
is over then, and those behind it find the wheel taken. `sessions::reading`
wraps what reads the screen, and asks before and after.

`Desktop::reshape` gives a sandbox the shape its holder asked for
(`computer::resize`), under the act lock, and remembers who asked and the size it
had. `put_back` returns that size: before `sessions::hold` with 0 seconds gives
the wheel back (`leave`), and otherwise as soon as the wheel has changed hands or
ran out.
The journal's list of what is open keeps the size of its own, so a worker that
starts again knows it too.

Every length of time (a hold, a tap, the age of a picture, a pause of the judge)
is counted with `clock::steady_ms`, which no clock that is set moves; `now_ms` is
for the moments that are told. The numbers of the frames start at the first one,
in milliseconds, so those of a worker that starts again are higher.

## A person's tap

`aim.rs` holds a click that names the picture it was made on (`seen_frame`)
against the screen as it is. While somebody has the wheel, the session keeps
the pictures it sent in the last 10 s, at most 32 MB, and otherwise only the
newest. With the act lock held, `Session::aimed` takes the one that was in
front of the person 0.3 s before the tap, and looks at the screen: a capture of
the tap's own while the last one took at most 50 ms, else the newest under 0.1 s
old. Their sizes, read from the pictures' headers, must be the same; then both
are decoded, and the click goes when at most 4 % of the pixels around it differ
by more than JPEG's own noise.

No clock tells a double tap from two the network held up, as the app has no time
to send with a tap. So the second within 0.6 s goes on when the place shows the
same in other colours (each shade of the old one is mapped to what it became,
within 10 pixels of the finger, and a blank place says nothing); and one that
arrives less than 60 ms after the last waits until that one had 0.3 s to show.

A place that changed three times in the pictures of the last 5 s, one a second,
or refuses twice within 10 s, "keeps moving": the person is told, and their next
tap there, on a newer picture, passes once, when the place shows what it has shown
since they were told, or in the 2 s before (what it showed earlier can be the
page under a dialog that closes): of those pictures, the last 60 they had 0.3 s
to see. Each pixel had its colour in one of
them (two things that move never look the same twice), and the whole is no further
from the nearest picture than two in a row are from each other. A page that takes
the spinner's place is neither. A rule that takes a film's next picture for known
as well lets over twice as many new pages through (tried on two films), so most
taps on a film are refused. The app's `RemoteScreen` shows the
same words of a refusal once in 5 s, and other words at once. So the worker says
this again only 5 s later, when it is shown again; before that the tap is refused
as changed. A refused tap is not an act: the journal and `computer::on-acted` don't have it.

## The picture as a trackpad

The iii app's `RemoteScreen` has no trackpad: it tells a finger's drag as a
scroll, in pixels of the screen and the way the content goes, a batch every 32 ms
with one under way at a time. In this mode the app's `wire` sends that to
`computer::act` as `move` with `pointer_px`, so the pointer goes the other way,
and `pointer.rs` keeps where it is: in parts of the screen, one per desktop, the
middle at first and wherever the last act was made. How much further a fast finger
goes is the web page's rule (0.8 to 2.5 times).

- A push is no act: it takes no pictures, the journal doesn't have it, and
  `computer::on-pointer` tells the app where to draw the pointer.
- The desktop's own pointer follows once the finger rested for 150 ms, so what is
  under it lights up. A tap within 1.5 s of that isn't compared with the picture
  it was made on, which may not show the light yet; the size of the screen still
  is. After that it is held to it as any other tap. A tap that comes before the
  pointer followed brings it there itself, and starts no such time.
- The app goes on by itself after a finger that let go in a hurry (six steps, one
  every 100 ms, each 0.67 of the one before). A pointer that glides past what one
  aims at is of no use, so a batch that is such a step moves nothing. If the next
  one shows that it was the finger after all, it is made up for; only a drag that
  ends with such a batch falls short of it. On a line that takes up to 50 ms for a
  call and its answer the pointer goes on for less than half of what a list would,
  up to 100 ms for about as much, and further on a slower one: there the steps come
  joined, and nothing tells them from a finger. A finger that comes down ends it.
- `RemoteScreen` can't tell a second finger, so there is no scroll with two and no
  drag of something held.

## macOS permission gates

macOS degrades both capabilities silently, which is worse than failing:

- **Screen Recording** missing → capture returns wallpaper and menu bar with
  every window stripped. Looks like a screenshot, shows nothing.
- **Accessibility** missing → synthetic input is dropped while the input
  library still reports success, so `act` would claim a click that never landed.

So the worker checks. Input is preflighted with `AXIsProcessTrusted`. Capture
calls `CGRequestScreenCaptureAccess` — the *request* API, which surfaces the
system prompt — and fails loud, gated by `screen_capture_preflight` for setups
where the grant is already in place. Do **not** switch that to
`CGPreflightScreenCaptureAccess`: it reports per-process state a child of a
granted terminal does not inherit, so it false-negatives on capture that works.
The grant is per binary, so a rebuild loses it.

## Tests

`tests/schemas.rs` is the wire contract: a golden snapshot per function, plus
an assertion that no function publishes an untyped schema. Regenerate
deliberately with `UPDATE_GOLDENS=1 cargo test` — a diff there is a change to
what every agent sees. `src/ui.rs` tests assert the embedded console assets are
present and scoped.

The semantic layer is unit-tested against `semantic::fake::FakeTree`, a
provider the test shapes. `tests/semantic_live.rs` runs the same layer
against a real AccessKit window (`tests/fixture`); CI runs it on Windows and
Linux.

On Linux, run the live tests only through `tests/run-linux-live.sh`, from
`computer/` after `cargo build --locked --manifest-path
tests/fixture/Cargo.toml`. It starts a private Xvfb,
D-Bus session and AT-SPI bus and runs the ignored X11 driver test and
`semantic_live` there; arguments after it pick one test
(`--test semantic_live <name>`). Never run the Linux `--ignored` tests directly
on your own desktop session: they type CJK text and ctrl+a into the focused
window and toggle Caps Lock, and the script's `IsEnabled` write would persist
`toolkit-accessibility=true` in your dconf. CI runs the e2e on ubuntu (through
the script) and Windows; the `rust` job also runs the vendored crate's tests
(`cargo test --locked --manifest-path vendor/xa11y-linux/Cargo.toml --lib`)
and a `x86_64-unknown-linux-musl` build, which fails if anything links a
system C library. The macOS `computer-native` job runs the vendored
xa11y-macos patch tests (`cargo test --locked --manifest-path
vendor/xa11y-macos/Cargo.toml --lib vendored_patches`); its upstream tests
build a provider, need TCC grants and run only on a Mac
(`vendor/xa11y-macos/PATCHES.md`).

On a Mac, from `computer/` in a terminal with Accessibility and Screen
Recording:

    cargo build --locked --manifest-path tests/fixture/Cargo.toml
    COMPUTER_A11Y_FIXTURE=$PWD/tests/fixture/target/debug/computer-a11y-fixture \
      cargo test --locked --test semantic_live -- --ignored --test-threads=1

Set `COMPUTER_A11Y_FIXTURE_LOG_DIR` to keep the fixture logs somewhere else than
the temp dir. Keep hands off the mouse while it runs. Under tmux the grants
that count are those of the terminal app that started the tmux server. With two native sessions, a click in one must turn the other's
refs into `stale_ref`.

Then, on a live stack with the harness and approval-gate, have an agent run
`computer::find` and `computer::act` against the fixture or TextEdit: check
the approval card, an act approved after several seconds (refs stay valid),
the result reaching the model, and `observe` without image in the console.
Without Accessibility, `find` must fail with `permission_denied`, never an
empty tree.
