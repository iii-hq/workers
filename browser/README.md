# browser

A browser on the [iii engine](https://github.com/iii-hq/iii) bus: one shared
Chromium with tabs, a persistent profile (cookies, logins, storage) under
`data/browser`, tabs that survive restarts, and incognito tabs that save
nothing. Agents open a tab (a *session*), read the page as an
accessibility-tree outline, click and type against element refs, and read the
page's own console and network history back as data. The single most
important thing it gives you: "why is my dev server page blank?" becomes
answerable, because the page's console errors are one
`browser::console::read` away. The [ADE](https://github.com/iii-hq/workers/tree/main/ade)
worker adds the human window: a Chrome-style tab strip over a streaming
viewport (Chromium-pushed screencast frames), an address bar, developer tools
behind the menu, and click-to-pick elements into chat.

It also carries a native Rust scraping surface, `browser::*`: HTTP
and browser fetching, screenshots, persistent sessions and BFS crawling, plus
CSS/XPath/regex queries, element search and HTML→Markdown that run over any
HTML string with no browser at all. See
[Scraping and HTML parsing](#scraping-and-html-parsing-browser) below.

## In the console

An agent reads a page as an accessibility outline (`browser::snapshot`) while
you watch the live viewport and console feed:

<a href="https://raw.githubusercontent.com/iii-hq/workers/main/browser/assets/snapshot.png">
  <img src="https://raw.githubusercontent.com/iii-hq/workers/main/browser/assets/snapshot.png" alt="browser::snapshot rendered as an accessibility outline beside the live viewport" width="100%" />
</a>

`browser::screenshot` renders the captured image inline in the chat card:

<a href="https://raw.githubusercontent.com/iii-hq/workers/main/browser/assets/screenshot.png">
  <img src="https://raw.githubusercontent.com/iii-hq/workers/main/browser/assets/screenshot.png" alt="browser::screenshot rendered as an inline image in the chat card" width="100%" />
</a>

Pick mode highlights the element under the cursor and drops it into the chat
composer as an actionable ref:

<a href="https://raw.githubusercontent.com/iii-hq/workers/main/browser/assets/pick.png">
  <img src="https://raw.githubusercontent.com/iii-hq/workers/main/browser/assets/pick.png" alt="pick mode highlighting an element and inserting it into the chat composer" width="100%" />
</a>

## In the iii app

The worker also publishes a native app, `browser::native-ui`: a bundle
built from [`native-ui/`](native-ui) by `build.rs` (next to the console UI),
embedded in the binary and served by its hash. The iii IDE app shows it as
the Browser app, on a phone, a tablet or the desktop:

- **The tabs** as a grid of small live pictures, with who has each page or its
  site. Whoever waits for the person comes first, incognito tabs have their own
  heading, a tab asleep stays asleep, and a closed one can be brought back.
- **The page**, live, with touch (a tap clicks, a drag scrolls, a long press
  holds a part of it) and the page's keyboard. The bar with the address lies over
  its foot on a phone or a tablet, and over the page on a computer. A line with
  it says who has the page and the newest step, with **Take over** and **Give it
  back**; a tap on it lists what the agent did.
- **A part of the page** that is held, or right-clicked on a computer: it is
  marked, and its words, its link or its HTML can be taken. A line written under
  it goes to the Chat of the agent that has the page.
- **The three dots**: reload, find, a picture and a recording, forward, the site
  as a phone or as a computer sees it, zoom, where the tab was, forgetting the site.
- **Recordings** ([Recording a tab](#recording-a-tab)). While a tab is recorded,
  its page and its place among the tabs say so, and by whom: an agent records too.
  *Stop* opens the video, with the agent's steps or what was pressed marked on it.
  From there it is shown to a conversation (as text: what it is, and how an agent
  gets to its file), put in Storage, shared or downloaded (up to 100 MB; 6 MB in
  an older iii app), or deleted.
  The screen says until when the worker keeps it, and, of one that isn't whole,
  why, in ffmpeg's words. All of them are one step from the tabs, those of one
  tab from its three dots.
- **What went wrong** on the page, each thing once and in words, with the request
  or the stack behind a tap, and a button that takes it to the Chat to be fixed.
  All of it is one step further: the **console and network** cards, which follow
  the page live.

Before taking a page error or a held part to the Chat, the app checks that
agents may use the profile. If the profile is closed or the check fails, the
app leaves the text on the page and puts nothing on the clipboard for Chat.

An iii app that draws no grid (its catalogue is older than 8) has the tabs as a
list, and one from before 9 has the bar under the page. How a worker ships such
an app is in [`docs/sops/native-ui.md`](../docs/sops/native-ui.md).

The app drives the same tabs as the console, through what the worker gives
a native viewer (details in
[Live view for native viewers](#live-view-for-native-viewers)):

- a named viewer with a lease (`viewer_id`, `lease_ms`), renewed while the
  page is on screen, so a phone that goes away stops holding the tab;
- `scale`, the screen's density, so frames are sharp up to `frame_density`
  (default 2; the app asks for 1 on a metered network);
- `browser::resize` with `mobile: true` and `fit: true` at the size of its
  view: the page sees a phone (touch, an Android user agent) and fills it;
- `browser::act` for a person's own taps and drags (the worker draws
  nothing into the page; `ghost_cursor` is accepted and ignored).

## Tabs, sleep, and incognito

A session is a tab in the worker's browser. Tabs share one Chromium process
and one profile, so a login in one tab is a login in all of them, exactly as
in a browser; to keep logins apart, use [profiles](#profiles). Regular tabs are saved to `<data_dir>/tabs.json` (url, title,
visited pages, back/forward stack) and come back after a worker restart.

- **Lifetime.** A tab stays open until `browser::sessions::stop`, or until
  the optional `ttl_ms` it was opened with elapses: not while a person has it
  or was asked for something there, nor in the two minutes after. The console
  opens tabs with no lifetime.
- **Sleep.** After `inactive_after_ms` without use (30 minutes by default),
  the worker checks whether it can close the page. A sleeping tab stays listed
  (`active: false`). Selecting it or calling it opens the remembered URL again.
  Back and forward still work. When the last live tab sleeps, Chromium quits
  and the next tab starts it again.
- **Work stays open.** A tab stays live while it is watched or recorded, while
  it downloads, while somebody chooses files for it or its page waits for an
  answer, and while a person holds it or it waits for a person through `browser::handoff`. So does a
  page with text someone typed, a selected file, unmuted media playing or an
  objection to leaving (`beforeunload`). A page or frame the worker cannot check within
  half a second stays open too. You can still close any tab yourself.
- **Room for one more.** At `max_sessions` live tabs (4 by default), opening
  another one puts the least recently used eligible tab to sleep first. If
  all are busy, up to four extra tabs can stay open. At that limit, close a
  tab or finish work in one before opening another.
- **Returning to a page.** The worker keeps the top page's scroll position and
  session storage in memory for a sleeping HTTP or HTTPS tab. Only that tab
  in its original profile gets them back, and only on the same origin
  (scheme, host and port). Storage is available to the page's first script.
  Clearing the site's storage or the profile clears the saved storage too.
  This copy is lost on worker restart. If the storage takes more than 1 MiB
  as UTF-8 JSON, the tab stays open and sends none of it to the worker.
- **Cookie logins stay.** A regular tab keeps its cookies after every tab
  slept, after a worker restart, and after a Chromium update.
  That includes logins a site keeps in a cookie without an expiry, which
  Chromium by itself drops whenever it quits (the worker passes
  `--restore-last-session`; the pages Chromium had open do not come back,
  `tabs.json` alone says which tabs there are). A Chromium or a machine that
  dies without a clean stop can lose the last minute or so, since Chromium
  writes its cookies only now and then. Chromium runs in a process group of
  its own, so a supervisor that signals the worker's group does not end it
  before the worker has closed it. When that cannot be arranged, as when an
  update removed the running worker's program file, `browser::doctor` says so.
  A worker that is killed takes its Chromium along on Linux (not one installed
  as a snap, nor one started by a wrapper script that does not `exec` it);
  otherwise the next worker ends it when it starts.
- **Who can read them.** Whoever can read `data_dir` is signed in wherever
  its tabs are; Chromium's encryption of the cookies in it uses a fixed key.
  At every start the worker makes `data_dir`, and the profiles, downloads,
  recordings and tab list in it, readable by its own user only, so give it a
  folder of its own: one that is or holds the project or the home folder, or
  has the sticky bit like `/tmp`, keeps its mode, and the worker logs a
  warning. In a folder with that bit it doesn't change who can read what
  belongs to another user. If the worker cannot take the access away, it logs a
  warning too and runs anyway, and `browser::doctor` lists the issue while
  other users can get at any of it.
  On Windows the worker does neither: restrict the folder yourself.
  This is so on purpose, also for a folder others could read before: access
  given back by hand is taken again at the next start, `downloads/` included,
  since what a signed-in tab downloads is as private as its login. For another
  user or service, copy the files it needs to a folder of its own, or let it
  ask the worker: `browser::downloads::list`, then `browser::download`.
- **Windows of a site.** What a page opens with `window.open` or
  `target="_blank"` is a tab too, below the one that opened it; see
  [Windows that a site opens](#windows-that-a-site-opens).
- **Incognito.** `browser::sessions::start` with `incognito: true` opens a
  PRIVATE tab in its own throwaway browser context: no shared cookies or
  logins, nothing written under `data_dir` but a
  [recording](#recording-a-tab) somebody asked for, no history kept, not
  restored after a restart. The same checks protect a busy private tab. Once it
  can sleep, it closes for good. The console shows it in Chrome's dark
  private-window palette, with the word Incognito on the tab.
- **A private tab through a proxy.** An incognito tab can send its traffic
  through its own proxy while every other tab keeps the browser's network
  path: `browser::sessions::start` with `incognito: true` and
  `proxy: "socks5://127.0.0.1:1080"` (scheme `http`, `https`, `socks4` or
  `socks5`), plus an optional `proxy_bypass` in Chromium's bypass-list
  syntax. Use it to see a site from another network or region, or to keep
  one identity's traffic apart from the rest. The proxy is set on the tab's
  own browser context, so the windows its page opens use it too, and it goes
  away with the last of them.
  It carries the tab's HTTP(S) and WebSocket traffic, not WebRTC
  UDP, which Chromium sends direct (a page can learn the host's own address
  that way); with `socks4` Chromium also resolves hostnames itself, so use
  `socks5` or `http(s)` when DNS must leave through the proxy too. Chromium
  also sends loopback and link-local addresses direct, past the proxy, unless
  `proxy_bypass` has `<-loopback>`. A regular tab refuses `proxy` (the
  regular tabs of a profile share one network path).
  Where a tab's traffic leaves from is the operator's call: only proxies
  listed in `allowed_proxies` are accepted, and the list is empty by
  default. Proxies that need a login are not supported (the worker does not
  answer a proxy's login), and a `proxy` with a user or password in it is
  refused; never put one there anyway, since iii traces record a call's
  input. Point the tab at a proxy that needs none, such as a local
  forwarder. Chromium engine only.
- **Clearing data.** `browser::clear-data` clears the *site* a tab is on
  (its cookies, its storage, the shared cache) — the ⋮ menu's "Clear cookies
  and site data". On Obscura it deletes the whole profile's cookies.
  `browser::clear-browser-data` (Settings → Clear browser
  data) clears one whole [profile](#profiles): it closes the pages of its
  tabs, quits its Chromium, and deletes its logins and downloads; the tabs stay
  and reopen signed out. Without a `profile` that is the default one, as before
  there were others, and incognito and attached tabs close with it. The other
  profiles are not touched. An agent may clear only a profile it may use.
- **Loading like a browser.** A page that fails to load (a network error, an
  empty HTTP error response such as x.com's 400 to unknown clients) leaves
  Chromium's error page in the tab and is *reported* in `navigate`'s
  `ok`/`error`, not thrown. An `https://` url on localhost, `*.localhost`, or
  a loopback/private address whose TLS handshake fails (a plain dev server)
  is retried over `http://`, like an address bar does; public hosts never
  downgrade. A certificate error (`ERR_CERT_*`) is reported too, and never
  retried over `http://`. The worker's own Chromium takes a self-signed
  certificate on localhost, `*.localhost` and loopback addresses; any other
  host needs one Chromium trusts. When a person chooses to proceed on
  Chromium's warning page, the profile remembers it for that host. Pages see
  a plain Chrome user agent, never `HeadlessChrome`.
- **Live view.** Every tab renders in its own headless window (a window
  shows only its active tab, so tabs sharing one would freeze), and the
  console gets frames at up to 30 fps, latest frame first, whatever the bus
  latency. Native viewers (the iii app) hold the view through a lease and
  can ask for sharper frames and a real phone page; see
  [Live view for native viewers](#live-view-for-native-viewers).

## Profiles

A profile is a set of sign-ins of its own, such as "Work" and "Private": what a
tab signs in to in one is in no other. "Default" always exists, and is the
folder the browser had before there were others, so nobody is signed out.
Beside it there may be 24, with names of up to 48 characters, no two the same.

- **A tab stays in its profile** until it closes, also when it slept or the
  worker restarted. `browser::sessions::start` takes the `profile` (its id or
  name) and `browser::sessions::list` shows it when it isn't the default one. A
  tab whose profile is gone or unreadable says so when it is called on; it opens
  in no other.
- **In the console** the small arrow beside "New tab" opens a tab in another
  profile, a tab that isn't in the default one carries its name, and "Manage
  profiles" adds, renames, clears and removes them. The iii app opens tabs in
  them and shows them too.
- **Removing one** (`browser::profiles::remove`) names its open tabs first, and
  with `confirm: true` closes them, deletes its logins and downloads, and then
  its name. When the data can't be deleted, the profile stays and the call says
  why.
- **Each profile in use runs a Chromium of its own**, since Chromium locks the
  profile it runs on. `max_browsers` (3) caps them. One more puts the profile
  used longest ago to sleep, provided all its tabs can sleep.
  Its tabs show `asleep_because: "make_room"`. Incognito tabs run in the
  default profile's Chromium and close with it (`make_room` as the reason
  on `browser::on-session-stopped`), so that profile is the last choice
  while it has any. `max_sessions` counts
  tabs across all profiles together. When a Chromium dies, only the tabs of its
  profile go to sleep (`asleep_because: "crashed"`), and incognito tabs in it
  are gone.
- **Only Chromium has them.** Lightpanda and Obscura keep one set of cookies
  each, an attached browser runs on its own, and an incognito tab is in none;
  naming a profile there is refused.

Names and settings are in `<data_dir>/profiles.json`, and each profile is a
folder in `<data_dir>/own-profiles` named by its id. Their tabs are saved in
`<data_dir>/profile-tabs.json`, apart from the default profile's in `tabs.json`:
an older worker started on the same folder shows only the latter, and leaves
the others for the next newer one. All of it is private to the worker's user,
as the rest of `data_dir` is.

### Which profiles agents may use

An agent that names no profile gets the default one. Each profile says whether
agents may use it at all: "Agents may use it" in the console, or
`browser::profiles::set-agents`. When not, an agent can neither open a tab in it
nor act in or read its tabs, `browser::profiles::list` and
`browser::sessions::list` leave it out. When that is switched off, recordings of
its tabs, live video connections and thumbnail subscriptions stop. Viewers can
reconnect. An agent's claim on a page and its requests end. A person who took
the page keeps it. No conversation hears when it is free.
`browser::run` ends before its next step. A
call already under way can finish, but no pictures, fields or questions are
returned to an agent after the profile closes. Agents can't make,
rename or remove a profile, nor change who may use it, and clear only one they may
use.

What is for people, and a profile that is closed to agents, is refused to workers
that call for others too, as `iii-cloud` does: `code-runner`, `queue`,
`mcp-server` and the like, calls through an observer, and calls without a name.
Any other call without a conversation is taken for a person's, whoever makes it:
a name is no proof of a person. So whatever can run `iii call` here, an agent with
a shell too, can use every profile.

Of what happens in a profile that is closed to agents, only the handlers of the
person's own screens hear, the console's page and the iii app: every other
observer's target is told nothing of its tabs. A handler's name is no proof
either: whoever has a connection of their own can register one, the same limit as
`iii call`.

## Install

```bash
iii call compose::add worker=browser
```

`iii call compose::add` resolves the worker and its dependencies, writes
exact declarations to `worker-compose.yaml`, and reconciles the Compose
project. By default the worker drives a Chromium/Chrome already installed on
the machine; point `executable` at a specific binary if auto-detection picks
the wrong one.

### No Chrome on the machine?

The worker can download its own Chromium. In the ADE, the setup wizard shows
a **Browser** step with a **Download Chromium** button whenever the browser
worker is installed and no Chromium is found (Set up the harness → Browser).
From anywhere else:

```bash
iii call browser::chromium::status        # what is found, and where it looked
iii call browser::chromium::install       # returns { job_id, status } at once
```

`browser::chromium::install` downloads the Stable
[Chrome for Testing](https://googlechromelabs.github.io/chrome-for-testing/)
build for this platform (linux64, linux-arm64, mac-arm64, mac-x64, win64; about 200 MB)
and keeps it in `${XDG_CACHE_HOME:-~/.cache}/iii/browser/chrome/<version>/`
(`III_BROWSER_CACHE_DIR` replaces `~/.cache/iii/browser`), with
`current.json` naming the version in use. The job runs in the background:
it fetches the version manifest, streams the zip to a `.partial` file,
unpacks it into a staging folder, runs the binary with `--version`, then
moves it into place in one rename, so a failed or interrupted install never
leaves a half-installed browser behind. One job runs per worker (a second
call returns the running job) and a lock file in the cache keeps two workers
sharing it apart. Progress arrives as calls of
`browser::on-chromium-install-progress` (observe it) and in
`browser::chromium::status` (`job`). On Linux, a machine
missing Chromium's shared libraries fails at the `--version` step with a
`hint` listing the Debian packages to install. When a Chromium is already
found it does nothing unless `force: true`. Agents need approval to call it;
`browser::chromium::status` is read-only and auto-allowed.

Which binary launches is decided by one resolver, shared by sessions,
`browser::doctor`, `browser::chromium::status` and the scraping browser
tiers. First hit wins:

1. the config `executable` (when set, nothing else is tried);
2. the `CHROME` environment variable;
3. a system install — `chrome`, `google-chrome(-stable)`, `chromium(-browser)`,
   `msedge`/`microsoft-edge` on `PATH`, then the usual install locations;
4. the downloaded copy (`current.json`);
5. the newest Playwright (`ms-playwright/chromium-*`), then Puppeteer
   (`~/.cache/puppeteer/chrome/*`), Chromium already on the machine.

A Chrome you install yourself later therefore wins over the download without
anything being removed.

On a Linux that blocks unprivileged user namespaces for programs without an
AppArmor profile (Ubuntu 23.10 and later), or whose container seccomp profile
denies `unshare(CLONE_NEWUSER)` (the worker probes it with a forked child; EKS
nodes show no sysctl for it), a Chromium from a user cache — the
download, Playwright, Puppeteer — cannot start its sandbox ("No usable
sandbox!"), so the worker launches those with `--no-sandbox`, as Playwright
does; `browser::chromium::status` reports `sandboxed: false` and
`browser::doctor` lists it as an issue. A distribution Chromium or Google
Chrome ships the profile and keeps its sandbox.

The [scraping functions](#fetching-sessions-and-crawl) start Chromium in its
sandbox too. They go without it in the case above, as root on Linux, and when
Chromium finds at its start that it has none. That can be a configured or system
one, or any where `chroot`, PID or network namespaces are denied, as by a
container's seccomp profile or a systemd unit; the worker then starts it once
more with `--no-sandbox`, before any page is open in it. Each such start writes a
warning to the worker's log, and `browser::doctor` lists an issue for scraping,
in the last case once a start has failed. Where the machine denies user
namespaces to every program, the next starts of that Chromium go without the
sandbox straight away until the worker restarts; elsewhere each one tries the
sandbox first. `sandboxed` in `browser::chromium::status` is about tabs.

When nothing is found, session calls fail with an
error that starts with `chromium_missing:` and says how to fix it; the ADE
recognises the marker and offers the install.

### A Chromium from another worker

`chromium_provider` names a worker that supplies the interactive Chromium,
the way `secrets` names a `backend` worker for its values. It suits a
patched Chromium build that has to be downloaded with its owner's licence
key, or launched with switches and environment of its own:

```yaml
browser:
  chromium_provider:
    worker: vendor-chromium   # serves vendor-chromium::browser::launch
    timeout_ms: 10000         # 1000-60000, for asking it; a download is not counted
```

Each launch of the shared browser (for the first live tab, or a
[PDF render](#rendering-a-pdf-from-bytes), after boot or after every tab
went to sleep) first checks with the engine that the named worker
serves `<worker>::browser::launch`, then calls it with only
`{ os, arch, headless }`. The worker name is a plain name (letters, digits,
`.`, `_`, `-`), since it also names the folder its builds are kept in. The
worker answers:

```json
{
  "build": {
    "id": "vendor-146.0.7680.177",
    "url": "https://downloads.example.com/146.0.7680.177",
    "headers": { "Authorization": "Bearer <licence>" },
    "sha256": "<archive sha-256, 64 lowercase hex>",
    "format": "tar.gz",
    "executable": "chrome"
  },
  "args": { "add": ["--vendor-switch=1"], "drop": ["enable-automation"] },
  "env": { "VENDOR_LICENSE_KEY": "<licence>" }
}
```

- **The build is a download, never a path.** A registry worker may run in a
  VM or on another machine, so the browser fetches `url` itself (https;
  plain http only on loopback) and keeps the archive only when its SHA-256
  is `sha256`. `headers` go only to `url`'s own origin: redirects are
  followed by hand, never off https, and a redirect to another host (a
  storage host's signed URL) gets none of them. Nothing is decompressed in
  transit, so the bytes hashed are the archive's own. The archive (`tar.gz`
  or `zip`; one top-level folder is taken as its root) is unpacked into
  `<cache root>/provided/<worker>/<id>/` by one rename, every link in it
  must lead inside it (followed through other links), and it is reused while `.provided.json` there names
  the same hash and executable. `current` and `previous` name the last two builds
  installed or reused; on Linux, older builds are removed unless a process
  still runs them. A launch waits up to two minutes for a download (so the
  first tab after a new build can take that long on top of `timeout_ms`);
  past that the browser launches its own Chromium, the download goes on,
  and the build is used from the next launch. A launch for a PDF render
  waits for the provider about half of `render_pdf_timeout_ms`, asking
  included, so that the page is still drawn. Whoever comes while a launch
  waits gets that launch's browser: a tab behind a render's launch falls back
  to the browser's own Chromium sooner; a render behind a tab's launch waits
  as long as the tab does, and can run out of time. A build whose install
  failed is not tried again for ten minutes. Off Linux, where the worker
  cannot tell which builds are running, a build folder that no longer holds
  what its id was checked as is never replaced; the error names it, to
  remove. How far to trust a build is the
  provider's decision, as `executable` is the operator's: it names the
  hash, the browser holds the download to it.
- **`args.add`** are `--switch` or `--switch=value`. A switch the browser
  passes too gets the provider's values after its own where those add up
  (`--disable-features`, `--enable-features`, `--enable-blink-features`);
  any other default with a value it replaces only by dropping it too.
  Switches that decide
  where the browser is driven from, its profile, its sandbox, what it trusts
  or where its traffic goes (`--remote-debugging-*`, `--user-data-dir`,
  `--profile-directory`, `--password-store`, `--use-mock-keychain`,
  `--no-sandbox` and the other sandbox switches, `--proxy-server`,
  `--load-extension`, `--headless`, ...), and those the browser sets itself
  (`--window-size`, `--force-device-scale-factor`, ...), are refused, as are
  the network service's sandbox and filters (`NetworkServiceSandbox`, ...)
  and site isolation (`IsolateOrigins`, `site-per-process`) in
  `--disable-features`, and an in-process network service
  (`NetworkServiceInProcess2`) in `--enable-features`: a
  guard against a provider unsettling what the browser owns, not a sandbox
  for the build, which is code the provider chose.
- **`args.drop`** names switches chromiumoxide adds by default
  (`enable-automation`, `disable-background-networking`, ...) to leave out;
  nothing else can be dropped, and neither can `password-store` and
  `use-mock-keychain`, which decide how the shared profile's saved logins
  are encrypted.
- **`env`** is set in the launched process's environment only, never on its
  command line. The loader's and C library's variables (`LD_*`, `DYLD_*`,
  `GCONV_PATH`, `GLIBC_TUNABLES`), proxies (`HTTP_PROXY`, `HTTPS_PROXY`,
  `ALL_PROXY`, `NO_PROXY`) and `SSLKEYLOGFILE` are refused.

Header and environment values are never logged, never shown in
`browser::chromium::status`, and a failed launch of a provided build is
logged with its exit status only, since its stderr may repeat them. A
provider that fails says so with `{ "error": { "code" } }`; the browser
passes on only `not_configured`, `unsupported_platform`, `unavailable` and
`refused` (anything else is `unrecognized`) and never the provider's message.

The reply itself carries those values, so a provider that returns a
credential must keep it from everyone but the browser worker:

- Register `<worker>::browser::launch` with `observable: false`: an observer
  would get a copy of the reply.
- Set `III_DISABLE_TRACE_PAYLOADS=1` on the provider's process. The SDK
  otherwise copies the reply into the engine's traces, and redacts only names
  it knows (`Authorization`, but not `VENDOR_LICENSE_KEY`). The browser worker
  does not need the setting for this: the SDK records a call's payloads only
  in the worker that serves the function.
- Keep the credential out of thrown errors: their message reaches the traces
  whatever those two settings say. Fail with the `error` reply above.
- Answer only the worker named `browser` in the provider's own namespace. The
  caller is the connection the engine stamps on the invocation
  (`caller.worker_id`), mapped to its worker name and namespace through
  `engine::workers::list`; never go by a name or id the caller sends. Refuse
  an invocation that carries an `activation` (an observer that names this
  function as its target): its caller is not who placed the observer.

Whenever the provider cannot be used (no such worker, another worker
serving that id, no answer in time, an error, an answer that breaks the
rules above, a download that does not match or is still running, or a build
that does not start), the browser launches its own Chromium exactly as
without the setting, and a provided build that aborts for want of a sandbox
does not turn the sandbox off for the browser's own Chromium. The profile is
shared, though: a provided build on another Chromium version than the
browser's own means every switch between the two opens a profile the other
version last wrote, and the newer one may upgrade it in a way the older one
cannot read back (Chromium's usual profile-downgrade limit).
`browser::chromium::status` reports the provider's part in the latest
launch as `provider`: `state` (`unasked`, `asking`, `installing`, `ready`,
`launched` or `failed`), `build`, `path`, and for a failure a fixed `code`
with the browser's own `detail` (and `exit_code` for `launch_failed`;
`settings_changed` when the settings changed while the provider was asked;
`launch_cancelled` when the launch was given up while it waited, as when a
PDF render runs out of time).
Scrapling's browser tiers and `browser::render-html` never ask the provider.

### Engines

Interactive sessions run on one of three engines, all driven over the Chrome
DevTools Protocol, so the `browser::*` functions are the same code path:

| `engine` | What it needs | What you get |
|---|---|---|
| `chromium` (default) | Chrome, Chromium, or Edge installed | Everything: live view, real screenshots, pick mode, styles, downloads, `headless: false` |
| `lightpanda` | The [Lightpanda](https://lightpanda.io) binary (`lightpanda` on PATH, or `executable`) | DOM + JavaScript without rendering: navigate, snapshot, act, evaluate/execute, console and network capture, cookies, history, dom::read |
| `obscura` | The [Obscura](https://github.com/h4ckf0r0day/obscura) binary (`obscura` on PATH, `executable`, or installed by the worker) | Lightpanda's DOM surface plus its own renderer: real screenshots and the live view (screencast) |

Lightpanda is a headless browser written in Zig (V8 for JavaScript, its own
DOM, libcurl for HTTP) that drops the rendering engine on purpose: a single
binary, sub-100 ms start, around a tenth of Chrome's memory. The worker
spawns `lightpanda serve` on a loopback port the first time a tab needs a
page and ends it when the last live tab sleeps, the same lifecycle as the
Chromium process; cookies persist through `data_dir/lightpanda/cookies.json`
(written when the process exits). Element geometry is synthetic but
consistent, so clicking by `ref` works, and the accessibility tree names
controls from their contents.

What it cannot do, because nothing is laid out or painted: there is no
screencast, so the console's live viewport and the corner preview show a
`browser::screenshot` instead (Lightpanda renders that as a text-only PNG),
re-taken when the tab navigates or updates rather than on a timer; pick mode (`Overlay`), `browser::styles::read` (`CSS`), `clear-data`'s
per-origin storage wipe, and recording are unavailable; `file://` pages are
refused ("UnsupportedProtocol"); `headful: true` and
`browser::sessions::attach` are Chromium only. `browser::doctor` reports the
configured engine and the binary it resolved.

```bash
brew install lightpanda-io/browser/lightpanda
# or the nightly binary: https://github.com/lightpanda-io/browser/releases/tag/nightly
```

Then set `engine: lightpanda` in the browser configuration (Settings →
browser → Launch).

Obscura is a headless browser written in Rust (V8 for JavaScript, its own
DOM, CSS layout and paint). Like Lightpanda it is one binary the worker
spawns as `obscura serve` on a loopback port, with the same lifecycle; its
cookies persist in `data_dir/obscura/cookies.json` (its `--storage-dir`).
Unlike Lightpanda it lays out and paints, so `browser::screenshot` returns a
real jpeg or png and the live viewport streams a screencast. The worker
starts it with `--allow-private-network` (Obscura blocks loopback and
private addresses by default) so a dev server on localhost loads; the
worker's own scheme allowlist and origin policies still gate every
navigation. Stealth mode is never turned on.

What differs from Chromium: rendering is an independent engine, so long-tail
CSS, some web APIs, media playback and font rasterization can differ (CJK
text needs fonts it can find); phone emulation only resizes the viewport (no
touch or mobile user agent); `file://` pages are refused; `headful: true`
and `browser::sessions::attach` are Chromium only.

Set `engine: obscura` in the browser configuration and you are done: when
no `executable` is configured and no `obscura` is on PATH, the first tab's
launch downloads the pinned release (Obscura 0.2.8, about 70 MB, for
linux x86-64/arm64, macOS x86-64/arm64 and Windows x86-64) into
`${XDG_CACHE_HOME:-~/.cache}/iii/browser/obscura/<version>/`, refuses it
unless its sha256 matches the digest pinned in the worker, and runs it.
That first launch waits for the download. To fetch it ahead of time:

```bash
iii call browser::obscura::install --timeout-ms 300000   # { status, path, version }
```

An `obscura` on PATH or a configured `executable` always wins over the
downloaded copy.

## Quickstart

Start a session, read the page, act on it, then read the console:

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let started = iii.call(CallRequest {
        function_id: "browser::sessions::start".into(),
        payload: json!({ "url": "http://localhost:3000" }),
        action: None,
        timeout_ms: Some(30_000),
    }).await?;
    let session_id = started["session_id"].as_str().unwrap();

    // The page as text: an a11y outline with [ref=eN] handles.
    let snapshot = iii.call(CallRequest {
        function_id: "browser::snapshot".into(),
        payload: json!({ "session_id": session_id }),
        action: None,
        timeout_ms: Some(15_000),
    }).await?;
    println!("{}", snapshot["tree"].as_str().unwrap());

    // What did the page log? Errors only, no dump.
    let console = iii.call(CallRequest {
        function_id: "browser::console::read".into(),
        payload: json!({ "session_id": session_id, "level": "error" }),
        action: None,
        timeout_ms: Some(10_000),
    }).await?;
    println!("{console:#}");
    Ok(())
}
```

The rest of the surface: `browser::elements` (visible controls as an
indexed table with `n` refs, plus the visible text, from one read),
`browser::run` (reach a goal in one call: the optional judge worker picks
each click/type/select/scroll from the table, text comes from the caller's
`inputs`; without a judge it returns `judge_unavailable` and the table),
`browser::act` (click/hover/type/select/press/scroll by ref or coordinates,
left/right/middle and double-click; ref targets are scrolled into view and
refused when disabled, hidden or covered; typing into a field by ref replaces
its value; `scroll` takes `delta_y` down and `delta_x` sideways), `browser::evaluate`
(JS expression), `browser::screenshot` (viewable JPEG), `browser::history`
(back/forward/reload, surviving sleep and restarts), `browser::history::list`
(visited pages for a history panel), `browser::find-in-page` (find bar:
highlight matches, step next/previous), `browser::zoom` (page zoom
50-200 %), `browser::pdf` (print the page to a PDF), `browser::render-pdf-page`
(draw one page of a PDF given as bytes, with no session; see
[Rendering a PDF from bytes](#rendering-a-pdf-from-bytes)), `browser::render-html`
(draw an HTML document given as text, sealed from everything; see
[Drawing an HTML document](#drawing-an-html-document)), `browser::downloads::list`
/ `browser::download` / `browser::download::remove` (files the tab
downloaded), `browser::clear-data` (this site's cookies, storage, and the
cache), `browser::clear-browser-data` (a whole profile),
`browser::profiles::list` / `create` / `rename` / `set-agents` / `remove`
([Profiles](#profiles)), `browser::resize`
(live viewport size / device presets; `mobile: true` emulates a phone),
`browser::cookies::list` / `set` /
`clear` (read, import or delete cookies), `browser::network::read`
(requests + failures), `browser::dom::read` (DOM tree with refs),
`browser::styles::read` / `browser::styles::write` (computed styles + live
inline edits, the design panel backing), and `browser::sessions::list` /
`browser::sessions::stop`. Function ids and schemas live in the code and
`iii call engine::workers::info name=browser`.

`browser::cookies::list` returns cookie values and `browser::cookies::set`
takes them. Cookie values are credentials (a logged-in session, an attached
profile's logins), so both functions are registered with `observable: false`:
observing either fails with `NOT_OBSERVABLE`. `browser::cookies::clear` can be
observed, `urls` included, as `browser::navigate` can. Only the scheme, host
and path of a URL decide which cookies it gets, so leave out its query and
anything secret.

Without `urls`, `browser::cookies::list` and `browser::cookies::clear` cover
the current page and its frames. On Obscura they cover **the whole profile**.
On Lightpanda both fail as soon as the page has a cookie, because its cookies
lack fields the worker's CDP client requires.

On Chromium, `urls` reaches cookies scoped to another path (a sign-in
provider's `Path=/auth` refresh cookie) or host: up to 32 absolute http(s)
URLs, for the cookies a request to one of them would send, even on another
site. Partitioned cookies are covered only in the current page's partition;
to reach another site's own, open that site first. The other engines refuse
`urls`. Each URL passes the checks navigation does
(`allowed_schemes` and the origin policy's `access`). Cookies ignore the port,
non-`Secure` cookies ignore the scheme, and a `Domain=` cookie is sent to
every host under its domain, so a URL the policy allows can return cookies
that a denied port, scheme or other host of that domain set, as a page at
that URL would receive them. URLs with a user or password are refused, and a
refused URL is named by its index, not repeated. An attached browser is taken
to be Chromium: if it answers with a cookie whose domain and path match none of
the URLs, the call fails and nothing is listed or deleted.

File transfer functions:

| Function | Purpose |
|---|---|
| `browser::downloads::list` | List files the session downloaded |
| `browser::download` | Read one recorded download as base64 |
| `browser::download::remove` | Delete and forget one recorded download |
| `browser::upload` | Attach up to eight base64 files to exactly one `input[type=file]` selected by CSS |

Beyond single actions: `browser::execute` runs a multi-step async script in
the page — top-level await, `log(...)`, `sleep(ms)`, `waitFor(selector)`, and
a `state` object that persists across execute calls for the session — so one
call replaces a chain of act/evaluate round-trips. `browser::snapshot`
accepts `diff: true` to return only what changed since the previous
snapshot, and reports the document `generation` its refs belong to (ref
names are unique per snapshot and fail closed when stale, never resolving to
a different element). `browser::sessions::start` accepts `read_only: true`
for inspection-only sessions where act/evaluate/execute/styles::write are
rejected. `browser::doctor` reports the environment — detected Chromium,
where it came from (`chromium_source`), version, capacity — with an
`enable_how` string for anything degraded. `browser::chromium::status` and
`browser::chromium::install` find and fetch Chromium (see
[No Chrome on the machine?](#no-chrome-on-the-machine)).

`browser::sessions::attach` attaches a session to an already-running browser
over CDP (start Chrome with `--remote-debugging-port`) instead of launching
one, so it reaches the real profile with its logins and extensions. It opens
a fresh tab the session owns, or adopts an existing tab by URL substring and
releases it untouched on stop; `browser::tabs::list` enumerates a running
browser's tabs. Attach reaches logged-in state, so it is off unless
`allow_attach` is set in config, and adoption is exclusive per tab. An
attached browser follows its own certificate rules, on localhost too.

`browser::handoff` asks a human for a step only they can do (CAPTCHA, 2FA,
payment, sign-in). The Browser page shows `instructions` in a bar above the
live view with one button (`confirm_label`, by default `Continue`), and the
call waits until the human presses it, or a `browser::handoff::confirm` call
says that it is done. It waits 25 s unless `timeout_ms` says otherwise, 280 s
at most. Then it returns `via: "timeout"` and the request stays for ten more
minutes: another call with its `handoff_id` goes on waiting, and hears of it
too when it was done in between. Until then no other act of an agent is done
on that page (see [Who has a page](#who-has-a-page)).
`browser::on-handoff-requested` announces it, `browser::on-handoff-resolved`
its end, and `browser::sessions::list` carries the ones still waiting, for a
viewer that opens later. A tab with a window of its own (`headful`, or
attached) also gets a banner in the page; a headless one does not, so nothing
covers the site. Human acknowledgment is not proof, so the caller verifies the
expected page state after it returns.

`browser::recording::start` / `browser::recording::stop` record a tab's page
to a video (see [Recording a tab](#recording-a-tab)). Nothing is injected into
the page for the viewer: the live viewport shows the page exactly as it draws
itself, and what a video has besides is drawn into the video alone.
`browser::doctor` reports whether recording and attach mode are available.

## Recording a tab

```json
{ "session_id": "b1", "requested_by": "Studio" }
```

`browser::recording::start` films the tab in real time until
`browser::recording::stop`, whether or not anybody watches it. The video lasts
as long as the recording did: 15 times a second the newest picture of the page
is filmed again or anew, so a page that stands still takes its time too, and a
busy machine loses repeated pictures, never seconds. There is no sound.

- **Who began it.** `started_by` says so on every recording, in `start`, `stop`,
  `list`, `get` and `browser::on-recording-changed`: `{ kind: "agent",
  conversation: { id, name } }`, or `{ kind: "person" }` when one of the worker's
  own screens did. The worker knows it from the call itself, as it knows [who has
  a page](#who-has-a-page). `requested_by` is what the caller wrote there.
- **Taps are drawn.** Where a click or a tap lands, a disc with a dark ring
  shows in the film for 0.6 s: an agent's and, in a recording that a person
  began, a person's, by video or by pictures. It is drawn on the picture that
  goes to ffmpeg, so the page, the live view, the thumbnails and the still have
  nothing of it, and a film without a tap costs nothing more. A drag, a scroll,
  a pinch and a key leave no mark, nor does a click in a browser window of the
  person's own, which the worker does not see. When the worker gives the page
  another size the marks end, and a press that was begun before that, or before
  there is a picture of the page at its new size, leaves none: nobody knows
  where on the picture it was. A window that the person resizes themselves (in a
  browser that the worker attached to) tells it nothing, so there a mark can be
  beside its place, for its 0.6 s. `taps_drawn: true` says so from the start; it
  turns false when a picture could not be drawn on, and the film goes on without
  marks.
- **`moments`** in `browser::recording::get` are what was done on the page and
  when, for the marks under a player: `[{ at_ms, kind, text }]`, in the order
  of the film. An agent's steps are there by the words of `browser::steps`, but
  for looks and waits, each where it began. A person's presses, in a recording
  that a person began, are `kind: "tap"`, "Pressed", and those within a second
  of each other are one. There are 200 at the most; past that, of the two that
  are the closest one goes. They are kept with the recording, as its title and
  its address are, so they outlive the tab. Of an incognito tab, whose
  recording has neither, they name nothing of the page: "Wrote in a field",
  "Opened a page".
- **An agent's recording never tells what a person presses:** no mark and no
  moment, whoever has the page. On a keypad that a page draws they would tell a
  PIN, which the page itself never shows. To show an agent something, a person
  records it themselves, and that video has all of it. A call that comes from a
  conversation is its agent's, also when it says `by: "person"`.
- **Format.** `mp4` (H.264, the default, its index at the front so a player
  starts before the whole file came) or `webm` (VP9, which not every phone
  plays). `format` names it, or else the ending of `path`; a path that ends in
  another format is refused.
- **Size.** The first picture's: the window in CSS pixels, or sharper (up to
  1920 on the long side) when a viewer asked for more density, by pictures or
  by video. It stays that to the end, whoever leaves or has a slow network. A
  tab resized meanwhile is fitted into that size with margins.
- **ffmpeg.** It has to be on the worker's PATH. `browser::doctor` says so
  beforehand: `recording_available`, and an entry of `issues` with what to
  install when it is false. No restart is needed after installing it.
- **When it goes wrong.** `stop` answers `ok: true` only for a whole video.
  Otherwise it is an error with ffmpeg's own last words, and what can still be
  played is kept. `state: "recovered"` with a `note` is a video cut short or
  not at the path asked for. `state: "unfinished"` is a film no video could be
  made of yet, as on a full disk: `path` is the film itself, and the worker
  tries again when a recording is added or deleted and when it starts. The
  video still goes to the path it was asked for, unless a file is there by
  then.

Without a `path`, a recording stays in the worker, under
`<data_dir>/recordings`, until somebody decides about it:

| Function | Purpose |
|---|---|
| `browser::recording::list` | The recordings, newest first, the running one included with its length so far |
| `browser::recording::get` | One recording, with its first picture as a data URI |
| `browser::recording::read` | The video's bytes by range (768 KiB a call), or its still with `poster: true` |
| `browser::recording::keep` | Put it in Storage and get its `iii://storage/...` link; needs the [storage](../storage) worker |
| `browser::recording::delete` | Delete it for good |

`list` takes nothing, or a `session_id` for one tab's; the others take a
`recording_id`, never a path. `browser::recording::read`
answers `{ data, size, mime }`, the shape a worker's native app plays as it is:

```tsx
<Video label="Checkout" src={{ fn: 'browser::recording::read', payload: { recording_id }, key: recording_id }} />
```

A recording belongs to the browser profile of its tab. While agents may not use
that profile they find none of its recordings, those from before included, also
when the tab is long gone.

`recordings_max_days` (7) and `recordings_max_mb` (2048) limit that folder:
what is too old goes first, then the oldest until the rest fits. The newest
recording is never deleted for its size, and one being recorded never at all.
An unfinished film counts like a video.
Clearing or removing a profile erases the moments saved with its recordings.
The videos, including marks already drawn into them, and who began each
recording stay until these limits take them or you delete them.

With a `path` (absolute, in a folder that exists), the video goes there when
the recording stops. A file that was there is replaced only then, and only by
a whole video; two recordings cannot go to one path at a time. The worker
lists it, never deletes it, and serves it as long as it is still the file it
wrote.

A tab that closes or goes to sleep finishes its recording like a stop, and
the first `browser::recording::stop` after that still returns it. When a person
or another agent stops the recording that an agent began, they get the video, and
so does the agent's own `stop`, once: it ends no recording that somebody else
began meanwhile. With several to return, an agent gets its own first, and a
person the one that ended last. Of those that one conversation began on a tab,
its sub-agents included, only the last is returned. A recording cut by a crash
of the worker, or not finished in the time a stop allows, is finished at the
next start from what was on disk (all but the last seconds). The worker removes
it if there is nothing to play and lists it only once it is ready.

A recording of an incognito tab is the one thing of it that reaches the disk,
because it was asked for. Its record has no title, no address and no still.
The starter and anonymous moments stay in memory only until that tab closes.

**Changed after 0.3.22.** `path` was required and is optional now. A relative
one used to land in the folder the worker ran in, and one whose ending did not
match `format` became an empty file, or one few players open, with `ok: true`
both times. Now `start` refuses them, and any ending but `.mp4` and `.webm`;
the error names a path to pass instead. Without `format`, the ending of `path`
decides; it was always webm before.

## Rendering a PDF from bytes

`browser::render-pdf-page` draws one page of a PDF the caller passes as base64
and returns it the way `browser::screenshot` does: an image block (`jpeg` by
default, `png` with `format: "png"`) and a text line, with the page, the PDF's
size and counts of acknowledged Fetch commands in `details`. It needs no
session.

```json
{ "pdf": "JVBERi0xLjQK…", "page": 1, "format": "png" }
```

Each call uses a separate Chromium context with downloads denied. On the
render page, CDP Fetch answers intercepted GETs for
`https://render-pdf.invalid/document.pdf` with the supplied PDF and rejects
other intercepted requests. The entire context uses a non-listening HTTP
proxy with the loopback bypass removed for HTTP(S) traffic,
including targets outside page interception. Proxy failures are excluded
from the Fetch counts. A capture waits for pending Fetch acknowledgements
and fails if a command fails. This is not an operating-system network sandbox.

The URL fragment asks Chromium to fit the selected page in the viewport.
The worker reads the built-in viewer's toolbar over CDP without running
page script. It waits for loading to reach 100%, fit-to-page to apply and
the page selector to show the requested page (or the last page if the
request is past the end). Error and password dialogs fail the render.
An unsupported toolbar layout times out. No path or `file://` navigation
is needed, so this works with `allowed_schemes` set to `http, https`.

`render_pdf_max_concurrent` defaults to 2 per worker. A render acquires a
slot before decoding and holds it through context disposal. A rejected
context creation releases the slot immediately. If Chromium never confirms
whether it created the context, or disposal fails, the call fails and the
slot and proxy address stay reserved until Chromium exits. Other tabs
keep running. Once all tabs sleep and no draws remain, the browser can
close and release those slots.

`render_pdf_timeout_ms` limits the whole render, including waiting for a
slot, browser startup, loading, settling and capture. It defaults to
90 seconds, below the default 120-second OCR call timeout. Expiry or
dropping the local render future stops the draw. Context creation and
disposal can finish afterwards.
An iii-sdk 0.27 caller timing out does not cancel the remote handler.

With tracing enabled, the [Rust SDK](https://docs.rs/crate/iii-sdk/0.27.0/source/src/dispatch.rs)
can record invocation payloads, including PDF bytes and the returned image.
Set `III_DISABLE_TRACE_PAYLOADS=1` in the browser worker's environment to
disable these SDK payload events. Configure other workers that handle the
same content separately.

- `page` is 1-based; 0 is refused. A page past the end draws the last page
  again, so a caller walking pages stops when two captures repeat.
- `settle_ms` (default 2000) gives the viewer time to paint after the page
  and fit checks pass. The loading budget (`timeout_ms`) includes both checks.
- `render_pdf_max_bytes` defaults to 47 MiB decoded (49,283,072 bytes).
  Base64 expands that to 65,710,764 bytes, leaving over 1 MiB for the
  envelope under the [SDK's 64 MiB JSON message limit](https://docs.rs/crate/iii-sdk/0.27.0/source/src/iii.rs).
  Raising the setting cannot raise the transport limit.
- It needs the `chromium` engine, which has a PDF viewer. When no tab is open,
  the worker waits 15 seconds after the last render before closing an idle
  browser. Another render restarts the wait.

## Drawing an HTML document

`browser::render-html` draws a document the caller passes as text and returns
the picture as base64. It needs no session, and the document may be anybody's:
its scripts run, and nothing in it gets out.

```json
{
  "html": "<!DOCTYPE html><style>…</style><main>…</main>",
  "width": 390, "height": 844, "scale": 2,
  "measure": "document.querySelector('main').getBoundingClientRect().height"
}
```

```json
{
  "data": "iVBORw0KGgo…", "mime": "image/png", "width": 780, "height": 1688,
  "page": { "width": 390, "height": 1210 },
  "measured": 1178,
  "errors": [
    { "kind": "script", "text": "ReferenceError: cart is not defined", "line": 41 },
    { "kind": "refused", "text": "https://fonts.acme.test/css2?family=Inter" }
  ]
}
```

- `width` and `height` are the window, 200 to 3840 CSS px each; `scale` is
  0.25 to 3. The picture is the window. With `full_page` it is the whole
  height, with `clip` (`{ x, y, w, h }`, CSS px from the page's corner) a
  piece, cut at the page's edges; with both, the piece. `page` always says how
  big the whole page is.
- A picture has at most 40 megapixels; a window or a clip over that is refused
  before anything is drawn. A whole page is cut there, or at the longest side
  the format takes (16,383 px in WebP, 65,500 in PNG and JPEG): compare
  `page.height` with `height / scale`.
- `format` is `png` (the default), `jpeg` or `webp`; `dark` asks for the
  page's dark colours.
- The picture is taken when the page has loaded, its fonts are ready, its
  pictures (those that wait for a scroll too) are decoded and two frames have
  passed, then `wait_ms` more. An animation that has an end is taken to it. One
  that repeats for ever, is paused or follows the scroll stays where it is.
- `measure` is a script of the caller's, not the page's. It runs in a world of
  its own: it sees the document, and the page can neither see it nor change
  what it calls. Its value, or what its promise resolves to, comes back as
  JSON in `measured`, up to 1 MiB.
- `errors` has what the page's own scripts and workers threw and the addresses
  they asked for and didn't get, 50 at most. It has the address where Chromium
  tells it, and only its scheme (`file`, `data`, `filesystem`) where it doesn't.
  Chromium stops a form that would be sent, and some `file:` addresses, with no
  word of it: they are not in the list.
- The document goes up to 16 MiB and the picture up to 60 MiB of base64, since
  a message carries 64 MiB. Most documents that long are drawn, but not all:
  one unbroken word of 16 MiB takes over the 2 GiB a page has.

**No way out.** Pages are drawn in a Chromium of their own, not the tabs',
that has no network: its proxy leads nowhere, it looks no name up, and WebRTC
has no route. The document comes with the Content-Security-Policy of the iii
app's sealed page (`media.sealed` in
[`packages/native-ui/catalog.json`](../packages/native-ui/catalog.json)), so
only `data:` and `blob:` addresses load: pictures and media as either, fonts as
`data:`, scripts and workers as `blob:`. Styles go in `<style>` or in `style`
attributes. Downloads, permissions, pop-ups, dialogs, `file:` and links to other
programs (`mailto:`) are refused. This is Chromium's own doing, not an
operating-system sandbox. Where the machine lets a downloaded Chromium have no
sandbox of its own either, it draws without one, as the tabs do: a page that
broke Chromium itself would have the worker's access there. Put what the page
shows inside it.

**One page can't hold the others for long.** Two are drawn at a time, each in
its own Chromium; the others wait their turn. A page has `timeout_ms` from its
turn on (30 s at most, and by default). One that never ends is ended with its
processes, and the next one is drawn in a new Chromium. The same Chromium draws
page after page while each leaves nothing in it: when a page's process goes on,
or the memory it took doesn't come back (on Linux), the next one gets a new
Chromium. One with nothing to draw closes after 30 s. The tabs are not involved.

**It takes the memory that is free.** That is the container's (its cgroup's
limit, version 1 or 2) or the machine's, whichever has less. Swap isn't counted:
a page in it would slow down the tabs.

- Two pages are drawn at once only with 4.25 GiB free: 2 GiB for each and
  256 MiB for the tabs. With less, one at a time, so in a container of 4 GiB a
  page that never ends holds the next one for its `timeout_ms`.
- A page is ended when it takes over 2 GiB, or when less than 256 MiB are left.
- With less than 768 MiB free, counting what the Chromium that waits for it
  holds, none is drawn: the call fails. Behind another page it waits its turn
  first, as there may be more free by then.

This is looked at on Linux only. Elsewhere two are drawn at once, with no bound
but their time.

When the worker stops, the pages being drawn end and the calls that wait get an
error. When it is killed, its Chromium ends by itself and leaves a folder,
`browser-render-*` in the system's temporary folder, which the next browser
worker to start there removes. Known on Windows: only a Chromium's main process
is ended and the others are left to end after it, and a killed worker leaves its
Chromium running.

A call can take nearly three minutes at worst: 90 s for its turn, 20 s for
Chromium to start (twice, where it has to start again without its sandbox), 30 s
for its page and some seconds to end it. So give it a `timeout_ms` on the bus of
180 s. An error starts with a code:

| code | what happened |
| --- | --- |
| `bad_request:` | a number out of its bounds, or a clip outside the page |
| `too_big:` | the picture, the document, `measure` or its answer is over its bound |
| `timeout:` | the page wasn't drawn in time |
| `too_much_memory:` | the page took over 2 GiB, or nearly all that was free |
| `no_memory:` | less than 768 MiB are free |
| `crashed:` | Chromium, or the page's process, went |
| `left:` | the page went to another one (`blob:`, `about:`), which isn't drawn in its place |
| `measure_failed:` | `measure` threw, and what |
| `busy:` | no turn in 90 s |
| `stopping:` | the worker is stopping |
| `chromium_missing:` | no Chromium on the machine; see [No Chrome on the machine?](#no-chrome-on-the-machine) |
| `failed:` | Chromium didn't start, or refused something it was asked |

It draws with Chromium whatever engine the tabs run on.

The function is registered with `observable: false`, so no observer sees a
document or a picture and the engine's log doesn't show them. The SDK's traces
are another matter: they record this function's input and answer, as
told for [PDFs](#rendering-a-pdf-from-bytes). Set `III_DISABLE_TRACE_PAYLOADS=1`
in this worker's environment, and in the caller's, to keep them out.

## Scraping and HTML parsing (`browser::*`)

The worker also ships a native Rust port of the [Scrapling](https://github.com/D4Vinci/Scrapling)
surface: 21 functions covering HTTP and browser fetching, screenshots,
persistent sessions, crawling, and — the part that needs no browser at all —
parsing HTML you already have.

Start with the parse functions: they work on any HTML string with no browser
or network. Adaptive CSS/XPath/extract calls are the exception to statelessness:
they persist relocation identities in the configured SQLite database. They pair naturally with the session functions above
(navigate, read the page, then parse it), but they don't need one.

```bash
iii call browser::css --json '{
  "html": "<ul><li><a class=\"product\" href=\"/sku/1\">Widget</a></li><li><a class=\"product\" href=\"/sku/2\">Gadget</a></li></ul>",
  "query": "a.product",
  "attr": "href",
  "first": true
}'
# → { "result": "/sku/1" }
```

`first` defaults to `false`, in which case `result` is an array of every match
instead of just the first.

```bash
iii call browser::extract --json '{
  "html": "<div class=\"card\"><h3>Widget</h3><span class=\"price\">$19.99</span><a href=\"/sku/1\">buy</a></div>",
  "selectors": [
    { "name": "title", "css": "h3" },
    { "name": "price", "css": ".price" },
    { "name": "url", "css": "a", "attr": "href" }
  ]
}'
# → { "extracted": { "title": "Widget", "price": "$19.99", "url": "/sku/1" } }
```

The 10 parse functions: `extract`, `css`, `xpath`, `regex`, `find`,
`find-by-text`, `find-by-regex`, `find-similar`, `describe`, `to-markdown`.
Non-adaptive parsing has no operator-tunable defaults. The fixed limit,
`find` / `find-by-text` / `find-by-regex` capping
at 100 items per call (`limit` clamps to `[0, 100]`), mirrors the python
worker's hardcoded cap.

Every function that parses HTML stops at 2,000,000 nodes and attributes. The
HTML standard as one 16 MB page has 1.0 million. Past that limit the call fails
with `HTML not parsed: more than 2000000 nodes and attributes`. In a bulk fetch
only that URL's entry in `results` fails, and in a crawl only that item. A crawl
that reads such a page only for its links goes on and says so once in
`warnings`. `browser::map` fails when its start page is past the limit.

Rendering `markdown`, `text` or `html` stops at 64 MiB, the largest message the
engine connection takes. A page that repeats its text, such as deeply nested
quotes, can pass that limit while it is small itself. The call, the URL's entry
in a bulk fetch or the item of the crawl then fails with
`HTML not rendered: the markdown needs more than 64 MiB` (or `the text`, `the
html`), and text that reads as more than 2,000,000 tags with
`HTML not rendered: more than 2000000 nodes`. A crawl still follows the links
of that page.

### Fetching, sessions and crawl

Eleven more functions go out to the network (plus `browser::crawl::items`,
which reads back what a crawl retained). They share one response envelope —
`{status, url, headers, cookies, encoding}` plus, on request, `extracted`
(from `selectors`), `content`+`format` (`markdown`/`text`), `html`, `metadata`
(`include_metadata`: title, description, language, canonical_url, og) and
`links` (`include_links`: absolute http(s) `<a href>` targets, no duplicates)
— so the parse layer above is reachable inline, without a second call. In safe
mode these fields share a 64 KiB budget, spent in the order `metadata`,
`extracted`, `content`, `links`, `html`; `links` keeps whole URLs and drops the
rest without a marker. `metadata` takes at most half of the budget when another
of these fields is asked for, and a value that does not fit whole is `null` (an
`og` key is left out). In every mode a metadata string is cut at 2,048 bytes
with a marker, a longer `canonical_url` is `null`, `og` keeps 64 keys, and a
page's links are read up to 32 MiB of URLs. A `<base href>` that resolves to
more than 2,048 bytes is ignored. When the
`Content-Type` header names no charset, safe-mode HTTP fetches of an HTML page
read it from a `<meta>` tag in the first 4096 bytes, and `encoding` reports it.
In safe mode, `browser::fetch` with `format` turns a PDF, Word, Excel,
PowerPoint, OpenDocument, EPUB or RTF response into markdown by sending its
bytes to `document::to-markdown`. That needs the document worker
(`iii call compose::add worker=document`); without it the call fails and says
so. A converted document is cut at 64 KiB (less per URL in bulk), and
`browser::fetch` cannot read the rest. A scanned PDF comes back nearly empty;
`browser::fetch` cannot OCR it.

Three fetch tiers, cheapest first; escalate only when the cheaper one fails:

| | engine | use when |
|---|---|---|
| `fetch` | safe: reqwest/rustls; compat: frozen curl-impersonate | static pages, APIs — no browser, fastest |
| `dynamic-fetch` | frozen Chrome over raw CDP | the page needs JavaScript to render |
| `stealthy-fetch` | frozen Chrome with the Patchright command/launch sequence, in its sandbox where the machine gives it one | the site sniffs for automation |

```bash
iii call browser::fetch --json '{
  "url": "https://example.com/",
  "selectors": [{ "name": "title", "css": "h1" }],
  "format": "text"
}'
# → { "status": 200, "url": "...", "extracted": { "title": "Example Domain" }, ... }
```

All three take a single `url` or a bulk `urls` list (bulk returns
`{results: [...]}`, where a failed URL contributes `{url, error}` instead of
sinking the batch). `dynamic-fetch` and `stealthy-fetch` additionally accept
`wait_selector` (+ `wait_selector_state`), `network_idle`, and `wait`.

`browser::auto-fetch` takes one `url` and picks the tier itself. It fetches
over HTTP and loads the page in Chromium, as `dynamic-fetch` would, only when
the answer is an HTML page that is a JavaScript shell (a script and almost no
text) or was refused (status 403 or 503, or a Cloudflare challenge page).
`tier` says which produced the result: `http` or `dynamic`. An HTML page over
1 MiB is never taken for a shell. In safe mode, with `format` set, a PDF or
Office answer on the HTTP tier comes back as markdown, as on `fetch`.
When Chromium fails or its page is no better, you get the HTTP page and a
`warnings` entry saying why. It takes only `url` and the output options
`fetch` takes; any other key is ignored, so each tier uses its own timeout and
no cookies or headers are sent. A refused connection or a timeout fails the
call, as on `fetch`; a 4xx or 5xx answer comes back as a page with its
`status`. A call takes at most about 2.5 minutes: 1.5 for HTTP, then 60 s for
one Chromium load, its start included. A document never goes to Chromium; its
conversion can add up to `max_timeout_ms` (2 minutes by default).

`browser::screenshot-url` captures a page as image content blocks the console renders
inline — downscaled to 1024px wide and split into at most six 1536px tiles,
with the caption saying so when a page is taller than that.

`session-open` / `session-fetch` / `session-close` / `session-list` keep state
in a private Scrapling registry. HTTP sessions retain one cookie jar/transport;
dynamic and stealthy sessions retain one browser process and context. All use
UUID4 hex ids and serialize requests FIFO per session. They never appear in
`browser::sessions::list`, and interactive ids are not accepted. One-shot
browser calls get a fresh process/profile; retries get a fresh page in that
process. Compat mode supports request proxies, remote `cdp_url`, and
`solve_cloudflare` on stealthy calls.

`crawl` walks links breadth-first from `start_urls`, extracting per page. It
stays on the seed domain by default (`www.` folded), strips URL fragments when
deduping, resolves relative links against the page's `<base href>` when it has
one, and stops at `max_pages` (20) or `max_depth` (2). Subdomains of the
seed and of `allowed_domains` entries are followed too unless
`include_subdomains: false`; `same_domain: false` follows links to any host.
`include_paths` and `exclude_paths` are regexes searched in each link's
percent-encoded path (no query); exclude wins, and start URLs and redirect
targets are not filtered. `include_paths: ["^/docs(/|$)"]` keeps a crawl under
`/docs`. It reads each origin's `robots.txt` once (at most 50 origins per
crawl) and obeys its `User-agent: *` rules: a disallowed URL is not fetched,
does not use a `max_pages` slot and is listed in `robots_skipped` (first 100).
The read follows redirects, and the last answer applies to the origin the crawl
asked: 4xx imposes no rules, while 5xx, a failed DNS lookup or no answer skips
the whole origin, with a `warnings` entry. A URL whose path and query pass
8 KiB is skipped when its origin has a `Disallow` rule. A redirect target is
checked before it is requested. A disallowed target is listed in
`robots_skipped`, and the page that redirected gives no item and uses no
`max_pages` slot. A target on an origin not read yet waits until that origin's
`robots.txt` is read, then the page is fetched again from the start. That read
counts toward the 50 origins, so a start URL that redirects to another origin
(`example.com` to `www.example.com`) uses two. With the `dynamic` and
`stealthy` fetchers, every navigation of the page itself is checked,
JavaScript and meta refresh included. Iframes and other resources are not.
`Crawl-delay` raises the delay between rounds (at most 300 s) and runs one page
per round, with a `warnings` entry. `ignore_robots: true` turns this off.
Items carry `metadata` and `links`
when the crawl asks for them (`include_metadata`, `include_links`). Compat mode
applies the 64 KiB budget to them only in live `browser::on-crawl-item` events,
and they count toward the retention caps below. The RPC response carries
`stats` and only a ≤10-item sample; `crawl: { id, items_function, function_id,
retained, dropped_events }` says where the rest is:

- **All items, after the call:** `browser::crawl::items { crawl_id, after?,
  limit? }` pages through every retained item in crawl order (`seq` 1..n,
  `next_after` to continue, ≤100 per page). Retention is worker-owned and
  in memory: the last 32 crawls, for 1 h after they finish, 32 MiB per crawl
  and 128 MiB in total, not across worker restarts. A crawl that hit a cap
  reports `retained` below `stats.crawled` and the read says `truncated`.
- **Live, while it runs:** observe `browser::on-crawl-item` with args
  `{ crawl_id }` and await the observer's `ready()` *before* calling
  `browser::crawl { crawl_id }`. Each target receives `{ crawl_id, event:
  "item", seq, item, truncated }` per page, in `seq` order, then one
  `{ event: "done", seq: n+1, stats, retained, dropped_events }`. Event items
  cut page content to 64 KiB (`truncated: true`); the full item is in
  `browser::crawl::items`. The crawl calls `browser::on-crawl-item` for every
  event and awaits the call, which returns `null` once every matching target
  answered or timed out (5 s each), so a slow consumer slows the crawl. A
  call that fails is counted in `dropped_events`; a consumer reads any `seq`
  it missed back with `browser::crawl::items`.

`crawl_id` is optional (default: a random id) and must not name a crawl that
is still running. The legacy `group_id` input works as the crawl id.
`stream_name` is deprecated and ignored: the crawl writes to no stream, the
call succeeds, and the response gains a `warnings` entry.
`stream: { name, group_id }` is still echoed for older callers; read
`crawl.id` instead. The crawl works on an engine without any stream worker.

`map` lists a site's URLs without fetching each page: the start page and its
links, then the `Sitemap:` lines of `robots.txt` and `/sitemap.xml`, following
index files and reading `.xml.gz`. Input `{url, search?, limit?,
include_subdomains?}` (`limit` 1000, at most 5000; subdomains on by default),
output `{urls, sitemaps, stopped}`. Only URLs on the start site are listed or
requested; redirects of robots.txt and sitemap files are followed only on the
start site. A `.xml.gz` sent without `Content-Encoding` is read in safe mode
only. A call reads at most 20 sitemap files, starts no new file once it has
read 50 MiB, and stops after 120 s, also when a request is still open. In safe
mode a file over 32 MiB is skipped and `urls` stays within 64 KiB. `stopped` is
`done`, `limit`, `budget`, `max_sitemaps`, `max_bytes` or `max_time`. Only the
first 4 MiB of each file's text are read for entries; the rest of a larger file
is ignored. The list is not filtered by robots.txt rules. To fetch the pages,
pass `urls` to `crawl` as `start_urls` and set `max_pages` to their number (the
default is 20).

**These functions take a caller-supplied URL, so they are an SSRF surface.**
Safe mode rejects caller proxies and checks every connection against private,
loopback, link-local (including cloud metadata), CGNAT, multicast and reserved
ranges. Set `browser.scrapling.allow_loopback: true` to scrape a local dev
server; every other private range stays blocked. Compat mode intentionally
reproduces the Python wrapper's unrestricted network behavior and should be
enabled only for trusted calls. All eleven functions remain at the
`needs_approval` default in `iii-permissions.yaml`, unlike the ten parse
functions. The crawl's `robots.txt` request always uses the checked HTTP
engine, in compat mode too, and never a proxy. A host the policy refuses gets
no robots rules, and its pages are fetched as before.

The guarantee differs by tier, and the difference is worth knowing:

- **`fetch` (HTTP) — checked before every hop.** Redirects are followed by
  hand precisely so each hop is validated *before* the request is made, and
  each connection is pinned to the address that was validated, closing the DNS
  rebinding window between check and connect. `Authorization` and `Cookie` are
  dropped on a cross-origin redirect, as curl has done since CVE-2018-1000007.
- **Browser tiers — checked at the socket boundary.** Safe-mode Chrome is
  forced through an in-process HTTP/CONNECT gate. The gate resolves, checks,
  and pins every destination before dialing, including redirect destinations;
  direct bypass, QUIC and WebRTC are disabled.

Two more safe-mode limits worth stating: response bodies are bounded at 32 MiB
whether or not the server declares a content length, and a `fetch` call is
capped at three times its `timeout` in total. Compat mode preserves the frozen
worker's unbounded response and retry/redirect quirks.

### Compatibility modes and certification

Request/response schemas are golden-pinned to the Python wrapper this
surface replaced. Every call is `browser::<leaf>`: the wrapper's
`scrapling::screenshot` is `browser::screenshot-url` here, while
`browser::screenshot` is the interactive session screenshot. The
`stream_name` crawl input is accepted for compatibility but ignored.
`ignore_robots` and `robots_skipped` are additions: unlike the Python
wrapper, the crawl obeys `robots.txt` in both modes unless
`ignore_robots: true`.

`security_mode: safe` is the default. It keeps SSRF checks and resource
ceilings, refuses network options the safe engine cannot enforce, rejects
`verify: false`, and bounds adaptive storage. `security_mode: compat` is only
eligible on Tier-1 Linux x86_64/aarch64 builds produced with the certified
curl-impersonate and Chromium artifacts. Other targets reject compat instead
of silently degrading. Eligibility is not a claim that an arbitrary local
build is certified: builds without the frozen artifacts return a capability
error, and callers should keep using safe mode.

The parser/query core, CSS-to-XPath translation, XPath 1.0 evaluation, Python
regex behavior, Markdown conversion, selector generation, and adaptive
relocation are repository-owned compatibility implementations covered by
exact differential fixtures. Adaptive queries persist element identities in
SQLite at `adaptive_storage_path`; parse functions remain auto-allowed, so
operators should treat that path as durable worker state. Safe mode enforces
`adaptive_max_bytes` (256 MiB by default) and rolls back a write that would
exceed it. Compat mode keeps the frozen worker's unbounded behavior.

Safe HTTP uses the bounded native engine. Compat HTTP is linked to the frozen
curl-impersonate archive; compat browser calls use the certified Chrome build
through raw pipe/WebSocket CDP and reproduce the frozen Playwright/Patchright
sequences, but pass `--no-sandbox` only where Chromium has no sandbox.
Persistent browser sessions, proxy rotation, remote CDP,
Cloudflare handling and screenshot transforms use that same private runtime.
Certified builds fail when pinned artifacts are absent or mismatched; there is
no silent fallback from compat to safe.

The standalone `scrapling` worker was the oracle and the production
fallback during rollout. It has been removed, and with it the Python
differentials that compared the two implementations call by call.

### The parse goldens

`tests/golden/schemas/browser.*.json` and `tests/golden/behavior/**` are the
frozen record of what the Python implementation answered, captured while both
ran side by side. They are no longer regenerable — the generator ran against
that implementation — so they are now ordinary regression fixtures: a test
failure means this worker's behavior moved, and the fixture is only ever
updated by hand, deliberately, with the change explained.

## Configuration

Stored in the `configuration` worker under the `browser` key. `data_dir` is
read at startup; `engine`, `executable`, `headless`, and the viewport apply
the next time a browser process launches (a profile's first live tab after
boot, or after all of its tabs went to sleep). Scrapling settings live in an isolated nested
block: bulk/default policy can be read per call, while the session cap, idle
timeout, and adaptive database path are snapshotted at worker startup.
Restart after changing a startup-snapshotted value.

```yaml
browser:
  engine: chromium          # chromium | lightpanda | obscura (see Engines above)
  executable: ''            # empty = auto-detect Chrome/Chromium/Edge (then the browser::chromium::install copy), or `lightpanda` / `obscura` on PATH
  # chromium_provider: { worker: vendor-chromium, timeout_ms: 10000 }   # a worker that supplies the interactive Chromium (above)
  data_dir: ./data/browser  # profile/ (cookies, logins), own-profiles/, downloads/, recordings/, previews/, tabs.json; startup setting
  headless: true            # false shows a real window locally
  max_sessions: 4           # live tab target across profiles, plus up to four if all are busy
  max_browsers: 3           # profiles in use at once, a Chromium each; busy profiles stay open
  console_buffer: 500       # per-session console ring buffer (entries)
  network_buffer: 500       # per-session network ring buffer (entries)
  viewport_width: 1280
  viewport_height: 800
  default_timeout_ms: 30000 # navigation/act/evaluate default
  max_timeout_ms: 120000    # ceiling; caller timeout_ms clamped DOWN to this
  inactive_after_ms: 1800000 # unused, unwatched tabs sleep after this (incognito closes); 0 disables
  screenshot_quality: 60    # JPEG quality 1-100 (screenshots)
  frame_density: 2          # 1-3: device pixels per CSS pixel the live view can stream; see below
  live_view_quality: 70     # JPEG quality 1-100 of live-view frames
  live_video: true          # the live view as video (WebRTC); false = JPEG pictures only; see below
  live_view_max_kbps: 25000 # video: most one stream may use, 500-100000
  live_view_ice_servers: [] # video: stun:/turn: servers for a viewer on another network
  allowed_schemes: [http, https, file]  # `file` lets browser::navigate open local files; see below
  max_snapshot_nodes: 2000  # a11y outline size cap
  render_pdf_max_concurrent: 2  # slots held from decoding through disposal
  render_pdf_timeout_ms: 90000  # total time per page, including queueing and startup
  render_pdf_max_bytes: 49283072  # largest PDF browser::render-pdf-page takes, decoded (47 MiB)
  recordings_max_days: 7    # recordings kept in the worker are deleted after this; 0 keeps them
  recordings_max_mb: 2048   # and the oldest first past this; 0 is no limit
  default_origin_policy:    # omitted fields default to allow
    access: allow
    downloads: allow
    uploads: allow
    scripting: allow
  origin_policies:
    'https://app.example.com:8443':
      uploads: deny
    app.example.com:
      scripting: deny
  allow_history_access: true
  allow_cookie_import: true
  allow_attach: false       # true = allow sessions::attach into a running browser's real profile
  allowed_proxies: []       # proxies an incognito tab may use, e.g. ['socks5://127.0.0.1:1080']; empty = none

  scrapling:
    security_mode: safe        # safe | compat; compat is Tier-1 certified builds only
    chromium_executable: ''    # certified Chrome path; empty = discovery
    allow_loopback: false      # true = permit 127.0.0.1 / ::1 in outbound calls

    defaults:
      impersonate: chrome
      headless: true
      network_idle: false
      proxy: ''
      include_html: false

    max_bulk_concurrency: 5
    max_sessions: 8
    session_idle_timeout_s: 900
    adaptive_storage_path: data/scrapling/elements.db # relative to III_COMPOSE_DIR
    adaptive_max_bytes: 268435456 # safe only; compat preserves the unbounded wrapper behavior
```

`frame_density` (default 2) launches Chromium with
`--force-device-scale-factor`, so a native viewer on a dense screen can ask
for frames at up to that many pixels per CSS pixel (see
[Live view for native viewers](#live-view-for-native-viewers)). At 1 a
phone's view gets about 41% of the pixels it shows, and text is blurry; at
2, about 82%. Measured against 1, the tap-to-frame time (about 90 ms) and
the frame rate (28-30) do not change; a viewer streaming at scale 2
receives about 2.5x the bytes per frame, and only while the page changes (a
412x915 text page at quality 60: about 45 KB per frame at 1x, 113 KB at 2x,
plus a third more as base64 on the bus). The setting is the whole
browser's, so every tab, watched or not and agent-only ones included,
rasterizes at that density: about 10-15% more Chromium memory (some 48 MB
for the first tab, 16-19 MB for each further one, 30-40 MB more for a
watched one). On a small host running many agent tabs, set it to 1.
Screenshots, PDFs, picks and `browser::act` coordinates stay in CSS pixels
whatever the setting, since every tab keeps an explicit device scale factor
of 1, and the console keeps getting CSS-sized frames.

A page reads the scale factor its tab was given (1, or what `browser::resize`
set) as `devicePixelRatio`, but for Chromium 159 to 161 without a window: there
every page reads `frame_density`. These versions lay a frame of another site
out at the wrong size when the two differ (a 300 px frame took itself for 600).
Pictures, coordinates and what `browser::resize` does to a screenshot's size
stay as they are; a page may load larger images, or pick the layout it has for
dense screens. At `frame_density: 1` it reads 1.

`file` is on the default scheme list so `browser::navigate` can open a local
file. It is worth knowing what that permits: navigation is not checked against
a session's filesystem scope the way the workers that read files directly are,
so anything that can reach `browser::navigate` can open any file this process
can read. One exception: no tab opens the worker's own folder (`data_dir`), and
none attaches to the worker's own browser. A file that a tab of the same profile
downloaded opens. A file of that folder that a page's window downloads is deleted
at once, and can lie among the downloads for a moment. No tab opens the control
page of the worker's own browser. In a browser the worker is only
connected to, this holds for the tab's own page, not for a frame of another site
inside it.
Narrow the list on a shared machine. Rendering a PDF does not need it: `document::ocr` hands the PDF's bytes to `browser::render-pdf-page` (see
[Rendering a PDF from bytes](#rendering-a-pdf-from-bytes)), so `file` can come
off the list without losing OCR of scanned PDFs.

Origin policy keys do not accept wildcards. An exact origin, including its
scheme and non-default port, wins over a bare host; a bare host matches any
scheme or port. Origin keys are URL-normalized before matching, including
lowercased hosts and removal of explicit default ports; bare-host keys match
case-insensitively. URLs with no matching key use `default_origin_policy`.
Each policy field defaults to `allow` when omitted.

Sessions started while any origin policy is configured reload the policy on
every top-document request, so edits apply to their later navigations. A
session started with no origin policy does not enable interception; adding the
first policy later applies the navigation gate to new sessions.

The compatibility fields are part of the stable configuration surface.
Non-Tier-1 or artifact-free builds retain safe mode and reject compat
explicitly instead of approximating it.

The declared production envelope is 4 GiB memory and 2 CPUs. Tier-1 release
validation budgets for five concurrent browser processes; that is a release
test envelope, not permission to exceed configured session caps.
`browser::render-html` is not in that budget: it draws in what is free.

## Event functions

The worker hosts one function per kind of browser event. Each is private
(only this worker calls it), and its handler returns the event it is called
with, so an observer receives the event. The worker calls a function only
while something observes it. Other workers and the console UI observe them
with `iii.observe`:

| Function | Args | Called when | Event (what observers receive) |
|---|---|---|---|
| `browser::on-session-started` | none; filter on `input.session_id` | A tab opened and is ready | `{ session_id, url, headless, preview, timestamp }` — `preview: false` when the opener passed `preview: false` to `sessions::start` (the console's own tab controls do), `conversation_id` when it was opened for a conversation. One that a site opened has `opener` and `by` too (see [Windows that a site opens](#windows-that-a-site-opens)) |
| `browser::on-session-stopped` | none; filter on `input.session_id` | A tab closed for good | `{ session_id, reason: "stopped" \| "idle" \| "expired" \| "crashed" \| "make_room" \| "closed", timestamp }` — `closed`: a window of a site's, by its own page or by a rule of the operator's |
| `browser::on-session-updated` | none; filter on `input.session_id` | A tab woke (`active: true`), went to sleep (`active: false`), its live page's title changed (`active: true`), its profile was renamed, its `holder` did ([Who has a page](#who-has-a-page)), its `asks` ([What a page asks](#what-a-page-asks)), or how many things are wrong on it ([What went wrong on a page](#what-went-wrong-on-a-page); at most once a second for that) | `{ session_id, active, url, title, holder, asks, wrong, profile?, asleep_because?, timestamp }` |
| `browser::on-step` | none; filter on `input.session_id` | An agent began something in a tab, ended it, or its words changed ([What agents do](#what-agents-do)) | `{ session_id, step }` |
| `browser::on-navigated` | none; filter on `input.session_id` | The page committed a navigation | `{ session_id, url, timestamp }` |
| `browser::on-console-event` | none; filter on `input.session_id` | A console/log/exception entry was captured | `{ session_id, entry }` |
| `browser::on-network-event` | none; filter on `input.session_id` | A network request completed or failed | `{ session_id, entry }` |
| `browser::on-picked` | none; filter on `input.session_id` | The human picked an element in inspect mode. Not for agents | `{ session_id, element, timestamp }` |
| `browser::on-handoff-requested` | none; filter on `input.session_id` | An agent asked a human for a step (CAPTCHA, 2FA, payment) | `{ session_id, handoff_id, instructions, confirm_label, timestamp }` |
| `browser::on-handoff-resolved` | none; filter on `input.session_id` | What was asked for is over: done, no longer waited for (`timeout`), or gone with its tab or for another request (`cancelled`) | `{ session_id, handoff_id, via: "in_page" \| "confirm_call" \| "timeout" \| "cancelled", timestamp }` |
| `browser::on-download-changed` | none; filter on `input.session_id` | A download started, progressed, or finished (re-read `browser::downloads::list`) | `{ session_id, timestamp }` |
| `browser::on-recording-changed` | none; filter on `input.session_id` or `input.recording_id` | A recording started, finished, failed, was put in Storage, or was deleted, by hand or by the limits (re-read `browser::recording::list`) | `{ recording_id, session_id, change: "started" \| "finished" \| "failed" \| "kept" \| "deleted", started_by?, timestamp }` |
| `browser::on-frame-event` | `{ session_id? }` | Internal: a live screencast frame of a watched tab (console viewport plumbing). Not for agents | `{ session_id, frame, width, height, frame_seq, timestamp }` |
| `browser::on-field-event` | `{ session_id? }` | Internal: the field of a watched tab that has the focus, whenever it changes ([Typing](#typing-from-a-phone)). Not for agents | `{ session_id, rev, field, ack, refused? }` |
| `browser::on-ask-event` | `{ session_id? }` | What the page of a tab asks and nobody answered yet, whenever it changes ([What a page asks](#what-a-page-asks)) | `{ session_id, asks }` |
| `browser::on-chromium-install-progress` | none; filter on `input.job_id` or `input.phase` | A `browser::chromium::install` job entered a phase or moved ~1 % (at most every 250 ms) | `{ job_id, phase: "resolving" \| "downloading" \| "extracting" \| "verifying" \| "done" \| "failed", version?, bytes_done, bytes_total?, path?, error?, hint?, timestamp }` |
| `browser::on-crawl-item` | `{ crawl_id? }` (at most 256 bytes) | A `browser::crawl` page was crawled, or the crawl ended | `{ crawl_id, event: "item", seq, item, truncated }` per page in `seq` order, then `{ crawl_id, event: "done", seq, stats, retained, dropped_events }`; see Fetching, sessions and crawl |

Delivery. iii delivers each call to every observer whose filters match, with
two exceptions:

- `browser::on-frame-event` gives each frame to the observers of its tab
  (args `{ session_id }`) and to the observers without args, and the frame
  pump copies no frame for a tab nobody observes. Viewers observe with
  `max_in_flight: 1`, which keeps the frames in order; it skips none: the
  engine queues what arrives while one is out (up to 1,024 calls per
  observer), so behind a slow network the picture falls behind the page.
  A viewer that is not on the worker's machine pulls instead (see Live view
  for native viewers).
- `browser::on-crawl-item` calls each matching observer's target itself, with
  the event as its payload, and waits for the answer (5 s each). The caller
  gets `null` once every target answered or timed out. The crawl awaits each
  call, so a consumer's events arrive in `seq` order and a slow consumer
  slows the crawl. `capture` does not apply. The worker accepts at most 64
  observers (`OBSERVER_LIMIT`), and a disposed observer frees its place; an
  empty or longer than 256 bytes `crawl_id` is `INVALID_ARGS`.

Every other function takes no args: an observer that passes args gets
`INVALID_ARGS` from the engine.

```ts
// each target receives the Observed envelope; the event is its `output`

// one tab's console entries, as they are captured
iii.observe(
  {
    function_id: 'browser::on-console-event',
    filters: { 'input.session_id': { $eq: sessionId } },
    capture: ['output'],
  },
  'my-worker::on-console-entry',
)

// every tab opening and closing
iii.observe({ function_id: 'browser::on-session-started', capture: ['output'] }, 'my-worker::on-tab')
iii.observe({ function_id: 'browser::on-session-stopped', capture: ['output'] }, 'my-worker::on-tab')

// one tab's live frames, for a viewer on this machine
iii.observe(
  { function_id: 'browser::on-frame-event', args: { session_id: sessionId }, capture: ['output'] },
  'my-viewer::paint',
  { max_in_flight: 1 },
)

// one crawl's items: observe, wait until the observer is active, then crawl
const items = iii.observe(
  { function_id: 'browser::on-crawl-item', args: { crawl_id: 'docs' } },
  'my-worker::on-crawl-item',
)
await items.ready()
await iii.call({ function_id: 'browser::crawl', payload: { url: 'https://example.com/', crawl_id: 'docs' } })
await items.dispose()
```

`browser::on-console-event` is high-volume; observe it with an
`input.session_id` filter and treat `browser::console::read` as the durable
record.

What a person picks goes to the page they picked it in. It reaches an agent
when they send it, with a `ref` that `browser::act` accepts directly. So an
agent's observer (`harness::observe`) of `browser::on-picked`,
`browser::on-frame-event` or `browser::on-field-event` is refused
(`NOT_FOR_AGENTS`); any other target may observe them.

These take no observers at all (`NOT_OBSERVABLE`), since their calls carry what
is typed in a page or read from it, a site's cookies, a proxy's login, or
somebody's documents:
`browser::act`, `run`, `find-in-page`, `snapshot`, `elements`, `dom::read`,
`frame`, `fetch`, `stealthy-fetch`, `dynamic-fetch`, `auto-fetch`,
`screenshot-url`, `session-open`, `session-fetch`, `crawl` (`on-crawl-item`
tells of its pages), `render-html`, `cookies::list`,
`cookies::set`, `field::get`, `field::edit`, `field::step`, `ask::get`,
`ask::answer` and `ask::file`. What those from `act` to `crawl` take and
answer, their error texts, the events of picks and frames, and a crawl's pages
(`on-crawl-item`, `crawl::items`) are not in the engine's traces either.

### What the worker observes

- `configuration::on-updated`, filtered to the `configuration:updated`
  events of its own entry (`input.id`, `input.event_type`), with
  `browser::on-config-change` as the target, which re-reads the entry and
  applies it.
- `harness::hook::on-pre-generate`, with args
  `{ on_error: "fail_open", inject_prompt }` and `browser::inject-guidance`
  as the target, while `scrapling.inject_guidance` is on: the harness appends
  the scraping guidance to agent system prompts. Turning the setting off
  disposes the observer; turning it on observes again, without a restart.
  The observer stays `pending` while no harness runs.

## Live view for native viewers

The console's live view is anonymous: each `browser::screencast::start`
counts one more viewer and each `browser::screencast::stop` one fewer. A
native app cannot promise that stop (the OS may kill it in the background),
so it names itself instead and holds a lease:

```json
{ "session_id": "b1", "viewer_id": "android-7f3c-12-1", "lease_ms": 20000, "scale": 2.63 }
```

- `viewer_id` (up to 128 characters) makes `screencast::start` idempotent:
  the first call joins (one screencast consumer, one pane viewer unless
  `preview`), every later one only renews the lease and updates `scale`.
  Renew well inside `lease_ms` (default 20000, held to 5000..120000; the
  app renews every 6 s). `screencast::stop` with the same `viewer_id`
  releases it; an unknown or lapsed id releases nothing.
- A viewer whose lease lapsed is dropped within about two seconds (a reaper
  runs every 2 s; the worker logs `screencast viewer lease expired`). The
  screencast stops if nobody else watches, and the tab, unwatched again,
  sleeps on its `inactive_after_ms` like any other. Leases live with the
  page: a tab that sleeps or closes drops them, and the next renewal after
  a wake joins afresh.
- `scale` (0.5..3, default 1) is the frame pixels the viewer wants per CSS
  pixel. The cast runs at the largest named viewer's scale, held to
  `frame_density` (so at a `frame_density` of 1 only a scale below 1
  changes anything: smaller frames, less to send) and to at least 1 while
  the console also watches. A change restarts the cast. Frames keep reporting
  `width`/`height` as the viewport in CSS pixels, the coordinate space of
  `browser::act`, whatever the JPEG's own size.
- Every restart of the cast (a viewer joining, a resize, a navigation, a
  change of scale) brings a frame of the current viewport with a newer
  `frame_seq`, even on a page that never repaints: Chromium does not always
  send one there (the frame of a restart can come at the old size, which
  is never published, or not at all), so when none has gone out 150 ms
  after the restart the worker captures the visible viewport, sized like
  the cast's frames, and publishes it.

A named viewer has two ways to its frames. It observes
`browser::on-frame-event`, or, over any network, it pulls: it keeps one to
four calls of `browser::frame` waiting, each of them room for one picture.

```json
{ "session_id": "b1", "viewer_id": "android-7f3c-12-1", "since_frame": 41, "wait_ms": 10000 }
```

- With `wait_ms` (0 to 25000, held to that) the call is answered with the
  newest picture as soon as there is one this viewer was not handed and that
  is newer than `since_frame` (the newest it has painted), in the order the
  calls came; no picture goes to two of them. Pictures nobody waits for are
  left out, so a slow viewer sees fewer of them, never older ones.
- No picture in `wait_ms`: the answer has no `frame`, and `frame_seq` is the
  caller's own `since_frame`. A page at rest costs one empty answer per
  `wait_ms`.
- `active: false` means this viewer has no lease (it stopped or lapsed, the
  tab sleeps or closed): calls still waiting are answered with it at once,
  and the viewer starts the screencast again. A call that arrives a moment
  before its viewer's `screencast::start` waits up to 1.5 s for it.
- Sharp at rest, light in motion. The time from an answer to the viewer's
  next call says what its network takes. When that is under 20 sharp pictures
  a second, and lighter ones would bring more, the cast goes down to one
  pixel per CSS pixel while the page moves (some 60 KB instead of 170 for a
  phone at density 2), and 250 ms after the last movement the page is
  captured once at the viewer's own scale. A small change of a page at rest
  (a caret, a typed letter) comes as the next such capture, so the text never
  blurs and sharpens under it. The cast is one for the tab, at what its
  named viewers' networks take: it stays sharp while one with a faster
  network wants it so, and two that pull share one density. Observers of
  `browser::on-frame-event` and viewers without a `viewer_id` get the cast as
  it is, and never make it sharper. `width` and `height` are the page's
  either way.
- To know the way there and back, one of a viewer's first two calls may come
  back at once without a picture.
- At most four calls wait per viewer; a fifth sends the oldest home without a
  picture. A picture handed to a call whose connection died is handed out
  again after 2 s.
- Without `viewer_id` and `wait_ms`, `browser::frame` is a plain read: the newest picture of
  the running screencast, or, while nobody watches the tab, one captured for
  it (a picture up to a second old does; none in 1.5 s answers without). The
  pictures of a screencast that ended are never the first of the next one.

### Thumbnails of many tabs

A grid of tabs wants a small picture of each, now and then, and must not hold
them for it. A `browser::screencast::start` with `preview: true`, a
`viewer_id` and `max_width` or `every_ms` asks for that:

```json
{ "session_id": "b1", "viewer_id": "grid-7f3c-b1", "preview": true, "max_width": 340, "every_ms": 1000 }
```

- The pictures come by `browser::frame` with the same `viewer_id`, `wait_ms`
  and `preview: true`, as above; `browser::on-frame-event` has none of them.
  Without `preview` such a call is known by its `viewer_id` once the start
  arrived. The lease is that of any named viewer: renew it, or stop.
- One picture when the page changed, about one per `every_ms` (default 1000,
  held to 500..60000) at most, and none while it stands still. After one that
  came late the next may come up to a quarter sooner. `max_width` is in the
  picture's own pixels (default 340, held to 64..1024); `width` and `height`
  are the page's. A picture 340 pixels wide weighs from 10 KB (a desktop page)
  to 40 KB (a phone page full of text) as it travels. All who look at a tab
  get the same one, at the widest `max_width` and the shortest `every_ms`
  among them.
- It is a look, whoever starts it: a page that a person has (see
  [Who has a page](#who-has-a-page)) keeps its thumbnail, which is no screen that
  shows them the page.
- Chromium says when a page changed, and now and then it keeps one change to
  itself, or its screencast falls silent. The first is made good two turns after
  the last picture: the screencast starts once more, with the page as it is. One
  that begins without a picture is started once more as well, and the page
  is captured in its place: after 4 turns, 8, 16, and every 32 from then on (a
  minute at most) while nothing changes, and each turn when something does.
- It is not watching. The tab counts as unwatched, sleeps on its
  `inactive_after_ms`, and gives its place when another tab opens past
  `max_sessions`. Asleep it stays asleep, whoever starts or asks.
- A tab asleep answers with its last picture and `asleep: true`; `active` stays
  true while the lease does. The picture is taken as the tab goes to sleep and
  kept in `<data_dir>/previews` until the tab closes or
  `browser::clear-browser-data` runs, so it is there after a restart too, as wide
  as it was taken, whatever `max_width` asks. An incognito tab never sleeps: its
  pictures stay in memory and go with it.
  Where an origin policy denies `access` or `downloads`, no picture outlasts
  the page.
- When somebody watches the same tab, the thumbnails are made from their
  screencast. One `viewer_id` has a thumbnail or a screen of a tab, the one it
  started last.
- Lightpanda draws no pages, so the start is refused there, also for a tab
  asleep that would open in it.

`preview: true` alone is the console's corner preview: it watches the tab, and
only leaves its size alone.

`browser::resize` with `mobile: true` makes the tab a phone the page can
see: the mobile viewport, touch input (`navigator.maxTouchPoints` 5,
`(pointer: coarse)`), and an Android Chrome user agent of the running
Chromium's major version with matching client hints
(`navigator.userAgentData.mobile`, platform `Android`). A left click from
`browser::act` then arrives as a tap (`Input.dispatchTouchEvent`: touch
events, then the click the page makes of them; in a frame of another site, a
mouse click). `mobile: false` (or
omitting it) restores the desktop page exactly as the tab opened it. The
response carries `mobile` (the mode in force) and `mode_changed`: the user
agent reaches the page on its next load, so reload once when it is true.
The emulation lives with the page: a tab that slept wakes as a desktop at
the configured viewport, so a viewer resizes again when it reattaches.

`browser::act` `scroll` takes `delta_x` (positive scrolls right) next to
`delta_y`; a scroll that names only `delta_x` moves sideways only, and one
that names neither still pages down 600 px; each delta is held to
±100 000 px, and `click_count` to 1–3. Nothing is drawn into the page
for an action, an agent's or a person's: the live view is the page as it
draws itself (`ghost_cursor` is accepted for older callers and ignored).

Every tab opens on `about:blank` before its first page; `browser::history`
never steps back (or forward) onto it, so Back from a tab's first page
answers `moved: false` at once.

## Video live view (WebRTC)

The live view is video wherever the tab can be captured, and JPEG frames
where it can't. To have pictures only, set `live_video: false` ("Show the page
as video" in the settings); it applies when the browser next launches.
`live_video` took the place of `live_view: screencast | webrtc`: a stored
`live_view` is accepted and no longer read, so a worker that was set to
`screencast` shows video until `live_video` is off.

Chromium does every expensive step itself: a small extension the worker
loads into its own Chromium (`live-view/`, loaded over CDP
`Extensions.loadUnpacked`, nothing installed in a profile of yours) captures
the tab with `chrome.tabCapture` straight from the compositor, encodes it
with Chromium's WebRTC stack (H.264 in hardware where the OS has it,
VideoToolbox on macOS; VP8 otherwise) and sends it peer-to-peer to the
viewer's `<video>`. Clicks, keys, wheel and hover come back on two data
channels of the same connection (an ordered one for presses and keys, a
lossy one for hover) and reach the page as real `Input.*` events through
`chrome.debugger`, so `:hover`, keydown handlers, drags, ⌘/Ctrl shortcuts,
copy and paste behave as in a local browser. Outside macOS the capture host
opens with the first stream, so a browser nobody watches pays nothing for it.
The worker's iii functions only carry the handshake:

| Function | Input | Output |
|---|---|---|
| `browser::stream::start` | `{ session_id, viewer_id, scale?, lease_ms?, screen_width?, screen_height? }` | `{ stream_id, sdp, width, height, frame_width, frame_height, input, ice_servers }` (the offer) |
| `browser::stream::answer` | `{ session_id, viewer_id, sdp }` | `{ ok }` |
| `browser::stream::renew` | `{ session_id, viewer_id, scale?, lease_ms? }` | `{ alive }` |
| `browser::stream::stop` | `{ session_id, viewer_id }` | `{ ok }` (idempotent) |

A stream holds a lease like a named screencast viewer (renew inside
`lease_ms`; a lapsed one is closed by the same reaper), counts as watching
the tab (it does not sleep), and follows `browser::resize` and the viewer's
`scale` (up to `frame_density`) without reconnecting. Several viewers of one
tab share one capture: a page can be watched on the phone and on the computer
at once. It has one size and one mode, those of the last `browser::resize`,
whoever sent it: the viewer that changed size, or was used, last wins (each
sends its own size again when the person comes back to it), and the others show
that page in the space they have. A dropped connection reconnects on its own
and keeps the last frame on screen until the new one plays. The viewer falls back to
the screencast whenever a stream cannot start (the error says `live view
unavailable`): incognito tabs (Chromium
cannot capture another browser context), attached browsers, the Lightpanda
and Obscura engines, a browser without WebRTC, or
`localStorage['iii.browser.live-view'] = 'screencast'` in the console.

A viewer with a touch screen sends its fingers as they are, on the ordered
channel, and the page gets real touches (`Input.dispatchTouchEvent`): the
page scrolls, flings, swipes, pinches and focuses its fields as on a phone.

```json
{ "t": "t", "k": "m", "p": [[0, 120.5, 340]], "ts": 81234.5 }
```

`k` is `s` (a finger went down), `m` (moved), `e` (lifted) or `c` (the
gesture was taken away); `p` the fingers still on the page after it, as
`[id, x, y]` in the pixels of the `size` message, whatever the page's own
zoom (empty for the last lift and for `c`); `ts`
milliseconds on the viewer's own clock: only the distances count, and they
reach the page as they were, so a fling keeps its speed over an uneven
network. One viewer's fingers are on a tab at a time. What a viewer leaves
behind when its stream or its connection ends is let go: its fingers are
cancelled, its mouse buttons (where the mouse was last) and its keys released.
CDP lifts all fingers or none, so when
one of several leaves, the page hears of it once another moves: all are
lifted and those left touch again. The `size` message says `touch: true`
when the page takes them.

Over a frame of another site a gesture is a mouse instead, because Chromium
misplaces an injected touch there: a tap is a click, a drag turns the wheel
(the frame's, then the page's), and a finger held still for half a second
holds the button down. A finger that comes over such a frame while it scrolls
the page scrolls on by the wheel. A pinch with a finger there does not zoom.
What the page has over the frame (a menu, a carousel over a map) is touched
as the rest of the page is.

Such a frame that comes while a finger is on the page would have the touches on
their way read as places in it. So its document waits until it is known where
the frame is and those touches are in the page, some milliseconds; under a tap
or a pinch, and while the page does not show the frame, until the fingers leave.
Without a finger on the page none waits. If the host page goes or hangs under a
finger, the worker opens another, and what waited comes in. On a Chromium older
than 152, a frame that loaded hidden and is shown under a moving finger can
still make the page jump: until then Chromium itself read the touches as places
in that frame.

On one machine no ICE server is needed. For a viewer on another network,
list STUN/TURN servers in `live_view_ice_servers` (for example a self-hosted
coturn); media never passes through the iii engine either way.

Measured on one M-series Mac (2880x1552 frames at density 2, 1440x776 CSS
viewport, the same scripted page and workloads for both, p50 / p95 over
three interleaved rounds):

| | Screencast | WebRTC video |
|---|---|---|
| Frames shown, idle page with a running clock (fps) | 6 | 58 |
| Frames shown while scrolling (fps) | 28 | 58 (60 decoded) |
| Page to screen, idle (ms) | 104 / 201 | 46 / 47 |
| Page to screen, scrolling (ms) | 103 / 133 | 51 / 55 |
| Click to screen (ms) | 353 / 385 | 60 / 112 |
| Key to screen (ms) | 115 / 193 | 56 / 73 |
| Bandwidth idle / scrolling (Mbps) | 16 / 80 | 2.4 / 9.4 |
| CPU while scrolling: worker + engine (% of a core) | 18 | 0 |
| CPU while scrolling: Chromium / viewer | 135 / 120 | 64 / 76 |
| Resize until the picture matches (ms) | 334 | 383 (the page reflows live while dragging, below) |

The screencast's clicks wait out the console's double-click window; on the
video path a click is a real press, delivered within about 10 ms. These
keep the video path close to a local window:

- **No playout buffer.** The host's Chromium runs with
  `WebRTC-ForceSendPlayoutDelay/min_ms:0,max_ms:0/`, so every frame carries
  a zero playout delay and the viewer shows it the moment it decodes. Without
  it the viewer's jitter buffer held each frame 30-40 ms. Set
  `III_BROWSER_FIELD_TRIALS` on the worker to override the trials (empty for
  none) when measuring.
- **Wheel and hover at the frame rate.** Chromium acks a synthetic wheel or
  move about two frames after sending it, so up to three of each are kept in
  flight; awaiting each one let the page scroll at 29 Hz in double steps.
- **A first frame at once.** The capture hands out a frame when the page
  paints, or once a second, so a page at rest kept a new viewer waiting up to
  that second. The track goes off and on the sender when the connection is
  up, which asks the capture for a frame.
  The offer does not wait for the addresses only TCP would use, and a tab
  that sleeps is shown (and sized) while its page loads. On one machine the
  first frame is there 0.3 to 0.4 s after `browser::stream::start`, 1.0 to
  1.7 s after a tab is back from sleep. A page busy with its own script holds
  none of it, a host that stopped answering is replaced (its viewers' next renewal
  says `alive: false`), and what does not open in 5 s is an error.
- **A page that turned, not the one before.** A page at rest paints nothing, so
  after a resize the host asks the capture for a picture. One made before the
  page got there is cut out of the page as it was, at the size of the new one,
  and the page's own could be lost just after it: a track with a frame rate of
  its own leaves out what comes less than 5 ms later, and now and then Chromium
  sends none. The viewer then kept the old one for as long as the page rested.
  The rate is the capture's alone now, and the host asks until a picture was
  made of the page in its new shape.
- **One capture of a tab, never lost.** Chromium captures a tab once at a
  time, so all its viewers share one, also one still on its way, and each
  starts and stops without touching the others. A capture that begins while
  the page is being loaded again (a phone's first `browser::resize` changes
  the mode, and the app reloads and starts its stream at once) is lost with
  the old document, and Chromium then refuses the tab any other. So a stream
  waits for the document a navigation of the worker's brings, up to 1.5 s,
  and a navigation for a capture on its way. A page that reloads itself just
  then can still lose one: the worker loads the extension again, which frees
  the tab, and the stream starts about a second later (the browser's other
  streams say `alive: false` and start again).
- **No lock-in after a long scroll.** Once a region has repainted steadily
  for about a second (a held scroll), Chromium's tab capture keeps only
  frames that repaint that region, and for 250 ms after it stops drops every
  other one, so the click after a scroll showed about 270 ms late. Input in
  that window is followed by a few frames of an invisible full-viewport
  DevTools overlay highlight, which the capture keeps (about 90 ms now).
- **Live resize.** Each change of the encoded size costs a new encoder
  session, a keyframe and a decoder reset (about 150 ms of frozen picture),
  so while a pane is dragged the host streams a fixed-size picture instead:
  every captured frame drawn at the page's own size into the top left of a
  canvas (at most 2.4 MP), the rest filled with the page's edge colour, and
  the viewer shows it at one CSS pixel per page pixel, clipping or revealing
  an edge the way a window does. The page reflows at the frame rate (58 fps,
  36 ms glass to glass on the bench page); 500 ms after the last step the
  stream goes back to the sharp, exactly sized track. The capture is opened
  with a floor of another shape, so Chromium sends frames in the tab's own
  shape and the host can tell which requested size each one shows.
- **The page's own colours.** Without a GPU, Chromium turns the captured page
  into YUV with BT.601 and labels it BT.709, for H.264 and VP8 alike: a pure
  green was drawn as (0, 216, 0). There (`SystemInfo.getInfo`:
  `gpu_compositing` is not enabled) the host puts each frame in a new one
  with the right label before the encoder, so a viewer goes by the stream's
  own header. It costs a copy (2 ms for 824x1520) and changes neither the
  frame rate nor the delay; with a GPU the label is right and no frame is
  touched.
- **A ceiling sized to the screen.** A tab capture's maximum size is fixed
  for its life and Chromium allocates its buffers at that size, so the
  viewer sends its screen size (`screen_width`, `screen_height`) and the
  capture is opened for that: a pane can grow to full screen without a new
  capture, and an 8K ceiling (4x the CPU, a third of the frame rate) is
  never paid for. Growing past it opens a new capture on the tab's queue.

No frames cross the iii bus, so the worker and the engine do nothing while
a person watches; Chromium encodes in hardware and stops paying for JPEG
compression and base64.

## Typing from a phone

A picture of a page opens no keyboard. So while somebody watches a tab, the
worker says which field of the page has the focus, and takes what is written
in it. This is plumbing for the live view: an agent fills a form with
`browser::act`.

| Function | Input | Output |
|---|---|---|
| `browser::field::get` | `{ session_id, viewer_id? }` | the state |
| `browser::field::edit` | `{ session_id, viewer_id, field, secret_edits }` | the state after them |
| `browser::field::step` | `{ session_id, viewer_id?, field?, step }` (`1` next, `-1` previous, `0` leaves the field) | the state after it |

The state is `{ session_id, rev, field, ack, refused? }`, and
`browser::on-field-event` says it whole whenever it changes, at most once in
50 ms. `field` is null, or `{ id, kind, mode, action, autofill, label,
placeholder, index, count, secret_value, selection, length, secret, multiline,
max, correct, capitalize, rect, site, by }`: what a phone needs to open the right
keyboard, with the text and the caret. `by` says whether a `person` who
watches, an `agent` or the `page` gave it the focus.

- **Edits** are `{ n, rev, from, to, text }` (a stretch replaced, in UTF-16
  units), `{ n, rev, select: [from, to] }`, `{ n, key }` (`Enter`, `Tab`,
  `Escape`) or `{ n, step }` (`1` or `-1`, once the edits before it are done:
  a keyboard's Next needs no round trip). `rev` is the state the viewer's text began from. Edits in a row
  carry the same one, and each counts in what those before it made of that
  text, so letters typed faster than the network land in order, also while the
  page puts spaces in a card number.
- **Once, and nowhere else.** `n` counts for each viewer, over the video too
  (`{ t: 'e', f: field, e: edits }`): one not above the last taken is ignored,
  so an edit can be sent again. `ack` names the last taken of each viewer that
  is there, and `refused` those that came for a field that had lost the focus:
  they land in no other. A viewer that starts again with the same `viewer_id`
  goes on from its `ack`.
- **The page has the last word.** The text is written as a keyboard writes it,
  so the page hears `beforeinput`, `input` and `change`, and a limit, a mask or
  a script of its own answers. A `number` keeps the text as it was written
  (`12.`, `1.0`) while the browser makes of it what it had, and takes a comma
  for its point.
- **A password's value never leaves its page**, only its length (`secret`),
  also once the site shows it. Nothing written is in a log or in an error. One
  the site had shown before anybody watched is known by its `autocomplete`
  (`current-password`, `new-password`) alone.
- **Traces.** With tracing on, the SDK keeps what functions take and answer,
  but no value whose name has `secret` in it: hence `secret_edits` and
  `secret_value`, whatever the field, as a person writes messages, codes and
  the numbers of cards too. What goes over the video is in no trace.
- **Frames and shadow roots** count, those of other sites too (payment forms).
  A closed shadow root is known once it had the focus.
- The script behind it runs in a world the page cannot see, and only while
  somebody watches (or asked in the last minute). A read-only tab says no
  field, and so do the engines other than Chromium.

## What a page asks

`alert`, `confirm`, `prompt` and "leave this page?" are windows of the
browser's, and so are the ones of a list, a date, a colour and files. No
picture of the page has them. So whoever watches is asked, and answers with
what their own device has for it.

| Function | Input | Output |
|---|---|---|
| `browser::ask::get` | `{ session_id }` | `{ session_id, asks }` |
| `browser::ask::answer` | `{ session_id, ask_id, secret_answer }` | `{ ok }`: false when nothing waits for it any more |
| `browser::ask::file` | `{ session_id, ask_id, secret_file }` | `{ ok }` |

`asks` holds every open question whole, the oldest first, and
`browser::on-ask-event` says it whenever it changes. Each is `{ id, kind, site,
secure?, by, rect? }` and, by its `kind`:

| `kind` | Says | `secret_answer` |
|---|---|---|
| `alert` | `message`, `often?` | `{ ok: true }` |
| `confirm` | `message`, `often?` | `{ ok }` |
| `prompt` | `message`, `secret_value`, `often?` | `{ ok: true, value }` |
| `leave` | `message?` | `{ ok: true }` leaves, `false` stays |
| `list` | `label`, `multiple`, `options: [{ i, text, group?, disabled?, selected? }]` (at most 5000) | `{ ok: true, picked: [i] }` |
| `date` | `label`, `type`, `secret_value`, `min`, `max`, `step?` | `{ ok: true, value }`, `""` clears it |
| `color` | `label`, `secret_value`, `suggestions` | `{ ok: true, value: "#1e90ff" }` |
| `file` | `label`, `accept`, `multiple`, `folder`, `capture?` | `{ ok: true }` after the files; `{ holding: true }` keeps it open ten minutes more |

`{ ok: false }` closes any of them with nothing chosen.

An answer may be a password, and files are the person's own. The SDK keeps what
functions take and answer in the engine's traces, except under a name with
`secret` in it, hence `secret_value`, `secret_answer` and `secret_file`. The
page's own words are kept, and which options of a list are selected. None of the
three functions can be observed. A date or a colour that counts as a password
([Typing from a phone](#typing-from-a-phone)) is asked about without its value.

- **Who is asked.** A question waits ten minutes for those who watch: whoever
  observes `browser::on-ask-event` (also for ten seconds after they went, a
  phone may be between two networks), or called `browser::ask::get` in the
  last minute. A viewer of the video alone does not count, as it may have no
  way to show a question.
- **How many wait** for whoever watches is `asks` in `browser::sessions::list`
  and in `browser::on-session-updated`, which is called when that number
  changes: a list of the tabs shows it without reading again. Observing that
  function doesn't count as watching: what a page asks still ends as below.
- **With nobody there** a page never stands still: after a second an `alert` is
  accepted and a `confirm`, a `prompt` or a `leave` refused, and the other four
  are left to the browser. A `leave` that `browser::navigate` or
  `browser::history` brought about is accepted: whoever called it said where to
  go. An agent that wants to answer calls `browser::ask::get` first, and has a
  minute. `browser::act`, `browser::history` and `browser::navigate` say in
  `asked` what the page asked meanwhile and what was answered: `{ kind,
  message?, answered: { ok } }`. While a person is being asked they return at
  once, with `answered: null` and the `id` of the question. In a browser window
  on somebody's screen, only what an agent brought about is answered.
- **A page that asks too much.** `often` marks the third window of a page in a
  minute. `{ ok: false, again: false }` answers this one, and the page's next
  ones at once, until the tab goes to another page. A page that is left is asked
  to end what it asks first.
- **An agent doesn't answer for the person who watches.** Its answer to a
  `confirm`, a `prompt` or a `leave` is not taken while a person watches the
  page: it is `{ ok: false, held: true, detail }`. `browser::handoff` waits
  until the person answered.
- **Files** come in pieces, one after another: `{ n, name, size, at, data }`,
  `n` counting the files, `data` at most 512 KiB in base64, 200 MB a file and
  1 GB a question. A piece can be sent again, and `at: 0` begins its file
  again. In a folder the `name` is a path (`photos/2026/a.jpg`), and one that
  leaves it is refused. A name that another file of the folder has already
  (`a?.txt` and `a*.txt` are both `a_.txt` on disk) becomes `a_ (1).txt`. The
  worker keeps each choice in a private folder under the profile's `uploads`
  (a private temporary folder for incognito and attached tabs). No tab opens
  them by address. In a browser the worker is only connected to, this holds for
  the tab's own page, not for a frame of another site inside it. The folder goes
  with the tab, or once
  sixteen newer ones came after the page got its files, as those of
  `browser::upload` do. Whoever chooses files may be away from the page for it:
  after `{ holding: true }`, and after each piece, the question stays for ten
  minutes with nobody watching, and the tab does not sleep.
- **Sites that may have no files.** Where the document that has the field, in
  whatever page it is, comes from an origin with `uploads: deny`
  ([Configuration](#configuration)), nobody is asked and the page hears that
  nothing was chosen. `browser::act` says so in `asked`, with the rule in
  `denied`. When the rule comes while files are being chosen,
  `browser::ask::file` and `browser::ask::answer` fail with it, and the question
  is over.
- A list that the page draws itself (`appearance: base-select`, or a widget of
  its own) is in the picture and is not asked about, nor is one that the page
  opens with `showPicker()`.
- **The log** has a line for each question that somebody answered: the tab, the
  `kind`, yes or no, and how many options or files. What they chose or wrote,
  and the page's own words, are not in it.

## Windows that a site opens

`window.open`, `target="_blank"` and a form that posts to a new window give a
tab of its own, listed right below the one that opened it. It is the very page
that the site opened: `window.opener`, `postMessage`, `window.close` and a
sign-in that reports back work between the two. It has the size, the phone
emulation, profile or incognito context and lifetime of the tab that opened it.
A window in a profile closed to agents is closed to them as well.
Both draw on, and neither covers the other.

- **Who watches goes there.** `browser::on-session-started` has `opener` (the
  tab whose page opened it) and `by`: `person` or `agent` for a window that
  their act opened, `page` for one that the page opened on its own.
  `browser::sessions::list` has `opener` while that tab is there. Who watches
  that tab goes to the new one when an act opened it, theirs or an agent's, and
  back when it closes; what the page opens on its own is only in the list.
- **An agent reads it in `browser::act`.** `opened` lists the windows that came
  since the last act, `{ session_id, url }`, and `detail` names the tab to go on
  in. When the site of one is slow, the act returns after three seconds and
  says so; the tab comes when the site answers.
- **None is lost without a word.** A window that can't be a tab is closed, with
  the reason in `opened[].refused` and in the log (`times` counts the ones
  closed for the same reason). That is: the 11th window that a page opens on its
  own (an act opens one, the rest are the page's), counted with those that its
  windows open; one that no tab can sleep for, with ten awake above
  `max_sessions` already; one of a site that the
  [origin rules](#configuration) forbid; and one that stands still, as below.
- **A file opens no tab.** A window that turns out to be a download closes, and
  the file is one of the tab that asked for it. One that is opened empty and
  then sent to a file stays, on `about:blank`.
- **Sleep.** The tab that opened a window does not sleep while that is awake: it
  may have something to say to it.

Limits:

- Chromium asks about local files and control pages from a window's first
  request on. That one still precedes phone emulation and the site's origin check, so a phone
  gets what the site gives a computer, at the size of a phone. A reload asks
  again as a phone. With a Chromium of a provider, and on Windows, that request
  may say `HeadlessChrome`, which some sites refuse. One to a site that the
  origin rules forbid has left too when the window is closed for it.
- What a window asks (`alert`, `confirm`, `prompt`) before it is a tab is
  answered at once, for nobody: an `alert` is accepted, the rest refused.
  `asked` of the first `browser::act` there says so. A window that asks more
  than 20 times by then is closed, and so is one that says nothing for ten
  seconds after its site answered: it stands at a question that came before the
  worker could hear of it, or is very busy.
- A window whose site answers nothing for 30 seconds is closed.
- In a browser with a window (`headless: false`), closing one there takes a
  second to be noticed.
- Lightpanda and Obscura have no such windows.

## Who has a page

Agents and the person who watches use the same pages. The person's fingers,
keys, address and Back always go to the page, and take it from nobody: the
next answer to the agent from that page has `person_acted: true`, and `detail`
says once what they did ("2 touches, and typing"), never what they wrote. While
they have the page to themselves, a look says only that, and leaves the rest for
after. Not every answer can say so: `browser::downloads::list` and
`browser::sessions::list`, for two, have no such flag, and one that is missing
doesn't mean that the person did nothing. To have a page to themselves, a person takes it:

| Function | Input | Output |
|---|---|---|
| `browser::sessions::take` | `{ session_id, viewer_id, by: "person" }` | `{ ok, holder }` |
| `browser::sessions::give_back` | `{ session_id, by: "person" }` | `{ ok, holder }` |

Only a person's screens call these. `holder`, in `browser::sessions::list` and
in `browser::on-session-updated`, says who has a page now:

| `holder` | Since | Until | An agent's act |
|---|---|---|---|
| `null` | | | Done |
| `{ kind: "agent", conversation?, since, step? }` | Its first act | 2 minutes after its last | Done |
| `{ kind: "asked", conversation?, since, request }` | `browser::handoff` asked for something | The person says that it is done, or 10 minutes after the last call that waited for it, or their last touch | Not done |
| `{ kind: "person", conversation?, since, viewer_id, request? }` | They took it | They give it back, 3 minutes after the last screen that showed the page is gone, or 10 minutes after their last touch or key | Not done |

- **What is not done.** `act`, `navigate`, `history`, `evaluate`, `execute`,
  `run`, `upload`, `download::remove`, `resize`, `zoom`, `find-in-page`,
  `styles::write`, `ask::answer`, `cookies::set` and `clear`, `clear-data`,
  `sessions::stop`, and `clear-browser-data` while any page of that profile is a
  person's. A profile with such a page cannot be removed either. They
  answer at once:
  `ok: false`, `held: true`, and in `detail` (`reason` in `browser::run`) why,
  and how to go on. One that has no `ok` fails with these words. An act that
  was under way ends, one that waited for its turn is not done any more (not
  after the person gave the page back either), and `browser::run` stops before
  its next step, with `status: "held"`.
- **What is.** An agent can look all the time: snapshots, screenshots, the
  console, the network and the lists. `detail` says that a person has the page.
  A recording is a look too (`recording::start`, `stop` and `read`): an agent may
  always have one, of a page that a person has as well.
- **To wait for it**, an agent calls `browser::handoff` without `instructions`
  or `handoff_id`. It returns once no person has the page and nobody asks them
  for anything there, with `via: "given_back"` (or how its own request went),
  where the page is now and where it `was`.
- **Once it is free** an agent hears so by its next call there. If its turn is
  over by then, its conversation gets one message (`harness::send`), and only if
  the agent asked for the page (`browser::handoff`) or an act of its own was not
  done there, and a person came. While the turn goes on it gets none: the worker
  listens for its end, for ten minutes at most, and writes nothing if the agent
  called for something on the page meanwhile, if a person or another agent has it,
  or if the tab is closed. The message for a sub-agent goes to the conversation
  that it is part of. One whose turn a person stopped gets none, nor does an
  archived one or one below it. An agent that
  names no conversation (see below) can't be written to, so it waits with
  `browser::handoff`, or a person tells it. The message names the page by the
  tab's id alone, not by its title or its address: it comes to the agent as a
  person's messages do, and a page doesn't get to write in those. Without a
  harness, or with one that refuses, the page is free all the same, and the
  worker's log has a warning.
- **It always comes back**, and with the tab when that closes. A worker that
  starts again keeps a page a person's (in `tabs.json`, but for an incognito
  tab, which is gone then) and counts its times anew.
- **A window** that a page opens while a person has it is theirs with it.
- **Thumbnails** never reopen a sleeping page or restore a minimized headless
  window. The small screencast resumes when the window does.

**Who calls.** A call that carries a conversation (`__harness_session` in its
metadata, or `iii.session.id` in its baggage, as every call from a turn of the
harness does) is that conversation's agent. The worker's own screens say
`by: "person"` in their calls, which any function here takes (and
`browser::sessions::take` and `give_back` ask for), and what comes over the
video is a person's. Anybody else is an agent: of the tab's
conversation, which `browser::sessions::start` and `attach` take in
`conversation_id` (an agent in a shell passes `$III_SESSION_ID`). A row has it,
with the name of that conversation in `conversation`. All of this decides who
goes first, what the screen says, and which conversation hears that a page is
free. It grants no permission. A profile closed to agents stays closed to them
even when a caller says it is a person.

## What agents do

For the person who watches, the worker says in a few words what an agent does
in a tab. Nobody passes them: they are made from the act itself.
`browser::steps::read { session_id }` has the last 50, the newest first,
`browser::on-step` tells each as it begins and as it ends, and `holder` in
`browser::sessions::list` has the newest one of the agent that has the page, in
`step` (`browser::on-session-updated` has none):

```json
{ "id": 1798642675605, "rev": 1798642675606, "kind": "write",
  "text": "Writing in “Postcode”", "began": 1798642675605, "ended": null, "ok": null }
```

| The agent | While | After |
|---|---|---|
| Clicks, writes, chooses, uploads | Pressing “Place order”, Writing in “Postcode”, Choosing in “Delivery day”, Adding a file to “Photo” | Pressed, Wrote in, Chose in, Added a file to |
| Points, drags | Pointing at “About us”, Dragging on the page | Pointed at, Dragged on |
| Goes to an address, or in the history | Opening shop.example/checkout, Going back, Going forward, Loading the page again | Opened, Went back, Went forward, Loaded |
| Scrolls, presses a key | Scrolling, Pressing Enter | Scrolled, Pressed Enter |
| Takes a snapshot or a screenshot, or reads the page, its console or its network | Looking at the page | Looked at the page |
| Runs a script | Running a script on the page | Ran a script on the page |
| Calls `browser::run` | Each of its acts, and Waiting for the page | Waited for the page |
| Fails at one | | Couldn't press “Place order” |

- **Never there:** what was typed, chosen or uploaded, the query of an address and
  a password in it, a script, and the goal of a `run`. A key is there by its name,
  and a letter is writing.
- **A name** is what a screen reader says, on one line and of 40 characters at
  most. It is the page's own text. An element without one is "a button" or "a
  field". An option, a radio button and an editor that has only its own text for
  a name are told without it: that is what somebody chose or wrote. So is a link
  or a button in an editor, and all that has a field in its label, as the
  checkbox of "Other: ____": what is typed there would be in its name. The same
  goes for a label that is itself in an editor, out of sight or not, and for a
  button that opens a list and shows what was chosen in it. A single letter or
  digit is no name either: on a keypad of the page's own it is part of a PIN.
- **When:** a name that the worker doesn't have from a snapshot or from
  `browser::elements` is asked for once the act is done. The answer to the act
  waits for it, for a few milliseconds and 150 at most, or 400 where it waits for
  the page to settle. A name that takes longer is not told.
- **In a row**, writes are one step ("Wrote in “Email” and “Full name”", then
  "Wrote in 5 fields"), and so are scrolls and looks. It keeps its `id`, so
  whoever shows it changes the line that is there. After 50 fields the next write
  is a step of its own.
- **To follow them**, observe first, wait until the observer is active (`await
  steps.ready()`), then read: a step that begins in between is in neither
  otherwise. Go by `rev`: it rises with each change of a step, and events may
  overtake one another on their way. Of two with one `id` the higher `rev` is so,
  whether an event brought it or `browser::steps::read`. That holds for a step that has ended too: a lower one is
  late, and a higher one goes on with it (`ended` is null again) or has a better
  name for it. An `id` that isn't there yet is a step of its own, and it goes
  where its `id` puts it: they rise from step to step.
- A profile closed to agents keeps its steps for the person's screens alone.
  Clearing the profile or closing the tab removes its steps. Sleep keeps them.
- A person's own acts are no steps, nor is an act that was not done because a
  person has the page. A worker that starts again begins with none: only a
  recording keeps its own ([Recording a tab](#recording-a-tab), `moments`).

## What went wrong on a page

A person who looks at a page wants to know why it is broken, without reading a
console. `browser::wrong::read` has one row for each thing that went wrong on
the page a tab shows, the latest first and 50 at most, and how many there are
is `wrong` in the tab's row of `browser::sessions::list` and in
`browser::on-session-updated`. The worker groups and counts, and makes no
sentences: that is for the screen. Both functions are internal; an agent has
`browser::network::read` and `browser::console::read`.

```json
{ "id": 1798642057693, "kind": "answered", "method": "GET", "host": "shop.example", "path": "/api/orders", "of": "data", "status": 500, "times": 2, "first": 1798642057684, "last": 1798642058292, "took_ms": 1200 }
```

| `kind` | What happened | It has |
|---|---|---|
| `answered` | A server answered with a 4xx or a 5xx | `method`, `host`, `path`, `of`, `status`, `took_ms` |
| `unreachable` | A request got no answer that the page may use. One row for a host and an `error`, whatever was asked for | The same (`status` only when the answer broke off), and `error`, Chromium's word: `ERR_NAME_NOT_RESOLVED`, `ERR_CONNECTION_REFUSED`, or `ERR_BLOCKED_BY_RESPONSE…` and `ERR_BLOCKED_BY_ORB` where the other site keeps its answer from this page |
| `threw` | A script threw, or a promise failed, and nothing caught it | `host`, `path`, `line` (from 1), `secret_text` |
| `logged` | The page called `console.error`, or Chromium wrote an error of its own there: what CORS or the page's own rules stopped has such a line, and is no `unreachable` | The same |

`of` is what the request was for: `page` (the page itself), `frame`, `picture`,
`style`, `script`, `font`, `media`, `data` or `other`. `first` and `last` are the
browser's own times, and an attached one on another machine has that machine's
clock; when it doesn't say when, they are the worker's. What isn't known is
absent.

- **Of the page shown.** A new document begins the list again, with its own
  failed request in it; a step inside a single-page app doesn't. So does a tab
  that comes back from sleep, which opens its page anew: while it sleeps `wrong`
  is 0 and the list empty. A page that Chromium kept and brings back (**Back**) has the rows
  it had.
- **Left out**: what the page cancelled, what a rule of the operator's blocked,
  a missing `favicon.ico`, the icon this worker asks for, the console line in
  which Chromium repeats a failed request, a promise that is caught late, and
  extensions. A frame of another site has a process of its own and isn't heard,
  as in `browser::network::read`; one of the page's own site is, from whatever
  port or host of it.
- **In full**: `browser::wrong::detail { session_id, id }` gives the last time
  of a row: `secret_url`, the request with its query, and `secret_answer`, the
  first 2,000 characters of what the server answered, when that is text; or
  `secret_stack`, the error with its stack. `cut` says that there was more. The
  answer is asked of Chromium at that moment and for a failed request alone.
  `kept` is false once it is gone, or the tab shows another page.
- **What a page writes may hold a person's data.** All of this is in memory
  alone. The first line of an error (200 characters, with nothing in it that
  turns the text around it), an address with its query, an answer and a stack go
  out under names with `secret`, which the SDK leaves out of the engine's traces;
  none is in the log, and neither function can be observed.
- A tab asleep stays asleep, whoever asks, and reading keeps no tab awake.

## Element picking

`browser::pick::start` puts the page in DevTools inspect mode (native hover
highlight); the human's click resolves to tag, attributes, outer HTML, text,
bounds, and recent console errors, emitted as a call of `browser::on-picked`. The pick,
hint, screencast, stream, and frame functions are internal: console-UI plumbing, not
agent surface, and they stay out of agent tool lists.
