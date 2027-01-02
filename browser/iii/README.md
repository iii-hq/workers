# browser, in iii

Tabs that agents and people share, in one Chromium (or Lightpanda, or Obscura) that this worker starts and drives over the DevTools protocol.

## What differs

- The browser runs as a program of the `shell` worker (`shell::program::open`), and `shell::exec` looks for it, so `shell` is a dependency.
- The DevTools client is this worker's own. A navigation that is still loading gives way to the next one, as in a browser. The original held the next one back, for up to 30 seconds.
- `browser::evaluate` and `browser::execute` answer with the text of what the script threw. The original gave a dump of the protocol's record, or only `Uncaught`.
- After a navigation that became a download, the page is not loaded again. The original did that to free its library.
- Settings that this worker does not know are refused. The original left them out. The old form with everything under `browser` is not read.
- Idle tabs are looked at every few seconds, not at the exact moment.
- `III_BROWSER_CDP_HOSTS` narrows which DevTools addresses this worker may connect to. Its own browser always has to be at 127.0.0.1.

## What is not there yet

These functions do not exist here, so a call of them says that nobody has them:

- Live view: `screencast::start`, `screencast::stop`, `frame`, `stream::start`, `stream::answer`, `stream::renew`, `stream::stop`. `on-frame-event` is there and is never called. `live_view: webrtc` only logs a warning. `resize` sends no new frame.
- `recording::start`, `recording::stop`.
- `run` (the judge), `render-html`, `render-pdf-page`.
- `sessions::attach`, `tabs::list`.
- `chromium::status`, `chromium::install`, `obscura::install`, `on-chromium-install-progress`. An Obscura that is missing is not installed by itself. Some error texts still name these functions.
- All of Scrapling: `extract`, `css`, `xpath`, `regex`, `find`, `find-by-text`, `find-by-regex`, `find-similar`, `describe`, `to-markdown`, `fetch`, `auto-fetch`, `dynamic-fetch`, `stealthy-fetch`, `screenshot-url`, `session-open`, `session-list`, `session-fetch`, `session-close`, `crawl`, `crawl::items`, `map`, and `inject-guidance`. The `scrapling` settings are read and change nothing.
- The screens: the pages of `ui/` and `native-ui/`, and `native-ui`.
- `chromium_provider` is not asked. A warning is logged and the browser starts its own Chromium.
- `on-config-change`: settings count from the next call on without it.
