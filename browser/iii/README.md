# browser, in iii

Tabs that agents and people share, in one Chromium (or Lightpanda, or Obscura) that this worker starts and drives over the DevTools protocol. It also reads HTML without a browser (`css`, `xpath`, `find`, `to-markdown` and others).

`sh build.sh` builds it, with the pages from `../ui` and `../native-ui`. Until then `dist` holds empty stand-ins.

## What differs

- The browser runs as a program of the `shell` worker (`shell::program::open`), and `shell::exec` looks for it, so `shell` is a dependency. Paths count from the folder of `shell`.
- The DevTools client is this worker's own. A navigation that is still loading gives way to the next one, as in a browser. The original held the next one back, for up to 30 seconds.
- `evaluate` and `execute` answer with the text of what the script threw. The original gave a dump of the protocol's record, or only `Uncaught`.
- After a navigation that became a download, the page is not loaded again.
- Settings that this worker does not know are refused. The original left them out. The old form with everything under `browser` is not read.
- Idle tabs are looked at every few seconds, not at the exact moment.
- `III_BROWSER_CDP_HOSTS` narrows which DevTools addresses this worker may connect to. Its own browser always has to be at 127.0.0.1.
- `sessions::attach` and `tabs::list` take `http://` and `ws://` addresses only, not `https://` and `wss://`.
- A tab that nobody watches gets no new frame after a navigation or a resize.
- Recordings need `ffmpeg` where `shell` runs.
- The installs run `curl`, `unzip` (`ditto` on a Mac) and `tar` through `shell`. They tell no progress while they unpack. Two workers that install at once do not wait for each other; each puts its own copy in place in one step. Windows is not supported.
- `render-html` starts a new Chromium for each page, and talks to it over a port of this machine, not over a pipe. A script looks at its memory five times a second. The free memory is that of the whole machine or its root control group. Wrong arguments give `bad_request` in other words.
- `kind` of `describe` and `format` of `to-markdown` take only the words in their schema. The refusal of another word reads differently, and the original read any other `kind` as `xpath`.
- Patterns (`text_regex`, `find-by-regex`) are those of iii, not of Python: no look-around, no back references, other texts for a wrong one.
- In `to-markdown`, a `plaintext` element is read once, not twice.

## What is not there yet

A call of these says that nobody has them:

- `fetch`, `auto-fetch`, `dynamic-fetch`, `stealthy-fetch`, `screenshot-url`, `session-open`, `session-list`, `session-fetch`, `session-close`, `crawl`, `crawl::items`, `map`, `on-crawl-item`.
- `inject-guidance`: its text sends agents to those functions. `inject_guidance` and the other settings under `scrapling` change nothing.
- The live view over WebRTC: `stream::start`, `stream::answer`, `stream::renew`, `stream::stop`. `live_view: webrtc` only logs a warning. Frames and screencasts work.

These are there and do a part:

- `regex`, and `regex` in the selectors of `extract` and `find-similar`: with a pattern that is in the text they fail and say so. Without one they answer as they should.
- `adaptive: true` of `css`, `xpath` and `extract` fails and says so.
- `replace()` and `tokenize()` in XPath are refused as invalid.
- `chromium_provider` is not asked. A warning is logged, the browser starts its own Chromium, and `chromium::status` says `unasked`.

## What was tried

Against a local Chrome: the functions for tabs, the screencast and the drawing of `render-html` and `render-pdf-page`. Not tried: anything that goes through `shell` (starting the browser, recordings, installs, the whole of `render-html`), `sessions::attach`, `run`, Lightpanda and Obscura. Of the 135 recorded answers for reading HTML, 113 are the same; the others are in the lists above.
