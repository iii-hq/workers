# device-contract

What an app offers of the device it runs on, so that an agent can use it: where
the device is, a photo, a notification, opening an app. A person writes "take
the file from the downloads here" or "take a picture of this", and the agent
reaches "here".

The Rust programs in this repo use this crate; the apps in other languages read
`schemas/`, one JSON file for each function, and test themselves on
`fixtures/cases.json`: requests and answers that every app reads the same way.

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
| `notifications` | `notification::show` | `{ title, body?, url? }` → `{ shown }` |
| `apps` | `apps::open` | `{ app }` or `{ url }` → `{ opened }` |

- **Private answers.** Register `location::current` and `camera::capture` with
  `observable: false`: their answers go to the caller alone.
  `location::on-changed` gives the position to everyone who may observe it,
  which is why it is an ability of its own. Keep the payloads of all three out
  of traces with the SDK's switch for one function (`trace_payloads(false)` in
  Rust); a caller records its side by its own settings.
- **A photo** comes as an image block, as from `computer::screenshot`, so an
  agent sees it: a JPEG, upright, without the place it was taken, and at most
  200,000 characters of base64. The app lowers the quality, then the size,
  until it fits.
- **When the device can't,** the error's `code` says why, and its message says
  what the person can do: `PERMISSION_MISSING`, `DEVICE_LOCKED`,
  `APP_NOT_IN_FRONT`, `LINK_NOT_ALLOWED` or `NOT_AVAILABLE`. No function
  unlocks a device.
- **Links are web links.** `apps::open` and `notification::show` take `http` and
  `https` with a host, and refuse any other with `LINK_NOT_ALLOWED`: a link of an
  app's own can make it send, buy or delete without another tap. Refused too are
  a name or password before the host, and characters nobody sees. The page or
  the app behind a web link can still act, as when the person opens it, so
  switching on `apps` is a yes to that.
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
