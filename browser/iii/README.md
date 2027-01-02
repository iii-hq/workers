# browser, in iii

Tabs that agents and people share, in one Chromium (or Lightpanda, or Obscura) that this worker starts and drives over the DevTools protocol. It also fetches, crawls and maps sites (`fetch`, `dynamic-fetch`, `crawl`, `map` and others), and reads HTML without a browser (`css`, `xpath`, `find`, `to-markdown` and others).

`sh build.sh` builds it, with the pages from `../ui` and `../native-ui`. Until then `dist` holds empty stand-ins.

## What differs

- The `programs` worker runs the browser and all other programs. Paths count from the folder of `ide`, which starts them.
- The DevTools client is this worker's own. A navigation that is still loading gives way to the next one, as in a browser. The original held the next one back, for up to 30 seconds.
- `evaluate` and `execute` answer with the text of what the script threw. The original gave a dump of the protocol's record, or only `Uncaught`.
- After a navigation that became a download, the page is not loaded again.
- Settings that this worker does not know are refused. The original left them out. The old form with everything under `browser` is not read.
- Idle tabs are looked at every few seconds, not at the exact moment.
- `III_BROWSER_CDP_HOSTS` narrows which DevTools addresses this worker may connect to. Its own browser always has to be at 127.0.0.1.
- `sessions::attach` and `tabs::list` take `http://` and `ws://` addresses only, not `https://` and `wss://`.
- A tab that nobody watches gets no new frame after a navigation or a resize.
- Recordings need `ffmpeg` where `ide` runs.
- The installs run `curl`, `unzip` (`ditto` on a Mac) and `tar`. They tell no progress while they unpack. Two workers that install at once do not wait for each other; each puts its own copy in place in one step. Windows is not supported.
- `render-html` starts a new Chromium for each page, and talks to it over a port of this machine, not over a pipe. A script looks at its memory five times a second. The free memory is that of the whole machine or its root control group. Wrong arguments give `bad_request` in other words.
- `kind` of `describe` and `format` of `to-markdown` take only the words in their schema. The refusal of another word reads differently, and the original read any other `kind` as `xpath`.
- Patterns (`text_regex`, `find-by-regex`) are those of iii, not of Python: no look-around, back references, conditions, possessive parts or `\N{..}`, and other texts for a wrong one. The same holds for `regex`, `include_paths` and `exclude_paths`.
- In `to-markdown`, a `plaintext` element is read once, not twice.
- `chromium_provider`: the archive is loaded by `curl` and unpacked by a shell script of this worker. Two workers with one cache do not wait for each other. A variable that `ide` refuses (`HOME`, `PATH`) fails the launch of that build, and the browser's own Chromium starts.

Fetching and scraping:

- HTTP is HTTP/1.1 only. Parameters, form fields and cookies go out in the order of their names, because a `Map` has no other.
- Pages in UTF-8, UTF-16 and the encodings of one byte are read. Shift_JIS, GBK, GB18030, Big5, EUC-JP, EUC-KR and ISO-2022-JP fail and say so.
- A scraping Chromium listens on a free port of this machine, not on a pipe. In safe mode all it asks for goes through a gate in this worker, which checks each address and connects to the one that it checked.
- `proxy` is a text only, not an object. The order of the stealth switches differs.
- Parameters that the original took without naming them are in the schemas now: `auth` of `fetch`, and those of `session-open`, `session-fetch` and `crawl`.
- `screenshot-url`: Chromium draws each tile at its size, since `image_resize::resize` can only cut out the middle.
- `format` of PDF and Office files goes through `document::to-markdown`. Without the `document` worker it fails and says so.
- `map` reads only the first part of a `.gz` file that has several. A `crawl` counts no `dropped_events`: a target that does not answer is only logged, as before.
- `adaptive` keeps its elements in the file of `adaptive_storage_path`, which the `database` worker opens under the name `browser-scrapling`. The site comes from the Public Suffix List of 2026-05-13, a little newer than before. Attributes are compared in the order of their names, so a score can differ a little.

## What is not there yet

- The live view over WebRTC: `stream::start`, `stream::answer`, `stream::renew`, `stream::stop`. Nobody has them. `live_view: webrtc` only logs a warning. Frames and screencasts work.
- The TLS and HTTP/2 fingerprint of a browser. In `security_mode: compat`, `fetch`, `map`, HTTP sessions and the HTTP tier of `crawl` and `auto-fetch` answer `browser::fetch compat HTTP engine is not compiled into this binary`. The browser tiers work in both modes.
- `replace()` and `tokenize()` in XPath are refused as invalid.

## What was tried

`python3 tests/beside.py` asks the original and this worker the same, each with a Chromium of its own and on pages of a local server: tabs, history, reading, acting, scripts, cookies, pictures, styles, uploads, downloads, a recording, `render-html`, `fetch`, `dynamic-fetch`, `auto-fetch`, `map`, `crawl`, `screenshot-url`, a scraping session in a browser, a killed browser, and that no program is left at the end. The answers are the same but for the differences above. The screencast, `render-pdf-page` and the recorded answers for reading HTML were compared before.

Not tried: the installs, `sh/keep_build.sh`, which installs the build of a provider and removes old ones, all of `chromium_provider` but the check of its answer, `adaptive` with a real database, an observer of `on-crawl-item`, `cdp_url`, the solving of Cloudflare, `document::to-markdown`, `sessions::attach`, `run`, Lightpanda and Obscura.
