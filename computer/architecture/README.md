# computer — architecture

One desktop, three ways to reach it, behind one function surface. The worker is
a capability primitive — it captures pixels and moves a cursor, and on native
sessions it also reads an app's accessibility tree and acts on
its elements by reference. Everything an agentic computer-use product needs
around that (the model loop, approval, transcripts, tracing) belongs to the
engine and the harness, not here — except `computer::run`, a step loop over
refs in which the optional judge worker classifies each step.

```text
  agent / console                worker                      the desktop
  ────────────────               ──────                      ───────────
  computer::act  ──────▶  functions/ ─▶ session ─▶ Driver ─┬─▶ native (this machine)
  computer::screenshot                    │                ├─▶ sandbox (microVM)
  computer::observe / find                │                └─▶ remote (guest executor)
                                          ├─▶ semantic/ (native sessions) ─▶ xa11y
  console viewport ◀── frame-changed ◀────┤ screencast pump (newest frame only)
        └────── computer::frame ──────▶ reads the stored frame
  the iii app ◀── frame-event (the frame inside) / acted / session-changed
        ├────── journal::list / picture ▶ journal: what was done, before and after
        └────── sessions::hold ────────▶ the wheel: only its holder acts
  sibling workers  ◀── session-started / session-stopped / activity / acted
  console overlay  ◀── activity (act / run) ─▶ live corner preview
  computer::run ─▶ semantic/ ◀─▶ judge::evaluate (optional)
```

## Module map

| Module | Role |
|---|---|
| `config.rs` | `WorkerConfig` schema (endpoint, session cap, timeouts, capture limits, sandbox display) and its shared hot-reloadable handle |
| `configuration.rs` | `configuration::register` + `computer::on-config-change`, the observer of `configuration::on-updated` |
| `driver/mod.rs` | The `Driver` trait: the whole desktop semantic (capture, click, type, keypress, close) |
| `driver/native.rs` | This machine: what the three OSes share — display pinning, downscale + JPEG, image → input coordinates |
| `driver/native/desktop.rs` | macOS/Windows: `xcap` capture, the pointer through CoreGraphics on macOS and `enigo` on Windows, `enigo` keyboard, macOS permission gates |
| `driver/native/x11.rs` | Linux: X11/Wayland detection, RandR monitors, GetImage capture, XTest input, Unicode typing via spare keycodes |
| `driver/semantic_only.rs` | A native session with no coordinates (Wayland): refuses capture and input with the reason |
| `vendor/xa11y-linux/` | xa11y-linux 0.15.2, AT-SPI only, with our patches (`PATCHES.md`) |
| `vendor/xa11y-macos/` | xa11y-macos 0.15.2, whole crate, with our patches (`PATCHES.md`) |
| `driver/sandbox.rs` | A desktop in an iii-sandbox microVM, driven through `sandbox::exec` / `sandbox::fs` |
| `driver/remote.rs` | A desktop reached through its guest executor over a WebSocket |
| `session.rs` | Session registry, driver selection, durable records in `state`, the screencast pump |
| `semantic/` | Semantic computer use beside the `Driver` (native sessions only): a per-session executor thread owning the xa11y provider, the active snapshot and its ref table, budgeted walk + redaction, selector validation, tree text, error mapping, the provider factory and, on Linux, the read-only AT-SPI bus probe (`fake.rs` is the Linux test provider) — see internals.md "Semantic layer" |
| `functions/run.rs` | `computer::run`: per step one judge evaluation (operation, completion check, a target per operation), one verb per element chosen by code, a content re-check before acting, stop rules |
| `judge.rs` | Optional `judge::evaluate` client: `computer::run`'s provider is the configured `judge_provider`, else the calling session's from baggage, else the hub default; a 30 s pause per provider after an outage |
| `events.rs` | `computer::on-session-started` / `on-session-stopped` / `on-session-changed` / `on-activity` / `on-acted` / `on-pointer`: private observable functions, called only while observed |
| `frames.rs` | `computer::on-frame-changed`: observers matched by session, at most 64, and per-observer coalescing delivery that tries again what failed; `computer::on-frame-event`: the same, with the newest frame inside |
| `typed.rs` | What is typed: read from the wire without naming a character in an error, printed as a count |
| `snapshots/` | A person's pictures of their own windows, from the shortcut to a console page: the keys, the window in front, and the shelf they wait on |
| `journal.rs` | What was done on each computer, with the pictures from before and after: in memory, and on disk as far as it is told to keep |
| `desktop.rs` | What every session on the same screen shares: the act lock, and the wheel |
| `motion.rs` | Whether an act changed the screen, on one that also changes by itself |
| `pointer.rs` | Where the pointer is while the live picture is a trackpad, and how far a finger moves it |
| `clock.rs` | The time that is told, and the one that is counted with |
| `presence.rs` | Who is at a computer: the viewers' leases, the person at the wheel, the run |
| `native_ui.rs` + `native-ui/` | The native app the iii app shows (`computer::native-ui`), embedded by `build.rs` |
| `functions/` | The `computer::*` wire surface, one module per function plus the golden-tested catalog |
| `ui.rs` + `ui/` | The injected console page and chat renderer (see the injectable-console-UI SOP) |

## Vocabulary

| Term | Means |
|---|---|
| driver | One implementation of `Driver` — how this session reaches its desktop |
| session | A live desktop plus its id, screen size, and screencast state |
| computer | One started session, for good: a `session_id` can come back for another desktop, this id never does |
| the wheel | A person's hold on a desktop: nobody else acts there or reads the screen while it lasts, on every session of it |
| screen | Desktop pixel dimensions; the coordinate space `act` and screenshots share |
| frame | One screencast capture; each session keeps only its newest one, read with `computer::frame` |

## Doc map

| Doc | For |
|---|---|
| [`internals.md`](internals.md) | Changing the worker: driver selection, capture pipeline, durability, permission gates |
| [`integration.md`](integration.md) | Calling the worker: function ids, observable functions, the guardrail split |
| [`../README.md`](../README.md) | Operating the worker: install, quickstart, configuration |
