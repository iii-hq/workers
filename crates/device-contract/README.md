# device-contract

What an app offers of the device it runs on, so that an agent can use it: where
the device is, a photo, a notification, opening an app. A person writes "take
the file from the downloads here" or "take a picture of this", and the agent
reaches "here".

The Rust programs in this repo use this crate; the apps in other languages read
`schemas/`, one JSON file for each function, and test themselves on
`fixtures/cases.json`: requests and answers that every app reads the same way,
the limits of a photo, a place and a text among them.

## How a device joins

- **The app registers the functions itself,** on the connection it has anyway.
- **A device is a namespace.** `camera::capture` in namespace `pixel` is the
  phone's camera. The app sets it with the SDK's `namespace` option, from the
  name the person gave the device, and never registers in `default`.
- **One switch per ability,** set on the device and off at first. The functions
  of an ability that is off are not registered.
- **One access token per device,** so that a lost phone can be shut out alone.
  Behind [`rbac-proxy`](../../rbac-proxy), the auth function answers a device's
  token with its `registration_namespace`, and the registration hook admits
  `registers(abilities)`, by exact id, beside the targets of the app's own
  observers.

A caller finds out what a device offers from `engine::functions::list`, whose
rows name the namespace.

What iii's workers do already keeps their ids: a computer that also runs `ide`,
`system` or `computer` with `III_NAMESPACE` set has `shell::exec`,
`system::snapshot` and `computer::screenshot` in the same namespace. The engine
refuses a second registration of a function in one namespace, so each function
of a device has one provider.

## Functions

| Ability | Function | |
| --- | --- | --- |
| `location` | `location::current` | `{ max_age_ms? }` → `{ latitude, longitude, accuracy_m, measured_at_ms }` |
| `movement` | `location::on-changed` | event, the same `Location`, when the device moved noticeably |
| `camera` | `camera::capture` | `{ camera?: "back" \| "front" }` → `{ content: [image], details: { width, height, taken_at_ms } }` |
| `notifications` | `notification::show` | `{ id, revision?, title, body?, silent?, session_id? }` → `{ shown }` |
| | `notification::withdraw` | `{ id, revision? }` → `{ withdrawn }` |
| `apps` | `apps::open` | `{ app }` or `{ url }` → `{ opened }` |

- **Private.** Register `location::current`, `camera::capture` and
  `notification::show` with `observable: false`: the answers go to the caller
  alone, and the words to the person. `location::on-changed` gives the position
  to everyone who may observe it, which is why it is an ability of its own. Keep
  the payloads of all four out of traces with the SDK's switch for one function
  (`trace_payloads(false)` in Rust); a caller records its side by its own
  settings.
- **A photo** comes as an image block, as from `computer::screenshot`, so an
  agent sees it: a JPEG, upright, without the place it was taken, and at most
  200,000 characters of base64. The app lowers the quality, then the size,
  until it fits.
- **When the device can't,** the error's `code` says why, and its message says
  what the person can do: `PERMISSION_MISSING`, `DEVICE_LOCKED`,
  `APP_NOT_IN_FRONT`, `LINK_NOT_ALLOWED`, `TOO_MANY` or `NOT_AVAILABLE`. No
  function unlocks a device.
- **A notification never rings twice.** The app remembers each `id` it showed,
  with its highest `revision`, for a day at least, also after the person put it
  away. The same or a lower `revision` changes nothing and rings nothing; a
  higher one replaces the words. So a caller whose answer was lost asks again
  with the same two.
- **What is withdrawn stays over.** `notification::withdraw` may arrive before
  its `show`. The app remembers the `id` as over up to that `revision`, also one
  it never saw, and a later `show` rings only with a higher one.
- **Whether it was shown.** `shown: true` means that the system took it, not
  that anybody saw it. It surely wasn't shown after `shown: false`, one of the
  codes above and `function_not_found`: nothing is remembered then, and the same
  call may ring later. Any other error, such as a timeout, means that nobody
  knows: ask the same device again.
- **An `id` is the caller's own,** such as a random one: any caller can replace
  or withdraw a notification by it.
- **A notification is words and nothing else,** since any caller can send one.
  The app shows it as from iii, in plain text and with characters nobody sees
  written out. No link, button, picture or sound comes from the caller, and a
  tap opens iii, at the chat of `session_id` if there is one. A locked screen
  says only that there is something new from iii, unless the person allowed more
  on the device. The app limits how many ring in a minute, for all callers
  together, and answers `TOO_MANY` beyond that. `silent` ones and withdrawals
  don't count, so that a correction still arrives.
- **Links are web links.** `apps::open` takes `http` and `https` with a host,
  and refuses any other with `LINK_NOT_ALLOWED`: a link of an app's own can make
  it send, buy or delete without another tap. Refused too are a name or password
  before the host, and characters nobody sees. The page or the app behind a web
  link can still act, as when the person opens it, so switching on `apps` is a
  yes to that.
- **Leave alone what you don't know in a request.** The engine adds
  `_caller_worker_id` to the calls workers make, so an app that refuses unknown
  fields refuses nearly every call. A request that is none (`invalid` in the
  cases) gets an error in words.

## What a phone doesn't allow

- An iPhone or iPad opens links, not apps by their id. Phones let an app use the
  camera, and mostly the location and opening something else, only while the
  person has it in front of them: `APP_NOT_IN_FRONT`.
- A phone's system pauses apps in the background, and with them their
  connection. So `notification::show` reaches a phone whose app is connected; it
  is no push service for one that is asleep.
- A device that is away has no functions on the engine. Once the engine noticed,
  which can take up to its `idle_timeout_ms` (60 s by default), a call fails
  with `function_not_found`. Nothing is kept for later.
