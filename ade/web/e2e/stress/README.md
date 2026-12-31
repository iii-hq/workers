# Traces stress test

Measures how the traces page behaves on very large traces, the way a busy
engine produces them, and fails when it regresses. Runs with no engine:
the page at `/stress.html` mounts the real `TracesV2` surface over a
generated trace (`packages/traces-ui/src/fixtures/stress-traces.ts`) served by
a fake client (`src/stress/stress-sdk.ts`) that can also stream it.

```sh
pnpm test:stress                          # 500, 2000 and 5000 spans, budgets enforced
STRESS_SIZES=10000 pnpm test:stress       # one size
STRESS_BASELINE=1 pnpm test:stress        # record only, no assertions
STRESS_RELAX=2 pnpm test:stress           # double every budget (slow CI box)
CONSOLE_E2E_BROWSER_CHANNEL=chrome pnpm test:stress   # when the bundled Chromium is missing
```

The spec starts its own dev server on port 4190 (reused if already up),
drives four phases per size and reads the figures off the Chrome DevTools
protocol:

| phase | what happens | what is read |
| --- | --- | --- |
| load | open the page, wait for the timeline, GC | DOM nodes in the traces section, bars in the DOM, heap |
| stream | advance the live stream through 10 ticks | main-thread ms per tick (script + style + layout), longest task, heap after GC |
| hover | sweep the pointer across the timeline | main-thread ms for the sweep |
| waterfall | switch views and scroll the virtualised list | rows in the DOM, main-thread ms |

Every run writes `target/console-stress/report.json` and prints one table.
The budgets live in `budgets()` at the top of `traces-stress.spec.ts`; each
one scales with the span count and was set from a measured run with
headroom, so a change that doubles the work fails here first.

To look at a size by hand: `pnpm dev`, then open
`http://localhost:5173/stress.html?spans=5000&stream=1&theme=dark` and call
`window.__stress.advance(0.8)` in the console to move the stream.

## Transcript window

`transcript-window.spec.ts` runs in the same `pnpm test:stress`, against
`/transcript-stress.html`: the real `MessageList` over a generated transcript.
It proves in a real layout what jsdom cannot: the mounted rows stay bounded while
a session grows, and scrolling, history landing and jumps keep the reader's
place. The same page with `?sidebar=300` does the same for `ConversationSidebar`.
It asserts behaviour, not timings, so it has no budgets.

## Cold start

`cold-start.spec.ts` measures opening the console with many workers installed,
and holds the startup limit: how many files a visit asks for, how many bytes
are sent, how many of them are worker page files, and how many of those waited
for the one before. The suite opens the built console and needs an engine,
`ade` and `session-manager`. It starts its own processes.

```sh
(cd .. && cargo build)   # from ade/web; builds web/dist and ui/dist too
cargo build --locked --manifest-path ../../session-manager/Cargo.toml
III_ENGINE_BIN=$(which iii) COLD_START_ADE_BIN=../target/debug/ade \
  COLD_START_SESSION_MANAGER_BIN=../../session-manager/target/debug/session-manager \
  pnpm test:cold-start
```

The measurement starts the engine and ADE on free ports with a throwaway home,
registers 123 made-up page files (`cold-start-fixture.ts`: with the ADE's and
the engine's own, the 129 files and 16.4 MB of a console with 89 workers),
and opens the page twice per
round in a new browser profile: a first visit, and the same browser again with
nothing changed. A proxy in front of the ADE counts what really went over the
wire, and adds 20 ms to every file, as a console on another machine would. So
the times are not those of a real server: they are for comparing two builds.
`COLD_START_LATENCY_MS=0` leaves the delay out; the limits are set with it.

The limits are `LIMITS` in the spec, each compared with the median of the
rounds. They fail the `ade` row of `ci.yml` on pull requests. The times are
printed as median (min–max) and never fail: a busy machine changes them. It
also moves the two counts that depend on the order of the worker files, how
many waited for the one before and how many went ahead of `/vendor/`, by a few;
their limits leave room for that. `cold-start.json` in the report folder names
every file sent, largest first.

To compare two builds, make both with `cargo build --release`: a debug `ade`
reads `web/dist` from the checkout when it runs, so two debug builds of one
checkout serve the same app. Name the older one as well. They are opened in
turns on the same machine, so whatever else it does lands on both:

```sh
COLD_START_BASE_ADE_BIN=/path/to/old/ade COLD_START_ADE_BIN=/path/to/new/ade \
  COLD_START_SESSION_MANAGER_BIN=/path/to/session-manager \
  STRESS_REPEAT=6 III_ENGINE_BIN=$(which iii) pnpm test:cold-start
```

`STRESS_REPEAT` (default 3) is the number of rounds and `STRESS_BASELINE=1`
records without failing.

### What a chat sends

`chat-traffic.spec.ts` counts what the page receives from the engine while a
long chat (150 exchanges, each with a call and 18 kB of result) is opened,
scrolled back once, left for another and opened again, while the connection is
gone for longer than a second, while an answer is written in a chat that is not
open, and while an agent reads 20 files in the open one. It fails above `LIMITS`
in the spec, and when a step reads more than one piece of a transcript. The
report names every function and event with its bytes, before compression
(`chat-traffic.json`). The page's files are not in it, and neither is the Traces
pane, which reads at its own pace. `STRESS_BASELINE=1` prints without failing.
In CI it runs for changes to the `ade`: one to `session-manager` alone does not
start it.

### The saved chat list

`saved-chat-list.spec.ts` runs with it, on the same engine and `ade` binaries and
the real session-manager, which gets its chats through its own functions. It
fails when the list from the last visit is not on screen while the engine is
out of reach, when a project shows or keeps another
one's chats, in each of the moments in which the address can change hands, and
when the saved list gains less than `LEAST_GAIN_MS` over the same page with it
turned off. Both pages are reloaded in turns on the same machine, with 50 ms
added each way, so a busy machine slows both. It makes five
rounds unless `STRESS_REPEAT` says otherwise, and `STRESS_BASELINE=1` leaves out
the check of the gain. The times go to `saved-chat-list.json`.
