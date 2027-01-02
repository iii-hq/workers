# web

Outbound HTTP(S) client on the [iii engine](https://github.com/iii-hq/iii)
bus. `web::fetch` performs a network request and
returns a parsed `{ ok, status, headers, body }` envelope with enforced
size/timeout caps and server-side SSRF protection. It is the network
counterpart to the `shell` worker: use `web::fetch` instead of
`shell::exec` with `curl`/`wget` for any HTTP request. `web::page::watch`
looks at a website again and again and tells a chat when it changed.

By default, `web` fetches pages itself. Setting [`page_reader`](#page-readers)
lets another worker answer eligible requests. Web's connection checks apply
to requests Web makes itself.

While connected (and unless turned off) it also injects a usage section into
the agent system prompt: `web::inject-guidance` observes the harness hook
point `harness::hook::on-pre-generate` with args
`{ on_error: "fail_open", inject_prompt }`, and the harness appends
`inject_prompt` to the system prompt. `inject_guidance` in the `web`
configuration entry is ON by default; turning it off (the Console's global
Settings modal, or `configuration::set`) disposes the observer with no
restart, and the harness's `# Granted functions` catalog still advertises
`web::fetch`. The guidance is presence-gated: no web worker, no prompt text.
The worker observes once at startup; while the harness is not running the
observer stays `pending`, and it becomes active when the harness registers
`harness::hook::on-pre-generate`.

```rust
iii.observe(
    Source::function("harness::hook::on-pre-generate")
        .args(json!({ "on_error": "fail_open", "inject_prompt": WEB_GUIDANCE })),
    "web::inject-guidance",
);
```

## Table of contents

1. [Install](#install)
2. [Configuration](#configuration)
3. [The `web::fetch` function](#the-webfetch-function)
4. [Reading the result](#reading-the-result)
5. [Page-reading mode](#page-reading-mode)
6. [Page readers](#page-readers)
7. [Watching a website](#watching-a-website)
8. [SSRF guard](#ssrf-guard)
9. [Local development & testing](#local-development--testing)

---

## Install

```bash
iii call compose::add worker=web
```

`iii call compose::add` resolves the worker and its dependencies, writes
exact declarations to `worker-compose.yaml`, and reconciles the Compose project.

---

## Configuration

The worker reads its operational ceilings from the `configuration` worker
under the `web` key. It registers a schema + seed on boot, fetches the
authoritative value, and hot-reloads on change (it observes
`configuration::on-updated` for its entry). All keys are optional and fall
back to the defaults below.

```yaml
web:
  default_timeout_ms: 30000      # per-request timeout when caller omits timeout_ms
  max_timeout_ms: 120000         # ceiling; caller timeout_ms is clamped DOWN to this
  default_response_bytes: 262144 # default body cap in page-reading mode (256 KiB)
  max_response_bytes: 5242880    # absolute body ceiling (5 MiB); caller max_bytes clamped to this
  max_transform_bytes: 1048576   # HTML→markdown/text runs only on bodies ≤ this (1 MiB)
  max_redirects: 5               # hops before too_many_redirects
  user_agent: 'iii-harness/0.1 (+web::fetch)'
  allow_loopback: true           # set false in prod so 127.0.0.0/8, ::1, localhost are blocked
  page_reader: null              # a worker that reads pages; see "Page readers"
  page_reader_allow_query: false # keep URLs with query strings in Web
```

A copy of these defaults lives in [`config.yaml.example`](./config.yaml.example).

---

## The `web::fetch` function

Minimal call — a URL is the only required field; everything else has a
default:

```jsonc
// agent_call { function: "web::fetch", payload: { "url": "https://api.github.com/zen" } }
// → { "ok": true, "status": 200, "body": "Design for failure.", ... }
```

### Request fields

| Field | Default | Notes |
|---|---|---|
| `url` *(required)* | — | absolute `http(s)://` |
| `method` | `GET` | case-insensitive; GET HEAD POST PUT PATCH DELETE OPTIONS |
| `headers` | `{}` | object; keys as written |
| `json` | — | structured payload; auto-stringified + sets `content-type: application/json`. **Wins over `body`.** |
| `body` | — | raw string body; ignored on GET/HEAD |
| `response_format` | `"text"` | `"text"` \| `"base64"` (binary) \| `"json"` (also parses into `json`) |
| `format` | — | page-reading mode: `"markdown"` \| `"text"` \| `"html"` (see below) |
| `content_filter` | — | `{ type: "pruning"\|"bm25", query?, threshold?, threshold_type?, min_word_threshold? }`. Page mode only. When set, `body` holds the **filtered** content (pruning default threshold 0.48; bm25 default 1.0; `query` falls back to page metadata). |
| `target_elements` | — | CSS selectors (tl subset: tag/`.class`/`#id`); restrict rendered content to these regions |
| `excluded_tags` | — | tag/selectors to drop before rendering (e.g. `nav`, `footer`) |
| `include_links` | `false` | adds `links: { internal, external }` (absolute URLs, classified by host) |
| `include_media` | `false` | adds `media: { images, videos, audios }` (absolute URLs) |
| `timeout_ms` | `default_timeout_ms` | clamped DOWN to `max_timeout_ms` |
| `max_bytes` | `max_response_bytes` (`default_response_bytes` in `format` mode) | over-cap body is truncated, not errored; with `offset`, the size of the window instead |
| `follow_redirects` | `true` | each hop re-checked against the SSRF blocklist |
| `fresh` | — | Ignored without `format`. In page-reading mode a boolean: `true`, on a first window (no `offset`, or 0), asks a configured `page_reader` to read the link again rather than answer from what it kept. Without a reader it changes nothing |
| `offset` | — | Ignored without `format`. In page-reading mode, start at this UTF-8 byte offset. The answer holds up to `max_bytes` from there, and at least one whole character (the page itself is read up to the ceiling) and `next_offset` while the text goes on; pass it as `offset` to read on. HTML that is converted (`markdown`, `text`, the content options) is downloaded and converted up to `web.max_transform_bytes`, an image is cut at `max_bytes` as without `offset`, a base64 body is not windowed, and `links` and `media` come with the window at `offset` 0 only. |

### Response

**Success** (`ok: true`) — returned for *any* completed response, 2xx through 5xx:

```jsonc
{
  "ok": true,
  "status": 200,
  "status_text": "OK",
  "headers": { "content-type": "application/json", ... },  // keys LOWER-CASED
  "body": "<utf8 text | base64 when response_format=base64>",
  "json": { ... },            // only when response_format="json" and parse succeeded
  "parse_error": "…",         // only when response_format="json" and JSON.parse failed
  "response_format": "json",
  "bytes_truncated": false,   // true when body hit max_bytes (NOT an error)
  "redirect_chain": ["https://…/a"],  // omitted when no redirects
  "next_offset": 262144,      // with `offset` only: where the text goes on; null at its end (a page reader's answer omits it there, and where web cut its body; a viewable image has none)
  "page_reader": true,        // only when a page reader answered: offsets count in its text
  "reader": { "kind": "pdf", "complete": true, "warnings": [] },  // a page reader's account of its read, when it gives one: kind, site, author, published, duration_seconds, complete, paywalled, warnings
  "reader_error": { "error": "refused", "message": "…" },  // instead of the reader's answer: why it failed, beside web's own fetch
  "final_url": "https://…/b",        // with redirect_chain: the URL the response came from
  "content_type": "text/html",  // page-reading mode only
  "transformed": "markdown",    // only when the body was converted: web's HTML transform, or a page reader's
  "links": { "internal": [{ "href": "…", "text": "…" }], "external": [ … ] },  // include_links
  "media": { "images": [{ "src": "…", "alt": "…" }], "videos": [ … ], "audios": [ … ] },  // include_media
}
```

**Failure** (`ok: false`) — the fetch never produced a response (no `status`):

```jsonc
{ "ok": false, "error": "blocked_host", "message": "…" }
```

| `error` | Cause | Fix |
|---|---|---|
| `invalid_payload` | Payload failed schema (bad `method`, wrong types) | Correct the named fields |
| `invalid_url` | `url` isn't a parseable absolute `http(s)://` URL | Pass a full absolute URL incl. scheme |
| `blocked_host` | Target resolves to a private / link-local / cloud-metadata IP | Don't target internal/metadata hosts; for dev loopback set `allow_loopback` |
| `timeout` | Slower than `timeout_ms`; with `offset` past 0, a page reader that ran out of its share of it | Raise `timeout_ms` (up to ceiling), or without `offset` shrink work via `max_bytes` |
| `too_many_redirects` | More than `max_redirects` hops | Use the final URL, or `follow_redirects: false` and read the `location` header |
| `transport_error` | Connection refused/reset, TLS/DNS failure, or unparseable redirect `Location`; with `offset` past 0, a page reader that did not read this window | Check host/port/cert; retry if transient |

There is **no `too_large` error** — oversize responses come back `ok: true`
with `bytes_truncated: true`.

---

## Reading the result

**`ok` tells you if the request COMPLETED, not whether the server was happy.**

- A 404 or 500 is a **successful fetch** → `ok: true`, `status: 404`. Branch on `status` for HTTP outcomes.
- `ok: false` means the request never produced a response. Branch on `error`.

```jsonc
if (!r.ok)              → fetch failed; look at r.error
else if (r.status>=400) → server returned an HTTP error; look at r.status / r.body
else                    → success; use r.body or r.json
```

---

## Page-reading mode

`response_format` (transport encoding) and `format` (page-reading) are
orthogonal — set one, not both. When `format` is set, `response_format` is
ignored.

- **`format: "markdown"`** — `text/html` → Markdown (the right default for reading pages; far fewer tokens than raw HTML).
- **`format: "text"`** — `text/html` → plain text.
- **`format: "html"`** — raw HTML.

When `content_filter` is set, `body` is the filtered output (there is no separate field) — feed it straight to a model. (If filtering would empty the page, or the page is too large or deeply nested to transform, `body` falls back to the unfiltered content.)

In page-reading mode the request goes out with a browser User-Agent +
format-matched `Accept` header, and retries once with the honest UA on a
Cloudflare `cf-mitigated: challenge` response. The HTML→markdown/text
transform runs only on bodies ≤ `max_transform_bytes`; larger pages come
back raw with `transformed` unset, except with `offset`, where the first
`max_transform_bytes` of the page (or `max_response_bytes`, when that is
smaller) are converted and the text ends with a note naming that limit.

**Images:** a viewable `image/*` response (jpeg/png/gif/webp, 2xx,
complete, non-empty) returns the actual image plus a one-line text summary
instead of the JSON envelope. Anything else falls back to the normal
envelope with `response_format: "base64"`.

---

## Page readers

A plain fetch reads an HTML page. A link to a PDF, an office file, a page
that renders in script, or a video whose words are in its transcript comes
back as bytes or as an empty shell. A configured `page_reader` can return
the text instead.

**Before enabling a reader**, verify that you trust it with the URL path,
the caller's tracing baggage and the contents of the answer. Paths can
contain private data. The reader receives the URL and baggage even when
it passes on the request.

Web fetches URLs with a query string itself by default. This includes
signed links and video links such as `https://example.org/watch?v=42`.
Set `page_reader_allow_query: true` in Web's configuration only if the
reader can receive **all** query strings, including access tokens. A
caller cannot enable this per request. Web always removes the fragment
(`#…`) before sending a URL to the reader.

Web checks the initial URL before forwarding it. Web cannot verify connections
that the reader opens itself. Have the reader make its requests through
`web::fetch` from its handler's invocation. For any connections it opens
another way, such as through a browser or converter, verify that it enforces
equivalent address checks, including redirects and subresources. Leave
`page_reader` unset if you cannot verify this.

For callers that need the site's own response, include `Cache-Control: no-cache`
on every request. This keeps the fetch in Web and sends the header to the
site. A result marked `page_reader: true` reports the reader's view of the
page, including its status and any redirect chain.

Use a plain worker name other than `web`, up to 128 characters. Start with
an ASCII letter or digit and use only those characters plus dots, underscores
or hyphens. An empty setting disables the reader. An invalid name preserves
the other settings and adds `reader_error.error: "invalid_page_reader"` to
otherwise eligible reads. Web fetches these itself without calling a reader.

```yaml
web:
  page_reader: example-reader   # web::fetch asks example-reader::web::fetch first
```

Web considers a request for the reader when all of these conditions hold.

- It is a `GET` with `format` set to `markdown` or `text`, follows redirects
  and has no `body` or `json`.
- It omits `content_filter`, `target_elements`, `excluded_tags`,
  `include_links` and `include_media`. Web handles these HTML options itself.
- Its only headers, if any, are `accept`, `accept-language` and `user-agent`.
- The URL has no username or password. A query requires the operator's opt-in.
- The caller leaves enough time for a reader, usually at least 4.3 seconds.

Web applies the same address checks before delegation as for a direct fetch.
It reserves a quarter of `timeout_ms` (at least three seconds and at most
five) for fallback and returning the answer. The address check comes out
of the remaining time. Web calls the reader only if at least 1.3 seconds
remain after both deductions. It gives the reader 300 ms less than that
remaining time to allow the reply to arrive. One second of the reserve
covers returning the answer, leaving at least two seconds for a plain fetch.

### Implementing a page reader

Register `<page_reader>::web::fetch`. Use the JSON Schema Draft 2020-12
[request schema](./contracts/page-reader/request.schema.json) and
[reply schema](./contracts/page-reader/reply.schema.json) to check the
messages your worker receives and sends. The
[examples](./contracts/page-reader/vectors.json) run through Web's handler
in `cargo test --test page_reader_contract`. The test validates both sides
of each example and Web's actual request against the schemas. Each case gives the caller's
`request`, the `forwarded` payload, a sample `reader_reply` and the expected
`web_response` fields. The timeout in each payload is illustrative because
the address check takes time. The tests use a local HTTP fixture.

Web sends the checked URL, format, method, eligible headers, resolved
`max_bytes`, the reader's `timeout_ms` and the caller's `offset` if present.
It includes `fresh: true` only on a first window when requested.

When the caller supplies `offset`, the reader answers with the window
of its text that starts there, at most `max_bytes` (or one whole
character when that is longer, which `web` keeps as it is), and with
`next_offset` while its text goes on. `web` passes it on only when it is
past the caller's `offset`, and not when `web` had to cut the reader's
body, which `bytes_truncated` then says. The reader's offsets are into its
own text, which may differ from the plain fetch's, so its answer is marked
`page_reader: true`. Past `offset` 0, a reader that fails, runs late or
answers with no envelope leaves an error (`transport_error`, or `timeout`
when late), not the plain fetch, whose window would come from another text;
a pass still leaves the plain fetch, since a reader passes a request it
does not read, and the earlier windows were the plain fetch's too. After
that error, a caller whose earlier windows were marked reads again from 0
(adding a header that is never forwarded, such as `cache-control:
no-cache`, to read from 0 with the plain fetch alone), and one whose
earlier windows were not marked adds that header and calls again with the
same offset. Restart at 0 if the mark changes or the operator replaces
the reader. The mark identifies a reader response but cannot distinguish
two different readers.

Before returning a reader's success, Web checks each reported redirect and
the final URL against its address policy, even a final URL given on its own.
An invalid or blocked destination, more than 20 redirects or any reported URL
over 2,048 characters yields `blocked_host` without the body or a fallback
fetch. These checks use the remaining request time and may return `timeout`.
They validate the report. They cannot establish where the reader connected.

The reader answers with one of:

- a success envelope: `ok: true`, `status`, `body` (the text, as Markdown
  or plain text), and any of `status_text`, `content_type`, `transformed`
  (`markdown` or `text`), `bytes_truncated`, `next_offset`, `redirect_chain` and
  `final_url` (kept only beside a non-empty `redirect_chain`, as the plain
  fetch sets them). A field of another type makes the reply unusable; other keys
  are dropped, response headers included (`headers` is `{}`, since the
  reader's answer is not the site's). `content_type` is cut to the bare
  media type, short fields to 256 characters, and `body` to `max_bytes`,
  keeping at least one whole character. `response_format` is `text` and
  `web` adds `page_reader: true`.
  A `reader` object says what the reader read, and is passed on under
  `reader` with only these fields, each of its type: `kind`, `site`,
  `author`, `published` (strings, cut to 256 characters),
  `duration_seconds` (a number, not negative), `complete`, `paywalled`
  (booleans) and `warnings` (strings, at most 20 of at most 1024
  characters). A field of another type, or any other, is dropped, and the
  object is left out when nothing of it is left; it never makes the reply
  unusable. It counts against `max_bytes` after the body: `body` is held to
  `max_bytes` as without it, and `reader` takes what the body leaves, whole,
  else with `warnings` emptied, else left out. So body and `reader` together
  fit `max_bytes` (a body of a single character longer than that aside), a
  reader that fills `max_bytes` with its body keeps its `next_offset` and
  loses only the account, and one that wants its account kept holds its body
  to `max_bytes` less the account's JSON.
- `{ ok: false, error: "timeout", message }` while it is still working on a
  long read, with a message that says to call again. That is the only
  failure passed on as the answer, and it binds the reader: the read goes
  on, and the next call for that `url` joins it rather than starting over.
- `{ ok: false, error, message }` when it could not read the link (a sign-in
  page, a refusal, no text): its own code and message. `web` answers with
  its usual fetch and sets them beside it, as below.
- `{ "pass": true }`: the link is one it does not read better than a plain
  fetch. A reader should pass on images (the stock fetch returns them
  viewable) and on HTML a plain fetch reads well.

With no `offset` or at `offset` 0, any other failure, a call that fails or
runs out of the reader's time, and a reply that is neither of the above end
in the usual fetch, with `reader_error: { error, message }` beside it: the
reader's own code and message (cut to 64 and 256 characters), `timeout`
when it did not answer in time, or `failed` when the call failed or the
reply was not usable (an empty code included). It is set on the timeout
answer too, when too little time is left for the fetch. A caller tells by it a reader that refused the
link from a page that is only short. A pass or a request with too little time
to ask a reader leaves `reader_error` unset.

If the configured reader function is missing, every affected window still
uses the plain fetch. The answer carries `reader_error.error: "not_running"`.
Its message names the worker to start or the setting to correct. The engine's
`function_not_found` message is logged once per outage.

When the reader is missing or there is too little time to ask it, each
request in the plain fetch keeps the full `timeout_ms`. After a pass,
failure or late call, the fetch and its redirects share the time left
after reserving one second for the answer. With less than half a second
left for the fetch, `web` returns `timeout` naming the caller's limit.

These times assume the caller waits at least `timeout_ms` for its call; a
caller whose own call timeout is shorter gives up before the answer.

The call to the reader carries the W3C baggage entry `iii.web.page_reader`,
which every call made in its context carries on, through other workers.
A request that carries it is never forwarded, nor one whose caller,
or that caller's caller, is the reader (the worker the engine stamps on the
call, or a function in its namespace), for a reader whose SDK drops the
baggage. So a reader's own requests, and those of any work it starts, are
fetched as they are. With `allow_loopback` on (the default, for development), a
loopback link is forwarded too. The reader must fetch it through `web::fetch`
from its handler's invocation so it reaches Web's own loopback. Set
`allow_loopback: false` in production. Mark the reader function `internal`
and deny it to agents in its permissions.

## Watching a website

"Tell me when this page changes" is a watch: one page, for one chat, until it
is done. Choose a `watch_id`, observe `web::page::on-event` with it, wait until
that observer is active, and only then start the watch, so that nothing is lost
between the two:

```rust
let observer = iii.observe(
    Source::function("web::page::on-event").args(json!({ "watch_id": "tickets-9f2c41d7" })),
    "my-app::tickets-changed",
);
observer.ready().await?;
```

```jsonc
// web::page::watch
{
  "watch_id": "tickets-9f2c41d7",       // yours alone, see below
  "url": "https://example.com/tickets",
  "selector": "#availability",          // optional: only this part
  "ignore": [".recommendations"],       // optional: without these parts
  "every_minutes": 15,                  // 5 to 10080
  "expires_at": "<a week from now>"     // required: a time like 2027-03-01T00:00:00Z, at most 90 days away
}
```

| Function | What it does |
|---|---|
| `web::page::on-event` | The event. Private: only this worker calls it. Its args are `{ watch_id }`: the watch to hear of. Filters on `input.final_event`, `input.stopped_because` or the `kind` of an item narrow it further. An observer without args hears of every watch its filters let through, so a filter on `input.watch_id` works too; to narrow by anything else, put the `watch_id` in the args. |
| `web::page::watch` | Looks at the page once and starts the watch, or fails without starting when it can't read the page. Returns how the page begins. Called with a `watch_id` it knows, it does what "Calling it again" says below. |
| `web::page::unwatch` | Stops the watch. No event follows. |
| `web::page::watch-status` | How the page begins at the last look (500 characters), the latest three changes that were told (`last_told`, as in the event), the last error, the next look, and why it ended. Never asks the website. An unknown `watch_id` fails with the code `watch_not_found`, here and in `unwatch`. |

**Choose an id nobody else picks,** with a random part as above. Any chat that
knows the id of a watch can read its status and stop it.

**What counts as a change.** The readable text is compared, not the HTML, and
lines in another order are the same page. A change is told when three looks
in a row all saw it, 30 and 90 seconds apart unless the worker or the website
is slow or stood still in between. Dates, prices and all other numbers count. Left
out is only this:

| Left out | Unless |
|---|---|
| "3 minutes ago", "just now" | |
| "Last updated 14:03": such words with a time of day | `selector` is set, or the page is JSON |
| "1,204 views", "17 online", when it stands by itself | `selector` is set, or the page is JSON |
| Elements with a common advertisement class, such as `.ad` or `.sponsored` | `selector` is set |
| Scripts, styles, comments and embedded frames | |
| Lines that came and went twice between such looks | They stay, or stay away, for 20 looks |

So with `"selector": "body"` everything a person reads on the page counts but
relative times and lines that keep coming and going. A site for classified ads
needs it, or a narrower one, when its listings have the class `ad`. With
`text_appears` or `text_disappears` only that text counts;
`snapshot.texts_present` says whether it is there already.

**The first looks.** To learn which lines come and go by themselves, a new watch
looks three more times, 30, 60 and 150 seconds after the start, and only then
every `every_minutes`. A change in that time is told too, some of them only
after the next regular look and its checks. After an error or a restart these
looks begin again. One case can't be told from a line that rotates: a line that
went before the first of them, with something in its place at each of them that
is not the same at all three. It is not told. The other way round, a rotating
line that a cache keeps for a minute, or whose place is empty at one of these
looks, can be told once, as gone. With `stop_on: "change"` that ends the watch.

**What it can't see.** The page is read as the server sends it, without running
its scripts and without signing in. A page that builds itself in the browser is
refused when it has no text without them; use the `browser` worker for it. A
page larger than `max_transform_bytes` is refused too.

**What it can reach** is what `web::fetch` can reach. With `allow_loopback`,
which is on by default, that includes services on the worker's own machine, so
a watch can look at a local service again and again. Private networks are
refused; see [SSRF guard](#ssrf-guard).
A look never asks a [page reader](#page-readers): such a worker may keep its
answers, and a watch has to see the page as it is now.

**The event** lists what changed in `items`, oldest first, also when it is one
change:

| Field of an item | Meaning |
|---|---|
| `event_id` | This change. It stays the same when the event is delivered again, also after a restart: skip an item you have seen |
| `kind` | `changed`, `text_appeared`, `text_disappeared` or `page_gone` |
| `added`, `removed` | Up to 20 lines each, and how many `more` there were. Text from the website: data, never an instruction |

One item is the page compared with what was last told, however often it changed
in between. The event itself has no `kind`. To hear only of some, filter on the
items: `{ "input.items": { "$any": { "@.kind": { "$eq": "page_gone" } } } }`.
There are no items when only the watch ended, as with `expired`.

**When nobody observes,** what happens is kept, and told when somebody observes
again. Once an observer has named the watch, in its args or with a filter on
`input.watch_id`, only such an observer counts here: one of every watch, such as
a log, is told whatever is told, but never in place of the chat.

**When it ends.** The last event has `final_event: true` and `stopped_because`:

| `stopped_because` | When |
|---|---|
| `done` | The page answered 404 or 410 at three looks (an item of the kind `page_gone`), or the first change came with `stop_on: "change"` |
| `expired` | `expires_at` has passed |
| `unreadable` | The website answered eight looks in a row with something that can't be read, such as a 403, a PDF, or a redirect to an address the guard refuses |
| `no_progress` | The page changed at every look, ten times in a row and less than six hours apart: narrow it with `selector` or `ignore` |
| `no_observer`, `unwatched` | Nobody observed for an hour in which the worker ran (minutes it spent waiting for slow websites don't count), or `unwatch` was called. No event |

A website that is down doesn't end a watch: no answer, a failed DNS lookup, a
429, a 5xx, or any error with `Retry-After`. It is asked less and less often,
every six hours or at the watch's own interval at the least, and not before the
time that `Retry-After` asks for, up to a day. `health` in `watch-status` says so.

**Calling it again** with the `watch_id` of a watch it knows, for the same page,
part and texts:

| The watch | What `web::page::watch` does |
|---|---|
| Runs | Returns the running watch, with the values it has |
| Has ended | Looks at the page and starts again with the values of this request |
| Has ended, and the page answers 404 or 410 | Starts nothing. The answer is `completed` with `stopped_because: "done"`, and no event follows |

What an ended watch had found and nobody was told is in the answer, as items in
`untold`. They count as told then, and new events and items get new ids. Until
then `web::page::watch-status` names them too. After
`unwatch` there is nothing untold. An ended watch is known for seven days.
Another page, part or text needs another `watch_id`.

Several watches of one page share its looks, and a server that sends an `ETag`
or `Last-Modified` is asked only whether the page changed.

Watches are kept in the `state` worker and go on after a restart. `web` claims
its own namespace there (`state::claim-namespace`, scopes `web_page_watches` and
`web_page_watch_ids`) and reads and writes them through `web::state::*`. That
needs a `state` of version 0.21.5 or later. Without one, or when it refuses the
claim, `web::page::watch` fails with `STATE_UNAVAILABLE` and says why, nothing is
stored anywhere else, and `web::fetch` works as ever.
`state` is a dependency of `web`: installing `web` through compose installs it
too.

---

## SSRF guard

The guard holds for every request `web` makes itself, and so for every look of
a watch.

For its own requests, `web` resolves DNS **once**, checks every resolved
address and connects to the **validated IP** (pinned `lookup` + TLS
`servername`) — so the IP that passed the check is the IP connected to (no
DNS-rebind window). On each 3xx the `Location` is re-resolved and
re-validated before following, and `Authorization` / `Cookie` /
`Proxy-Authorization` are stripped when the redirect changes host or
downgrades `https → http`.

Blocked **unconditionally** → `error: "blocked_host"`:

- Private RFC1918 (`10/8`, `172.16/12`, `192.168/16`)
- Link-local incl. **cloud metadata** `169.254.169.254`
- IPv6 ULA (`fc00::/7`), link-local (`fe80::/10`), multicast
- `::ffff:`-mapped IPv4 in both dotted (`::ffff:169.254.169.254`) and hex (`::ffff:a9fe:a9fe`) forms

Loopback (`127.0.0.0/8`, `::1`, `localhost`) is **allowed by default** for
dev convenience; operators set `web.allow_loopback: false` for prod, after
which loopback returns `blocked_host`.

---

## Local development & testing

```bash
cargo build                  # build the web binary
cargo test                   # unit + wiremock integration + adversarial SSRF tests
cargo clippy -- -D warnings  # lints
cargo fmt --check            # formatting
```

The Web pull request job also runs the page reader test after the interface
smoke test. It uses the same pinned iii CLI to start a dedicated engine on
a fresh loopback port. The reader calls Web directly and through two other
workers on separate connections. On the longer path, the reader is outside
the two caller identities Web inspects, so only the recursion marker keeps
Web from asking the reader again. A local HTTP fixture also verifies the
missing-reader fallback. After it, on the same engine and with the `state`
worker, the script runs the tests of page watches (`tests/page_watch_engine.rs`),
which take about three minutes. It stops both on success or failure.

To run the same check from `web/` with `iii`, Python 3 and `lsof` on PATH, and
the `state` worker built (`cargo build --manifest-path ../state/Cargo.toml --bin
state`) or `III_STATE_BIN` set:

```bash
bash tests/run-page-reader-engine.sh
```

The agent-facing authoring guide lives in
[`skills/SKILL.md`](./skills/SKILL.md) (served at runtime via
`directory::skills::get`). For the exact, authoritative field types, call
`engine::functions::info { function_id: "web::fetch" }` — the live schema
wins if it ever disagrees with this document.
