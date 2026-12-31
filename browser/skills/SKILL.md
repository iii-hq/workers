---
name: browser
description: >-
  Interactive Chromium sessions for reading and driving real web pages: open a
  URL, read the page as text, click and type, and read the page's own console
  and network history. Also scrapes: HTTP and browser fetching, screenshots,
  persistent sessions, crawling, and CSS/XPath/regex parsing of HTML you
  already have. Reach for it when a task involves a running web app,
  especially "why is this page broken", or when pulling data off the web.
---

# browser

The browser worker does two things. It runs real Chromium sessions on the bus
(`browser::*`), and it parses HTML natively without a browser
(`browser::*` — CSS/XPath/regex queries, element search,
HTML→Markdown, over any HTML string you already have).

Start a session,
navigate, and the page becomes data: `browser::snapshot` returns an
accessibility outline whose `[ref=eN]` handles feed straight into
`browser::act`, and everything the page logs (console calls, uncaught
exceptions, failed requests) is captured into per-session ring buffers you can
query. This is the difference from one-shot fetching: the session stays alive,
so you can act, observe the result, and read what the page said about it.

Sessions are headless by default and cost a Chromium process each; the
configured session cap is small. Stop sessions when a task is done. Refs die
on navigation; re-snapshot before acting after any page change.

## When to Use

- A web app misbehaves and you need the page's own evidence: read console
  errors and failed requests with `browser::console::read` /
  `browser::network::read` instead of guessing from source.
- Verifying frontend work end to end: navigate to the dev server, act on the
  UI, snapshot the result.
- Multi-step flows on a real page: forms, logins, anything that needs state
  to persist between steps.
- Reading a page that only renders with JavaScript, when you also need to
  interact with it afterwards.
- Live style experiments: `browser::styles::read` and
  `browser::styles::write` inspect and change an element's CSS in the running
  page without touching source files.

## Boundaries

- Tabs open in the default browser profile. Pass `profile` to
  `browser::sessions::start` only when you were asked for one, by a name from
  `browser::profiles::list`: it is another set of sign-ins. Profiles a person
  keeps from agents are not listed, and their tabs refuse you; don't look for a
  way around that, ask.
- Do not start a browser session just to read a page once. One-shot fetching
  is `browser::fetch` (no browser) or `browser::dynamic-fetch`
  (Chromium, when the page needs JS); `browser::auto-fetch` chooses between
  the two for one url. Sessions are for flows that need state between steps.
- Parsing HTML you already have needs neither a session nor a fetch: use the
  `browser::*` parse function below. Starting Chromium to run a
  CSS selector over a string you are already holding is pure waste.
- `solve_cloudflare` is available on `browser::stealthy-fetch` and stealthy
  Scrapling sessions. Use `browser::handoff` for challenges in an interactive
  session or when automated solving does not clear the page.
- Attach mode reaches the user's real browser profile with its logged-in
  sessions. It is disabled unless `allow_attach` is set, and adoption is
  exclusive (one session per tab) so two sessions never fight over a tab.
  Reach for a launched session when you do not specifically need the user's
  existing logins.
- `browser::styles::write` edits are visual experiments only: they die on the
  next navigation and never touch source files. Use them to find the right
  value, then edit the codebase.
- `browser::pick::*`, `browser::screencast::*`, and `browser::frame` are console-UI plumbing, not agent surface.
  So are `browser::sessions::take` and `give_back`, which only a person's screen calls.
- Navigation is limited to the configured URL schemes (http/https by
  default).

## Functions

- `browser::sessions::start` — open a browser tab; returns the session_id
  every other function needs. Tabs share one browser profile (cookies,
  logins) and stay open until stopped: an unused tab sleeps after a while
  and wakes on the next call, so keep using the same session_id instead of
  opening new ones. `read_only: true` opens an inspection-only tab. `ttl_ms`
  gives the tab a lifetime. `incognito: true` opens a PRIVATE tab: its own
  browser context, no shared logins, nothing saved to disk, no history, and
  inactivity closes it for good — use it when a login must not be kept.
  Add `proxy` (`socks5://host:port` etc.) to send only that private tab's
  traffic through a proxy the operator listed in `allowed_proxies`. From a
  shell, pass `conversation_id=$III_SESSION_ID`: the person who watches then
  sees whose page it is, and that conversation hears once they are done with a
  page you wait for.
- `browser::sessions::list` — every tab, live or asleep (`active`), with its
  current URL, whether it is incognito, and who has its page now (`holder`).
- `browser::sessions::stop` — close a tab for good; idempotent. An attached
  session closes only a tab it opened and releases an adopted user tab
  untouched.
- `browser::sessions::attach` — attach a session to an already-running browser
  over CDP (start Chrome with `--remote-debugging-port`): open a fresh tab
  the session owns, or adopt an existing logged-in tab by URL substring.
  Off unless `allow_attach` is set in config.
- `browser::tabs::list` — open tabs of a running browser at a CDP endpoint,
  with which are already adopted; read-only.
- `browser::doctor` — read-only environment report: which Chromium would
  launch, its version, capacity, whether attach and recording are available,
  and anything degraded with how to enable it.
- `browser::chromium::status` — read-only: whether a Chromium is found, its
  path, version and source, and whether a download is available here.
- `browser::chromium::install` — download Chromium (~200 MB) when the
  machine has none; returns a `job_id` at once, progress as calls of
  `browser::on-chromium-install-progress`. A session error starting with
  `chromium_missing:` means exactly this: tell the user, and offer the ADE's
  Set up the harness → Browser step or this call (it needs their approval).
- `browser::obscura::install` — download the pinned Obscura (~70 MB, digest
  checked) for `engine: obscura`; waits until done. The worker also does
  this by itself on the first Obscura launch with no binary found.
- `browser::recording::start` / `browser::recording::stop` — record a tab in
  real time. Leave `path` out unless the file has to be somewhere: the worker
  keeps the video and the person decides about it. When `stop` fails, tell
  the person what its error says was kept.
- `browser::recording::keep` — put a recording in Storage, at once when it has
  to stay: the worker deletes its own by age and by total size (a week and
  2 GB unless configured). Show the person the `uri` it returns, which opens
  in the iii apps.
- `browser::recording::list` (all, or one tab's by `session_id`) / `get` /
  `read` / `delete` (by `recording_id`) — the recordings the worker still has;
  delete one only when the person wants it gone.
- `browser::navigate` — go to a URL and wait for the load. Like a browser, a
  network failure or an empty HTTP error response leaves Chromium's error
  page in the tab: the call returns `ok: false` with `error` set instead of
  failing, and the tab stays usable.
- `browser::snapshot` — the page as an accessibility outline with `[ref=eN]`
  handles; the default way to read a page. `diff: true` returns only what
  changed since the previous snapshot.
- `browser::elements` — the visible, enabled controls in the viewport as a
  flat table (`n` ref, role, label, current value, checked/expanded state,
  which `act` operations apply, `<select>` options) plus the visible text,
  in one read. The cheap way to drive a form and to read what an action
  changed.
- `browser::act` — click, hover, type, select a native `<select>` option,
  press, or scroll (`delta_y` down, `delta_x` sideways), addressed by ref or
  viewport coordinates. A ref is
  scrolled into view, and a click/type/select on a disabled, hidden or
  covered element is refused (the error names what covers it) instead of
  landing on the overlay. Typing into an input or textarea by ref replaces
  its value.
- `browser::run` — reach a goal on the current page in one call: the judge
  worker picks each step (click, type, select, scroll, wait) from the element
  table and the worker executes it, until done, blocked, a field needs text
  you did not pass in `inputs` (`needs_text`), no progress, or the budget
  runs out. Returns the steps and the final page table. Without a judge
  worker it returns `judge_unavailable` plus the table, and changes nothing.
- `browser::screenshot` — viewable JPEG of the viewport, for when layout or
  rendering matters.
- `browser::render-pdf-page` — one page of a PDF you hold as base64 bytes,
  drawn without a session or file URL. The context blocks direct HTTP(S).
  `page` starts at 1. Past the end you get the last page again. A viewer
  load failure returns an error.
- `browser::render-html` — a picture of an HTML document you hold as text, at
  the width, height and scale you ask for, without a session. Its scripts run
  but nothing loads from the network: put pictures and fonts in it as `data:`,
  and styles in `<style>`.
  `measure` runs your script beside the page and returns what it found, and
  `errors` lists what the page's scripts threw and the addresses it was
  refused. Read it before you trust the picture.
- `browser::evaluate` — run a JavaScript expression in the page and get the
  completion value.
- `browser::execute` — run a multi-step async script in the page: top-level
  await and return, `log(...)`, `sleep(ms)`, `waitFor(selector)`, and a
  `state` object persisted across execute calls for the session. One call
  replaces a chain of act/evaluate round-trips.
- `browser::handoff` — wait for a person. With `instructions` it asks them for
  a human-only step (CAPTCHA, 2FA, payment, sign-in) beside the live view, with
  one button (`confirm_label`, by default `Continue`). Without, it waits until a
  page that a person took for themselves is yours again. It returns
  `via: "timeout"` after 25 s and the request stays on their screen: call again
  with its `handoff_id`, or say in the chat what you wait for and end your turn:
  your conversation gets a message once they are done, if the call or its tab
  names it.
  Verify the expected page state after it returns.
- `browser::handoff::confirm` — say that what was asked for is done (by
  handoff_id, or the oldest request of a session_id), only when the person told
  you so in the chat.
- `browser::console::read` — captured console entries; filter with
  pattern/level and page with since_seq.
- `browser::network::read` — captured requests; failed_only=true is the fast
  path for what broke.
- `browser::history` — back, forward, or reload; the tab's history survives
  it sleeping and the worker restarting.
- `browser::clear-data` — clear the cookies, storage and cache of the site the
  tab is on; other sites stay signed in, except on Obscura, where every
  site's cookies go. `browser::clear-browser-data` wipes a whole profile, the
  default one unless `profile` names another (its tabs signed out). Making,
  renaming or removing a profile is for a person.
- `browser::profiles::list` — the browser profiles you may open a tab in.
- `browser::dom::read` — DOM tag outline with refs, for structure the
  accessibility tree hides.
- `browser::styles::read` / `browser::styles::write` — computed styles and
  live inline CSS edits on one element.

### Fetching, sessions and crawl

These reach the network, so they need approval. All return one envelope —
`{status, url, headers, cookies, encoding}` — and can extract or render inline
via `selectors` / `format: markdown|text` / `include_html` /
`include_metadata` / `include_links` (session-fetch: on each call), so you
rarely need a second call to parse what you fetched. Each takes a single `url`;
all but `browser::auto-fetch` also take a bulk `urls` list.

- `browser::fetch` — plain HTTP, no browser. The default choice: fastest,
  cheapest. Safe mode uses bounded native HTTP; certified compat mode uses the
  frozen curl-impersonate wire behavior. With `format`, a PDF, Office, EPUB or
  RTF URL comes back as markdown through `document::to-markdown` (needs the
  document worker; cut at 64 KiB).
- `browser::dynamic-fetch` — real Chromium over CDP, for pages that
  need JavaScript. Supports `wait_selector` (+ `wait_selector_state`),
  `network_idle`, and a plain `wait`.
- `browser::auto-fetch` — one `url`: HTTP first, Chromium only for a
  JavaScript shell or a refused page (403, 503, Cloudflare challenge). `tier`
  says which one the result came from; `warnings` says why the HTTP page was
  kept after Chromium was tried. Takes only `url` and the output options.
- `browser::stealthy-fetch` — same, plus masking of the automation
  tells a page can read. Escalate here only when `dynamic-fetch` is detected.
- `browser::screenshot-url` — page as image tiles (≤1024px wide, ≤6
  tiles); says so in the caption when a page is taller than the budget.
- `browser::session-open` / `session-fetch` / `session-close` /
  `session-list` — keep cookies and browser state across fetches.
  HTTP, dynamic and stealthy types are private FIFO sessions with UUID4 hex
  ids; they never appear in `browser::sessions::list` and reject interactive
  ids (`session-close` on a tab id fails: tabs close with
  `browser::sessions::stop`). Close sessions when done.
- `browser::crawl` — breadth-first from `start_urls`, same-domain by
  default, capped by `max_pages` (20) and `max_depth` (2).
  `include_subdomains: false` drops subdomains of the seed and of
  `allowed_domains` (`www.` ignored); `same_domain: false` follows any host.
  `include_paths`/`exclude_paths` are regexes on the link path (unanchored,
  exclude wins);
  `include_paths: ["^/docs(/|$)"]` keeps a crawl under /docs. The response
  holds only a ≤10-item sample; page through every item with
  `browser::crawl::items { crawl_id: <crawl.id>, after?, limit? }` (retained
  in memory for 1 h, last 32 crawls). For items live while it runs, observe
  `browser::on-crawl-item` with args `{ crawl_id }`, wait until the observer
  is active, then call `browser::crawl { crawl_id }`. The crawl waits for
  each observer to answer (5 s each), so a slow consumer slows it; missed
  events (`seq` gaps, `dropped_events`) are read back with
  `browser::crawl::items`.
  `stream_name` is deprecated and ignored (a `warnings` entry says so).
  It obeys each site's robots.txt (`User-agent: *`, `Crawl-delay`), redirect
  targets included: skipped URLs come back in `robots_skipped`, and an
  unreachable robots.txt skips its whole origin. Pass `ignore_robots: true`
  only when the user asks for it.
- `browser::map` — a site's URLs without fetching each page: the start
  page's links, then robots.txt `Sitemap:` lines and `/sitemap.xml` (index
  files followed; `.xml.gz` read, in compat mode only when sent with
  `Content-Encoding: gzip`), start site only. One `url`, plus
  `search?`, `limit?` (1000, max 5000) and `include_subdomains?` (true).
  Returns `{urls, sitemaps, stopped}`; to fetch the pages, pass `urls` to
  `browser::crawl` as `start_urls` with `max_pages` set to their number.

Safe mode refuses private, loopback and cloud-metadata addresses on every one
of these connections (including redirects and crawl hops). To scrape a local
dev server the operator must set `browser.scrapling.allow_loopback` in worker
config. Compat mode reproduces the Python wrapper's unrestricted network
behavior and is for trusted calls.

### HTML parsing — no session, no browser, no network

These take an `html` string and never touch Chromium. Use them on HTML from
any source (a fetch body, a file, a page you already read).

- `browser::extract` — declarative selector list in one call:
  each entry names a `css`/`xpath`/`regex` plus optional `attr`/`html`/`all`,
  and the response is a `{name: value}` map. The right default when pulling
  several fields off one document.
- `browser::css` / `browser::xpath` — one query;
  `first: true` returns a scalar, otherwise an array. `attr` pulls an
  attribute instead of text.
- `browser::regex` — regex over the document's visible text.
- `browser::find` — element search by tag/attribute filters
  (+ optional text regex), BeautifulSoup-style.
- `browser::find-by-text` / `browser::find-by-regex` —
  find elements by their visible text. Responses carry generated css/xpath
  selectors for each hit, so you can feed one straight back into a query.
- `browser::find-similar` — give one example element, get its
  structural siblings. The fast path for "extract every card/row on this
  page" without hand-writing a selector.
- `browser::describe` — inspect the first match: attributes,
  class list, generated selectors, parent/child/sibling counts.
- `browser::to-markdown` — HTML → compact Markdown (or text), with
  an optional CSS scope and a main-content cleaner. Use it to shrink a page
  before putting it in context.

`adaptive: true` persists element identities in the configured SQLite file.
Parse calls are auto-allowed, so do not assume parsing is side-effect-free
when adaptive tracking is enabled. Safe mode enforces the configured database
quota; compat mode preserves the Python wrapper's unbounded behavior.

### Safe and compat modes

`browser.scrapling.security_mode` defaults to `safe`. Safe mode keeps SSRF,
TLS, proxy, response-size, timeout, and adaptive-database policy checks; an
option the safe backend cannot enforce is refused with an actionable error.
Compat is eligible only on certified Linux x86_64/aarch64 builds containing
the frozen curl-impersonate and Chromium artifacts. Other targets reject it,
and a Tier-1 build missing an artifact reports a capability error instead of
silently using the safe transport.

Every id is `browser::<leaf>`. `browser::screenshot-url` screenshots a url,
while `browser::screenshot` is the interactive-session function.

## Workflow: inspect before acting

1. Read first; act on refs from the latest read, never from memory of an
   earlier one. For forms and controls, `browser::elements` is the cheap
   read; `browser::snapshot` shows the whole structure. Refs die on
   navigation, so a stale ref fails with an error instead of clicking the
   wrong element.
2. After an action that changes the page, re-read with `browser::elements`
   (or `browser::snapshot { diff: true }`, which returns only added and
   removed lines). Set a native `<select>` with `act` `select`, not a
   script.
3. Use `browser::execute` when a step needs waiting or several dependent
   reads and writes; use `browser::act` for single trusted input events
   (in-page script clicks are not trusted events).
4. Pure inspection tasks (audits, scraping a logged-in page you must not
   touch) belong in a `read_only: true` session.
5. When a flow hits a step only a human can do (CAPTCHA, 2FA, payment
   confirmation), call `browser::handoff` with `instructions` and wait, rather
   than trying to automate it. After it returns confirmed, re-read the page and verify the
   step actually landed — a human clicking Continue is not proof the step
   succeeded.

6. When an answer has `held: true`, a person has that page, or came while the
   call waited: nothing was done, and `detail` says how to go on. A
   `browser::run` stopped there: `steps` has what it did before, and `reason`
   how to go on. Don't try another way in. When an answer has
   `person_acted: true`, they used the page too: read it anew before you act on
   an old ref.

## Workflow: drive a goal with browser::run

A multi-step form or flow is one call instead of an act/read round trip per
click:

1. `browser::run { session_id, goal, inputs }`: state the end state in
   `goal` ("logged in: the dashboard shows"), not the clicks, and give every
   value to type in `inputs` (`email`, `password` or the field labels work).
   Values go to the page only; the judge sees the keys. The run waits for
   the requests each click starts, so the page it returns is the outcome.
2. `done`: the judge chose it and a separate "is the goal complete on this
   page?" check agreed (fields filled but not saved do not pass). Still check
   `page` (the final table) against the goal before you report success; the
   judge's done is not proof (a login can end on "invalid password"). `page.busy` means it was still loading. `needs_text`: type the named field with
   `browser::act` or rerun with that input. `blocked`/`stalled`/`max_steps`:
   read `steps` (each has `error` when an action was refused) and continue
   by hand.
3. `judge_unavailable`: no judge worker is deployed (or it is failing and
   paused for 30 s). Drive the same flow with `browser::elements` +
   `browser::act`; `page` already holds the table.

Do not use `run` for destructive actions; they need the two-phase approval
below.

## Workflow: destructive UI actions

For destructive page actions (deleting records, cancelling subscriptions)
use two phases, never one script:

1. Discovery: read candidates and return their exact stable text or ids for
   the user to approve. Do not act in this call.
2. Action: operate only on the approved identifiers, read any confirmation
   dialog text, and abort unless it matches the approved action.

## Keeping context small

Browser outputs are large and land in the transcript, so a few careless reads
fill the context window and force a compaction. Read economically:

- Prefer `browser::snapshot` (a compact text outline) over
  `browser::screenshot` (a whole image) for reading a page; take a screenshot
  only when layout or rendering is the actual question.
- Filter every read instead of dumping: `browser::console::read` takes
  `pattern`/`level`, `browser::network::read` takes `failed_only`, and both
  page with `since_seq` so a follow-up read returns only what is new.
- On a big page, read a subtree: pass a `ref` to `browser::dom::read` rather
  than snapshotting the whole document repeatedly.
- Reuse one session across steps and `browser::sessions::stop` it when done;
  do not re-snapshot after every action, only after the page actually
  changed.

## Reacting to events

Observe the worker's event functions when something should react to browser
activity as it happens instead of polling the read functions. Each returns
the event it is called with: `browser::on-session-started`,
`browser::on-session-stopped`, `browser::on-session-updated`,
`browser::on-step` (what an agent does in a tab, in words for the person who
watches), `browser::on-navigated`, `browser::on-console-event` (one captured
entry per call; high volume), `browser::on-network-event`,
`browser::on-handoff-requested` (an agent
asked a human for a step; the console surfaces it beside the live viewport),
`browser::on-handoff-resolved`, `browser::on-download-changed` and
`browser::on-recording-changed`. These take no args: narrow to one tab with a
filter on `input.session_id`, or leave filters out to hear every tab.
What a person picks in the page (`browser::on-picked`) is not among them: it
reaches you when they send it, with a ref that `browser::act` accepts directly.
Two functions are not tied to a tab. `browser::on-crawl-item` is called once
per crawled page of a `browser::crawl` and once when it ends, with args
`{ crawl_id? }`: with a `crawl_id` the observer receives that crawl, without
one every crawl. `browser::on-chromium-install-progress` reports a
`browser::chromium::install` job and takes no args: filter on `input.job_id`
or `input.phase`.

If you just ran `browser::navigate` yourself, its return value already tells
you the outcome; observe when you need to follow sessions you do not drive.

### How to observe

As an agent, call `harness::observe`. Without a `target`, each event notifies
this session:

```json
{
  "function_id": "browser::on-console-event",
  "filters": { "input.session_id": { "$eq": "b1" } },
  "label": "errors on the checkout tab",
  "once": false,
  "lifecycle": { "expires_in_ms": 3600000 }
}
```

`harness::unobserve { id }` removes it again.

From worker code, register the handler and observe with it as the target:

```typescript
iii.registerFunction('mywatcher::on-console', handler)
iii.observe(
  {
    function_id: 'browser::on-console-event',
    filters: { 'input.session_id': { $eq: 'b1' } },
    capture: ['output'],
  },
  'mywatcher::on-console',
)
```

`capture: ['output']` hands the handler the `Observed` envelope with the event at `output`. Filters always take
an explicit operator (`$eq`, `$in`). `browser::on-console-event` fires per
entry, so filter by session and treat `browser::console::read` as the
durable record. For event shapes, read the function's `response_format`
(`engine::functions::info`).
