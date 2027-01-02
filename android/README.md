# android

Android emulators on the iii bus. Start this machine's virtual devices without a
window, watch them live, and drive them with touch, buttons and typing. Agents
use the same functions as for [`ios-simulator`](https://github.com/iii-hq/workers/tree/main/ios-simulator).

**Real phones are never listed or touched.** The worker runs an adb server of
its own, told to look for no phone, neither on a cable nor on the network, and
talks only to emulators it started. An adb too old to do as it is told is
refused. Android Studio's adb server and emulators stay as they are.

## Install

```bash
iii call compose::add worker=android
```

It needs, on macOS or Linux:

- the Android SDK with **Platform-Tools** (31 or newer) and **Emulator**, as Android Studio
  installs them. The worker finds it by `ANDROID_HOME` or where Android Studio
  puts it. It never downloads an SDK or system image.
- a virtual device with Android 10 or newer, made in Android Studio's **Device
  Manager**. Key chords such as `ctrl`+`a` need Android 12.
- on Linux, the right to use KVM: `sudo usermod -aG kvm $USER`, then sign in
  again.

A running emulator takes about 4 GB of memory.

## Quickstart

```bash
iii call android::devices::list
# -> { "devices": [{ "udid": "Pixel_7", "name": "Pixel 7", "state": "Shutdown", … }] }
iii call android::devices::boot udid=Pixel_7 --timeout-ms 180000

# Look, then act in the screenshot's pixels
iii call android::screenshot udid=Pixel_7
iii call android::gesture --json '{"udid":"Pixel_7","kind":"tap","x":540,"y":1200}'
iii call android::type --json '{"udid":"Pixel_7","text":"hello"}'

# Or read the screen as text, and tap what a line names
iii call android::observe udid=Pixel_7
# -> … [ref=e4k2] button "Network & internet" …
iii call android::tap udid=Pixel_7 ref=e4k2

iii call android::button udid=Pixel_7 button=back

iii call android::open-url udid=Pixel_7 url=http://10.0.2.2:3000
iii call android::apps::launch udid=Pixel_7 bundle_id=com.android.settings
iii call android::devices::shutdown udid=Pixel_7
```

`udid` is the virtual device's name in Android Studio's files. On the device,
`localhost` is the device itself; the machine it runs on is `10.0.2.2`.

- **Starting** waits up to 150 seconds. A device that takes longer comes back as
  `Booting` and goes on starting: that is no error.
- **Emulators outlive the worker.** After a restart it finds them again.
- **A recording** is a `.webm` the emulator writes itself
  (`android::recording::start`, `stop`). It ends by itself after
  `max_recording_seconds`, when the device is shut down, and, if an agent started
  it, when a person takes control. It also ends
  when the disk gets fuller than `min_free_disk_gb` allows. The emulator can't
  write into a folder with a space in its path.
- **Every start is a cold one.** The worker neither loads nor saves a snapshot,
  which would bring old data back and take gigabytes. Apps and data on the
  device stay.

## The screen as text

`android::observe` gives what an app says of its screen to a screen reader: an
element per line, each with a ref. The app's words come in their own text block
after a warning. `android::tap` taps the element of a ref. A change of control
cancels a tap in progress, even if control comes back during the reading.

- **A ref belongs to whoever read the screen**, a chat or a person, and only the
  newest reading counts, for 10 minutes.
- **Before the tap the screen is read again.** Nothing is tapped when any of its
  words have changed, when a keyboard or another window lies over the element,
  when Android doesn't say what lies there, or when something else is being done
  on the device. The error says why, and
  `android::gesture` taps by coordinate all the same.
- **It takes seconds**: 2 to 4 for a reading on an emulator, and a tap needs one.
  Android reads only a screen that rests. One that keeps moving, such as a
  running timer, takes longer or can't be read.
- **What is typed into a field is never told**, only whether there is something.
- **A locked device is neither read nor tapped** this way.
- **On a screen that is turned**, refs can't be tapped yet.
- **Before Android 16** more taps are refused, and a field named only by its hint
  has no name: Android tells less there. How Android says what lies
  over a screen is taken from the sources of 16 and 17; where another version
  says it differently, nothing is tapped by ref.

## What it can't do yet

| | |
|---|---|
| Letters that keys can't type (`日`, `ł`, an emoji) | the text is refused as a whole, before anything is typed. `ü`, `é`, `ñ`, `ç` and `ß` work from Android 12 on |
| A screen that forbids pictures (a PIN, a payment) | no picture, and the live view stands still while it is shown: Android keeps it from this worker, too |
| Creating, erasing and deleting devices | not there; use Android Studio |
| Tenants | one, `default` |
| A tap by ref on a screen that changes in the last moment | between the second reading and the tap an app can still change its screen, and the tap lands on what is there then |
| A tap by ref when the emulator hangs just then | it can arrive after the caller was told that there was no answer |

## Live view

With `live_view: pictures` (the default), the worker sends a JPEG when the
screen changes. It refuses `android::video` and downloads nothing.

With `live_view: video`, a person can open `android::video` for H.264 video.
The first request downloads the unchanged
[scrcpy 5.2 server](https://github.com/Genymobile/scrcpy/releases/tag/v5.2)
([Apache-2.0](https://github.com/Genymobile/scrcpy/blob/v5.2/LICENSE)) over
HTTPS into `data_dir`. The worker limits the download to 2 MiB, checks the
release's SHA-256 before each use and checks the copy on the emulator again.
It runs the server as the adb shell user from a file under `/data/local/tmp`.
It installs no app and opens no listening port. Audio, clipboard sync, turning
the screen on, keeping it awake, showing touches and turning it off on exit are
disabled.

Viewers share one server per emulator. A new viewer gets the last whole
picture and the changes since, or waits for the next whole picture if those
exceed 8 MiB or 180 pictures. The stream ends when the last viewer leaves,
control changes, the device goes away or the worker shuts down. The worker
removes the server file from the emulator when it can still reach it.
Before upload it saves the server ID under `data_dir/video`. After a crash
it checks that ID, the server class and the jar path before stopping a
leftover process on the emulator.

Video can show what a person types, so the call cannot be observed, and no
chat's agent can open the stream or act through it: `android::video`,
`android::rotate` and a touch on the video are refused to every chat. A program
that connects to iii by itself counts as a person. While video runs,
`android::rotate` turns the screen. The page
sends the size of the picture with each video touch. If taking control just ended the video, the
worker scales the touch to the screen or refuses it if the screen turned.
The page must take control before touching. A late release from an earlier
turn leaves the current viewer's fingers alone. Agents can use
`android::observe`, `android::tap`, `android::gesture` and `android::type`.

**A lock can appear in the video before Android reports it.** The worker
checks for an unlocked screen before opening video, once a second during
video, and before a touch begins or the screen turns. A finger that moves goes by
the check of the last two seconds. A check that takes over 800 ms fails
closed. No picture goes out on a check older than two seconds. A lock or
screen-off event from Android can stop video sooner. Losing that listener
also ends video. The page can still use JPEGs. Android's restrictions on
screen capture apply to both modes.

The video tests use a stand-in adb server and made-up frames. Starting
scrcpy, decoding the picture, touching, rotating and cleanup have yet to be
tried on a running Android device.

## In the console

**Android emulators** lists the devices and shows one live: click to touch, drag
to swipe, type while the screen is focused, and use Back, Home, Recent apps and
Lock above it. While an `ios-simulator` runs whose page shows Android's devices
too, this one adds none of its own.

## Who has control

A person at a console can take control of a device (`android::control`). Until
they give it back, everybody else's gestures, typing, apps, starts, shutdowns
and screenshots are refused with `busy: a person has control of this device`.
What is under way ends first, and lifts its finger. Control ends by itself after
60 seconds unless it is renewed, and no chat can take it.

Between chats, the first one uses the device: agents of other chats are refused
with `in use`, until that chat did nothing there for
`chat_hold_minutes` or the device is shut down. They may still take screenshots. The rules are those of
`ios-simulator`.

## Memory and disk

A device an agent started is shut down when nobody used, recorded, controlled or
watched it on the page for `idle_shutdown_minutes`; the small preview doesn't count as
watching. One a person started never is. A start is refused
with the numbers when memory or disk are short, and nothing is shut down to make
room; a person can start it all the same (`anyway`). `android::storage` tells
what each device takes, and what devices that are gone left behind;
`android::media::delete-left-over` deletes the latter for good.

## Configuration

Stored in the `configuration` worker under `android`. Every field applies to the
next operation; an emulator that runs keeps the adb server it was started with.

| Field | Default | Meaning |
|---|---|---|
| `data_dir` | `data/android` | Screenshots, recordings, emulator logs, and which emulators run |
| `sdk_dir` | `""` | Android SDK; empty means `ANDROID_HOME`, or where Android Studio puts it |
| `adb_port` | `5137` | Port of the worker's own adb server. 5037 is refused: that server knows this machine's phones |
| `max_booted` | `1` | Emulators running at once |
| `live_view` | `pictures` | `pictures` for JPEGs or `video` to allow scrcpy on the emulator |
| `stream_fps` / `stream_max_dimension` / `stream_quality` | `10` / `1000` / `70` | JPEGs per second at most, longest edge, JPEG quality |
| `max_recording_seconds` | `600` | Recordings stop by themselves after this |
| `chat_hold_minutes` | `10` | Other chats' agents wait until the chat that uses a device did nothing there for so long; `0` lets all of them act |
| `idle_shutdown_minutes` | `30` | Shut down what an agent started and nobody used for so long; `0` never |
| `memory_per_device_mb` | `3000` | Memory that has to be free before a start; `0` doesn't look |
| `min_free_disk_gb` | `5` | Room that stays free on the disk: below it nothing is started or recorded; `0` doesn't look |
| `max_media_gb` | `5` | Screenshots and recordings together: beyond it no new recording starts; `0` has no limit |

## Observable functions

Each event is a call of a private function whose handler returns the event: only
this worker calls them. Nothing is built for a function nobody observes.

| Function | Args | Event |
|---|---|---|
| `android::on-device-changed` | none; filter on `input.udid` | `{ event_id, tenant, udid, name, state, previous_state, change, chats, preview, timestamp }` when a device is added, removed, started or shut down, or a person takes control of it or gives it back (`change: "control"`), or a recording begins or ends (`change: "recording"`) |
| `android::on-media-changed` | none; filter on `input.udid` | `{ event_id, tenant, udid, name, kind, change, timestamp }` when a screenshot or recording is saved or deleted |
| `android::on-frame-event` | `{ tenant?, udid? }` | `{ event_id, notice, tenant, udid, data, width, height, device_width, device_height, seq }`, one JPEG of the live view, while someone renews `android::watch` every few seconds (the lease lasts 15s) |
| `android::on-activity` | none; filter on `input.udid` | `{ event_id, tenant, udid, function, by_a_chat, chats, timestamp }` after a caller drove a device; `chats` are the agent's chat and the one that started it, and the live preview shows only there |
