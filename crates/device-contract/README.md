# device-contract

What an app offers of the device it runs on, so that an agent can use it: where
the device is, whether somebody is there, a photo, a notification, opening an
app. A person writes "take the file from the downloads here" or "take a
picture of this", and the agent reaches "here".

The Rust programs in this repo use this crate; the apps in other languages read
`schemas/`, one JSON file for each function, and test themselves on
`fixtures/cases.json`: requests and answers that every app reads the same way,
the limits of a photo, a place and a text among them. Try the [example
page](example) on a laptop.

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
| `presence` | `presence::current` | `{}` → `{ here, since_ms, verified }` |
| | `presence::on-changed` | event, the same `Presence`, once at each change |
| `camera` | `camera::list` | `{}` → `{ cameras: [{ id, name, facing?, connected }] }` |
| | `camera::capture` | `{ camera?, require_person?, upload?, include_location? }` → `{ content: [image], details: { camera_id, width, height, taken_at_ms } }` or `{ camera_id, width, height, taken_at_ms, size_bytes, sha256, has_location }` |
| `notifications` | `notification::show` | `{ id, revision?, title, body?, silent?, session_id? }` → `{ shown }` |
| | `notification::withdraw` | `{ id, revision? }` → `{ withdrawn }` |
| `apps` | `apps::open` | `{ app }` or `{ url }` → `{ opened }` |

- **Private.** Register `location::current`, `presence::current`, `camera::list`,
  `camera::capture` and `notification::show` with `observable: false`. The
  answers go to the caller alone, and the words to the person.
  `location::on-changed` gives the position
  to everyone who may observe it, which is why it is an ability of its own. Keep
  the payloads of these calls and both events out of traces with the SDK's
  switch for one function (`trace_payloads(false)` in Rust). A caller records
  its side by its own settings.
- **Presence** is off at first. A person gave input in the last five minutes,
  the screen is unlocked and a display is on. Then `here` is true. The lid can
  be shut with another display on. An agent moving the mouse doesn't count.
  If the device can't tell the two apart, it gives its estimate with
  `verified: false`. `since_ms` is when `here` last changed, in Unix milliseconds.
  The app calls `presence::on-changed` once when `here` or `verified` changes.
  Whoever may observe it learns when somebody is there, never what they do.
  Both functions share a switch because asking again and again tells as much
  as observing, and unlike location, presence never says where.
- **Which camera.** A built-in camera under a closed lid has `connected: false`.
  Omit `camera` for the first connected one in the order the person set.
  If `front` or `back` has no match, try the next choice the caller gave or
  give `NOT_AVAILABLE`. Never switch to a camera the caller didn't ask for.
- **One picture.** Give an id, `front`, `back` or a list of those. Try in the
  caller's order, skipping disconnected or failed cameras and all-black
  pictures. Show each use. Only the first picture that fits leaves the device.
  The answer names its camera. If another app has the camera, or this device
  refuses photos while sharing its screen, give `NOT_AVAILABLE`.
- **A person in the picture.** With `require_person: true` (off by default)
  check on the device before anything leaves it. Keep trying until somebody
  is in the picture. If none fits, give `NOBODY_THERE` if at least one check
  found nobody, otherwise `NOT_AVAILABLE`, also when the device can't check.
- **A photo** comes as an image block, as from `computer::screenshot`, so an
  agent sees it: a JPEG, upright, without the place it was taken, and at most
  200,000 characters of base64. The app lowers the quality, then the size,
  until it fits.
- **Waiting for a person.** The device decides which photos need a button
  press on the device. `WAITS_FOR_PERSON` means a picture was taken and
  nothing left the device. Don't retry. Only the device shows why. While one
  picture waits, another call gets the same code without taking a second one.
  Keep the link short-lived even then. If the person agrees in time, upload
  to the original address. The caller checks the key with `storage::headObject`.
  On refusal or expiry the device deletes the picture and sends nothing.
  This often loses a waiting picture by design. A device with this rule asks
  for `upload`. Without it, delete the picture at once because there's no way
  to deliver it later.
- **A limit for everyone.** The person can allow, for example, one photo in
  30 minutes across all callers. An earlier call gets `NOT_ALLOWED_YET`.
  Without a known wait a person must allow the photo on the device first.
  Don't retry on a timer.
  Only pictures that left or may have left count. A lost upload answer counts.
  A waiting photo, a failed camera and `NOBODY_THERE` don't.
  For a yes to one caller the device trusts only an identity the engine stamps
  from a sign-in. Without a signed-in identity the device never remembers a
  yes for one caller. It asks the person each time or refuses.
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

## When a device refuses

No function unlocks a device. Each function's `error_codes` lists its
refusals. Send the code in `code` and what the person can do in `message`.
Rust keeps `Error::Remote` and Node keeps a thrown `InvocationError`. The
browser SDK sends `invocation_failed`. There, start the message with the
upper-case code, a colon and one space, as in `NOT_AVAILABLE: Check the camera.`

For a timed `NOT_ALLOWED_YET`, put `retry_after_ms=NUMBER` and one space
before the words, after any code prefix. Use a positive decimal count of
milliseconds without a sign or leading zeros. Reserve `retry_after_ms` for
that prefix. For example, the browser sends
`NOT_ALLOWED_YET: retry_after_ms=3000 Try again later.`

Give `FunctionSpec::read_refusal` the SDK's code and message before formatting.
Only the result has a `retry_after_ms` field, omitted when the wait is unknown.
`wire_error_schema` describes the two fields sent. `read_error_schemas` describe
the camera's two kinds of wait after reading. An unrecognized error stays an
error. The cases give both `wire` and `read`.

## An original photo

The caller asks [storage](../../storage) for `storage::presignUrl` with a
`bucket`, a new `key`, `method: "PUT"`, `content_type: "image/jpeg"` and
`if_none_match: "*"`. The last one prevents replacing a file. Keep the link's
life short. Pass the answer's `url` and `headers` as `upload`.

The device checks the address with `is_upload_allowed` before sending anything.
The person sets the allowed origins on the device. At first only the engine's
origin is allowed, with `wss` read as `https` and `ws` as `http`. Scheme, host
and port must all match. Only loopback may use HTTP. No user name or password.
Otherwise the device refuses with `UPLOAD_NOT_ALLOWED`.

The original JPEG names the camera and gives the date with its UTC offset
in EXIF `DateTimeOriginal` and `OffsetTimeOriginal`. Remove the place unless
`include_location: true` and the device's `location` switch is on.

A signed link can be used again until it expires. Send one JPEG by PUT with
the headers as given. Accept only `Content-Type: image/jpeg`, `If-None-Match: *`
and `x-goog-if-generation-match: 0`. Send no credentials or cookies. Never log
the link or follow a redirect.

After a successful PUT return the size and SHA-256 of the bytes sent (lower
case hex), dimensions, time, camera id and whether the place is in the file.
No image block. A 412 means the file is there already. Return that receipt
only on a retry of the same bytes to the same key in this call after a lost
PUT answer. Otherwise a failed upload gives `NOT_AVAILABLE`.

The file may be there even after `NOT_AVAILABLE`. Before asking for another
photo, the caller checks the bucket and key with `storage::headObject`.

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
