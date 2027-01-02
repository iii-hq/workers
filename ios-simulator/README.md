# ios-simulator

iOS Simulators on the iii bus. Create and boot simulators on a Mac, watch
them live in the console as an iPhone you can touch — tap, swipe, pinch,
hardware buttons, typing — and save screenshots and recordings. Agents drive
the same simulators through `ios-simulator::*` functions. One Mac can serve
several consumers: each tenant gets its own private set of simulators and its
own media, and never sees another tenant's.

Simulators run headless (no Simulator.app window). The live view and input
use the same CoreSimulator/SimulatorKit frameworks Simulator.app uses, through
a small helper the worker compiles with the host's Xcode on first use.

## Install

```bash
iii call compose::add worker=ios-simulator
```

Requires macOS with Xcode and at least one iOS runtime installed
(Xcode › Settings › Components). Open the **Devices** page in the console.

## Quickstart

```bash
# What can I create?
iii call ios-simulator::runtimes

# Create and boot an iPhone (tenant is optional; omitted means "default")
iii call ios-simulator::devices::create --json \
  '{"name":"Checkout","device_type":"com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro"}'
# -> { "tenant": "default", "device": { "udid": "5FEF…", "state": "Shutdown", … } }
iii call ios-simulator::devices::boot udid=5FEF…
iii call ios-simulator::open udid=5FEF…      # or boot and show it live over the console in one call

# Look, then act in the screenshot's pixel space
iii call ios-simulator::screenshot udid=5FEF…
iii call ios-simulator::gesture --json '{"udid":"5FEF…","kind":"tap","x":600,"y":1400}'
iii call ios-simulator::gesture --json \
  '{"udid":"5FEF…","kind":"swipe","x":603,"y":2615,"to_x":603,"to_y":1300}'   # swipe up from the bottom edge: home
iii call ios-simulator::type --json '{"udid":"5FEF…","text":"hello"}'
iii call ios-simulator::button udid=5FEF… button=lock

# Record
iii call ios-simulator::recording::start udid=5FEF…
iii call ios-simulator::recording::stop udid=5FEF…
# -> { "ok": true, "media": { "name": "5FEF…/recording-1790535293088.mov", "bytes": 58084, … }, "duration_ms": 6492 }
```

Gestures are `tap`, `double_tap`, `long_press`, `swipe` and `pinch`
(`from_distance`/`to_distance` in pixels); buttons are `home`, `lock` (the side
button), `action`, `volume_up` and `volume_down`. Screenshots are PNG,
recordings H.264 QuickTime movies; list them with `media::list` and read them
with `media::read` (8 MiB per call, page with `offset`). A screenshot's result
carries a JPEG preview of at most 96 KB base64 (the harness caps a result at
256 KB and counts the image twice) and says how to scale from it to touch
coordinates.

The console page also lists the devices of the [`android`](https://github.com/iii-hq/workers/tree/main/android)
worker, where it runs.

In the console page: drag to touch, **Option-drag** to pinch (a second finger
mirrored around the center, like Simulator.app), **Option-Shift-drag** for two
fingers together, trackpad pinch and scroll work as themselves, two fingers on
a touchscreen are two fingers, the side buttons on the bezel are pressable,
and while the screen is focused your keyboard types into the simulator
(Shift+Esc leaves).

When an agent boots a simulator, opens it (`ios-simulator::open`) or drives it
(gesture, button, typing, apps, URLs, screenshot, recording), and when Xcode or
a terminal boots one, a live preview of it floats in a corner of the console,
like the browser worker's: drag it, pinch or double-click to resize, tap to fan
several out, expand to open the Devices page. Hiding a card keeps it hidden
while the agent keeps working, until two quiet minutes pass or
`ios-simulator::open` asks for it again. Nothing pops for a simulator the
Devices page already shows in that window, or for a boot started from the
page.

## Who has control

A person at a console can take control of a simulator
(`ios-simulator::control`), and touching the live screen takes it while nobody
else has it. Until it ends, **only they act there**: everybody else's gestures,
typing, buttons, apps, URLs, `open`, boots, shutdowns, erases and deletes are
refused at once with `busy: a person has control of this device`, be it an
agent, a script or another console. `screenshot`, `recording::start` and
`recording::stop` are refused alike, since a password can be on the screen, and
a recording an agent started ends there and is saved. Another person may go on
watching.

- **What is under way ends first,** within 5 seconds: a swipe, a long press or a
  long text stops at its next step, and every finger, button and key that is
  down is lifted. It doesn't go on when control is given back either.
- **Too late to take it:** a simulator that is being shut down, erased or deleted
  is nobody's any more. Taking control is refused until that is done.
- **Control ends by itself:** it lasts at most 60 seconds. The page renews it
  while it is open after **Take control**, and with each touch otherwise.
- **Who it is** they say with `holder`, a word of the console's own making, in
  every call. It tells one window from another and is no password.
- **No chat can take control,** whatever word it says. A call that no chat makes
  counts as a person's: whatever can run `iii call` on this machine can take it.
- `ios-simulator::devices::list` tells `control` of each simulator, and
  `ios-simulator::on-device-changed` with `change: "control"` when it changes.

A picture a person saves while they have control lies with the others, where an
agent can read it.

**Between chats, the first one uses the simulator.** When an agent of one chat
does something there, agents of other chats are refused with `in use: the chat
'…' works on this device`, until that chat did nothing there for
`chat_hold_minutes` or the simulator is shut down. They may still take screenshots. A sub-agent counts
as its chat, one whose chat can't be looked up waits too and reads why, and a
person never waits for an agent. `used_by` in
`ios-simulator::devices::list` says which chat it is, and
`ios-simulator::on-device-changed` tells with `change: "use"` when a chat
begins. It decides who waits, and is no protection of one chat from another.

## Memory and disk

- **Nobody uses it:** a simulator an agent booted is shut down when nobody used,
  recorded, controlled or watched it on the page for `idle_shutdown_minutes`;
  the small preview doesn't count as watching. One a person booted, in the
  console, in Xcode or in a terminal, never is. After a restart of the worker,
  running simulators count as a person's. The Mac's own simulators stay on while
  Simulator.app or `xcodebuild` runs; other work past this worker, such as
  `simctl` in a terminal, is not seen.
- **No room:** a boot is refused with the numbers when less than
  `memory_per_device_mb` of memory is free, and creating, booting and recording
  when the disk has less than `min_free_disk_gb` left. Nothing is shut down or
  deleted to make room. A person can boot it all the same (`anyway`).
- **Recordings:** none starts when screenshots and recordings together take
  `max_media_gb`.
- `ios-simulator::storage` tells what each simulator and its media take, and what
  simulators that are gone left behind. `ios-simulator::media::delete-left-over`
  deletes the latter for good.

## Configuration

Stored in the `configuration` worker under `ios-simulator`; edit it from the
page's settings action. Every field applies to the next operation.

| Field | Default | Meaning |
|---|---|---|
| `data_dir` | `data/ios-simulator` | Tenant device sets and media: `tenants/<tenant>/{devices,media}` |
| `developer_dir` | `""` | Xcode to use; empty means `xcode-select -p` |
| `share_system_devices` | `true` | The `default` tenant manages this Mac's own Xcode simulators |
| `require_tenant` | `false` | Refuse calls without `tenant` |
| `max_booted` | `3` | Booted simulators at once, whole Mac |
| `max_booted_per_tenant` | `2` | Booted simulators at once, per tenant |
| `max_devices_per_tenant` | `10` | Simulators a tenant may own. In the Mac's own set only those created through the worker count: not Xcode's, and none from before it kept count. The list is in `data_dir`, so a new folder starts the count again |
| `stream_fps` / `stream_max_dimension` / `stream_quality` | `30` / `1000` / `70` | Live view: frame rate cap, longest edge, JPEG quality |
| `max_recording_seconds` | `600` | Recordings stop by themselves after this |
| `chat_hold_minutes` | `10` | Other chats' agents wait until the chat that uses a simulator did nothing there for so long; `0` lets all of them act |
| `idle_shutdown_minutes` | `30` | Shut down what an agent booted and nobody used for so long; `0` never |
| `memory_per_device_mb` | `1500` | Memory that has to be free before a boot; `0` doesn't look |
| `min_free_disk_gb` | `5` | Room that stays free on the disk; `0` doesn't look |
| `max_media_gb` | `5` | Screenshots and recordings together; `0` has no limit |

## Multiple consumers on one Mac

One worker can serve several clients or projects without them seeing or
disturbing each other:

- **Isolation.** A tenant's simulators live in its own CoreSimulator device
  set, so every simctl and CoreSimulator call runs *inside* that set: another
  tenant's UDID is simply "unknown device". Media is confined to the tenant's
  folder, and media names are validated so they cannot escape it.
- **Concurrency.** Lifecycle calls on one simulator (boot, shutdown, erase,
  delete) are serialized per simulator; boots and creates are admitted under
  one lock so the Mac-wide and per-tenant caps hold under concurrent calls;
  each simulator's input flows through one ordered channel. Tenants never
  share a simulator.
- **Identity is not the worker's call.** The tenant arrives in the payload.
  On a shared deployment, put [`rbac-proxy`](https://github.com/iii-hq/workers/tree/main/rbac-proxy)
  in front of the engine: your auth function returns the tenant in the session
  `context`, and your middleware function overwrites `payload.tenant` with
  `context.tenant` before invoking any `ios-simulator::*` call, so a client
  cannot choose someone else's. Set
  `require_tenant: true` and `share_system_devices: false` so nothing falls
  through to the Mac's own simulators. Keep `ios-simulator::tenants::list`
  operator-only and have the observer-registration hook
  (`on_observer_registration_function_id`) stamp the tenant on observers of
  the `ios-simulator::on-*` functions: `args.tenant` on
  `ios-simulator::on-frame-event`, an `input.tenant` `$eq` filter on the
  other three.

## Observable functions

Each event is a call of a private function whose handler returns the event:
only this worker calls them. Anyone may observe them, except that an agent's
observer (`harness::observe`) of `ios-simulator::on-frame-event` is refused
(`NOT_FOR_AGENTS`): an agent looks with `ios-simulator::screenshot`. Calls are
fire-and-forget, and nothing is built for a function nobody observes.

`ios-simulator::type`, `key`, `touch`, `gesture` and `frame` take no observers
(`NOT_OBSERVABLE`): they carry what a person types and touches, and the picture
of their screen. No call of this worker leaves its input or its answer in the
traces: a span says which function ran, how long it took and how it failed,
without the error text for these five. An error does not repeat what was typed,
and the log never holds the websocket library's own lines, which are whole
messages, whatever `RUST_LOG` asks for.

| Function | Args | Delivery | Event |
|---|---|---|---|
| `ios-simulator::on-device-changed` | none; filter on `input.tenant`, `input.udid` | iii's default | `{ tenant, udid, name, state, previous_state, change, chats, preview, timestamp }` whenever a simulator is added, removed, booted or shut down, whoever did it (this worker, Xcode, a terminal), or a person takes control of it or gives it back (`change: "control"`). `preview: false` marks a boot started from a surface that already shows the simulator. |
| `ios-simulator::on-media-changed` | none; filter on `input.tenant`, `input.udid` | iii's default | `{ tenant, udid, name, kind, change, timestamp }` when a screenshot or recording is saved or deleted. |
| `ios-simulator::on-frame-event` | `{ tenant?, udid? }` | by key: an observer gets the frames of the tenant and simulator it names (every tenant or simulator for one it omits); a frame is built only when some observer wants it | `{ tenant, udid, data, width, height, device_width, device_height, seq }`, one JPEG frame of the live view, sent while someone renews `ios-simulator::watch` (every few seconds; the lease lasts 15s). |
| `ios-simulator::on-activity` | none; filter on `input.tenant`, `input.udid` | iii's default | `{ tenant, udid, function, by_a_chat, chats, timestamp }` after a caller drove a simulator (gesture, button, type, key, apps, open-url, screenshot, recording::start, open); live previews surface it, in the chats it names (`chats`: the agent's, and the one that started it). |

```ts
// each target receives the Observed envelope; the event is its `output`

// every device change of one tenant
iii.observe(
  { function_id: 'ios-simulator::on-device-changed', filters: { 'input.tenant': { $eq: 'acme' } }, capture: ['output'] },
  'my-worker::on-simulator',
)

// the live view of one simulator; one frame in flight, so a slow viewer drops frames
iii.observe(
  { function_id: 'ios-simulator::on-frame-event', args: { tenant: 'acme', udid: '5FEF…' }, capture: ['output'] },
  'my-worker::on-frame',
  { max_in_flight: 1 },
)
```

`ios-simulator::on-frame-event` rejects unknown args (`INVALID_ARGS`).
