# A laptop as a device

An engine refuses pages it wasn't told about. Allow this one in a
`config.yaml`:

```yaml
workers:
  - name: iii-worker-manager
    config:
      host: 127.0.0.1
      port: 49134
      allowed_origins: ["http://127.0.0.1:8080"]
```

Start it with `iii --config config.yaml`. In this folder run
`python3 -m http.server 8080 --bind 127.0.0.1`. Open
[the page](http://127.0.0.1:8080/?engine=ws://127.0.0.1:49134).
Change `engine` if yours has another local address. The page loads
`iii-browser-sdk` 0.28.2 from jsDelivr.

Use a local engine you trust. Each switch gives everyone on that engine
permission until you switch it off or close the page. Turn on Camera and ask
for a picture in namespace `laptop`. The browser may ask for permission.
The camera closes after one picture. The page shows the times of the last ten
photos and locations it sent, newest first.

Each switch starts off and registers its functions with `observable: false`.

- Camera offers `camera::list` and `camera::capture`. Small pictures only.
  Omit `camera` for the first camera. No match for `front` or `back` gives
  `NOT_AVAILABLE` unless you give another choice in a list. The page skips
  failures and black frames, in the order you gave. The browser
  sets the order for the default and cannot tell whether the lid is shut.
  The page refuses uploads and person checks.
- Location offers `location::current`.
- Notifications offers `notification::show`. The system shows that something
  came from iii. Read the words on the page. A tap returns to the page.

## Limits

This page has no sign-in. A camera needs HTTPS or localhost. The browser may
hide camera names and ids until it has permission. Use in a background tab
hasn't been tried.

The browser SDK sends handler errors as `invocation_failed`. Read the
[refusal at the start of the message](../README.md#when-a-device-refuses).
Close the tab to disconnect.

## Test

From `crates/device-contract`, with Node 22, iii and Chromium installed:

```sh
npm install --no-save --package-lock=false --prefix . @playwright/test@1.61.1 ajv@8.21.0 iii-browser-sdk@0.28.2
node tests/example.mjs
```

Set `III_ENGINE_BIN` if iii is outside the path. Playwright uses full
Chromium in headless mode. The headless shell denies notifications. Set
`PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH` to use another Chromium. The test
starts its own engine, serves the SDK from disk and uses a camera made up
by Chromium. It checks the fixtures and the answers against the JSON schemas.
