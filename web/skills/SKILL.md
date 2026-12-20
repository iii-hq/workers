---
type: index
title: web
description: Outbound HTTP(S) client on the iii bus — the single web::fetch function. Use instead of shell::exec curl. Authoring guide for an agent calling it: the minimal call, the full request/response envelope, the ok:true-vs-ok:false rule (HTTP 4xx/5xx are ok:true), an error→cause→fix table, the json-vs-body and response_format rules, page-reading mode (format:"markdown" → HTML→Markdown, browser UA, viewable images), and the SSRF guard (blocked ranges, pin-to-IP, per-hop redirect re-check, cross-origin auth stripping). Self-contained — read once via directory::skills::get; do not re-fetch.
functions:
  - web::fetch
---

> **Callable id:** `web::fetch` — pass to `agent_call { function: "web::fetch" }` (NOT the `iii://...` skill path; that's docs, not a function id). Use this **instead of** `shell::exec` with `curl`/`wget` for any HTTP request: you get a parsed `{ ok, status, headers, body }` envelope, enforced size/timeout caps, and server-side SSRF protection a shell `curl` doesn't have.

# Decide fast

| You want to… | Call |
|---|---|
| **Read a web page** (docs, articles) | `{ "url": "https://…", "format": "markdown" }` |
| GET a page/API | `{ "url": "https://…" }` |
| Parse a JSON API response | `{ "url": "https://…", "response_format": "json" }` |
| POST/PUT JSON | `{ "url": "…", "method": "post", "json": { … } }` |
| Send a raw body / form | `{ "url": "…", "method": "post", "body": "…", "headers": { "content-type": "…" } }` |
| Download binary | `{ "url": "…", "response_format": "base64" }` |
| Run a shell `curl` | ❌ stop — use `web::fetch` |

# Minimal call

```jsonc
// agent_call { function: "web::fetch", payload: { "url": "https://api.github.com/zen" } }
// → { "ok": true, "status": 200, "body": "Design for failure.", ... }
```

That's the whole T0 path: a URL is the only required field. Everything else has a default.

# Read the result correctly (the #1 trap)

**`ok` tells you if the request COMPLETED, not whether the server was happy.**

- A 404 or 500 is a **successful fetch** → `ok: true`, `status: 404`. Branch on `status` for HTTP outcomes.
- `ok: false` means the request never produced a response (bad URL, blocked host, timeout, transport failure). Branch on `error` for those.

```jsonc
if (!r.ok)            → fetch failed; look at r.error  (see table below)
else if (r.status>=400) → server returned an HTTP error; look at r.status / r.body
else                  → success; use r.body or r.json
```

Do **not** treat `ok: true` as "2xx". Always check `status` too.

One exception: in page-reading mode (`format` set), an `image/*` response returns the image itself plus a one-line text summary instead of this envelope — there is no top-level `ok`/`status` to branch on (see "Images in page-reading mode" below).

# Request fields

| Field | Default | Notes |
|---|---|---|
| `url` *(required)* | — | absolute `http(s)://` |
| `method` | `GET` | case-insensitive (`"post"` works); GET HEAD POST PUT PATCH DELETE OPTIONS |
| `headers` | `{}` | object; keys as you write them |
| `json` | — | structured payload; auto-stringified + sets `content-type: application/json`. **Wins over `body`.** |
| `body` | — | raw string body; use for non-JSON. Ignored on GET/HEAD. |
| `response_format` | `"text"` | `"text"` \| `"base64"` (binary) \| `"json"` (also parses into `json`) |
| `format` | — | page-reading mode: `"markdown"` (HTML→Markdown) \| `"text"` (HTML→plain text) \| `"html"` (raw). Sends a browser UA + matching `Accept`; retries once with the honest UA on a Cloudflare challenge; images come back viewable. Forces text transport (`response_format` ignored). |
| `timeout_ms` | 30000 | clamped DOWN to the worker ceiling (120000 by default); can't raise past it |
| `max_bytes` | 5 MiB (256 KiB in `format` mode) | raw fetches default to the 5 MiB ceiling; page-reading mode (`format` set) uses a context-safe 256 KiB. Pass an explicit value to override (up to the 5 MiB ceiling). Over-cap body is truncated, not errored; with `offset`, the size of the window instead |
| `follow_redirects` | `true` | each hop re-checked against the SSRF blocklist |
| `fresh` | — | any value; only `true`, with a page reader and on the first window, asks it to read the link again rather than answer from what it kept; anything else is ignored |
| `offset` | — | page-reading mode only: where in the page's text to start, in bytes. The answer holds up to `max_bytes` from there, and at least one whole character (the page itself is read up to the ceiling) and `next_offset` while the text goes on; pass it as `offset` to read on. HTML that is converted (`markdown`, `text`, the content options) is downloaded and converted up to `web.max_transform_bytes`, an image is cut at `max_bytes` as without `offset`, a base64 body is not windowed, and `links` and `media` come with the window at `offset` 0 only. An answer from a page reader is marked `page_reader: true` and counts in the reader's text; past offset 0, a reader that fails or runs late is an error (`transport_error`, `timeout`) rather than the plain fetch's window of another text: if the earlier windows were marked `page_reader: true`, read again from offset 0 (with `cache-control: no-cache` to read from 0 with the plain fetch alone); if they were not, add `cache-control: no-cache` and call again with the same offset. When the mark comes or goes partway through, read again from 0, and if it changes again, page from 0 with the plain fetch by adding a header that is never sent to a reader (`cache-control: no-cache`) |

# Content pipeline

Four request controls for page-reading mode (`format` set):

| Field | Effect |
|---|---|
| `content_filter` | `{ type: "pruning"\|"bm25", query?, threshold?, threshold_type?, min_word_threshold? }` — filters `body` to signal content. Pruning default threshold 0.48; BM25 default 1.0. `query` falls back to page `<title>`/`<meta description>` if omitted. |
| `target_elements` | Restrict body to matching regions. Selector subset: tag, `.class`, `#id` — other forms are silently ignored. |
| `excluded_tags` | Drop matching elements before rendering (e.g. `["nav", "footer"]`). |
| `include_links` | `true` → adds `links: { internal, external }` arrays (absolute URLs, classified by host). |
| `include_media` | `true` → adds `media: { images, videos, audios }` arrays (absolute URLs). |

When `content_filter` is set, `body` **is** the filtered output — no separate field. Feed it straight to a model.

# Response

**Success** (`ok: true`) — returned for *any* completed response, 2xx through 5xx:

```jsonc
{
  "ok": true,
  "status": 200,
  "status_text": "OK",
  "headers": { "content-type": "application/json", ... },  // keys LOWER-CASED; set-cookie joined with ", "
  "body": "<utf8 text | base64 when response_format=base64>",
  "json": { ... },            // only when response_format="json" AND parse succeeded AND not truncated
  "parse_error": "…",         // only when response_format="json" AND JSON.parse failed (body still set)
  "response_format": "json",
  "bytes_truncated": false,   // true when body hit max_bytes (NOT an error)
  "redirect_chain": ["https://…/a"],  // omitted when no redirects
  "next_offset": 262144,      // only with `offset`: pass it as `offset` to read on; null at the end (a viewable image has none). A page reader's answer omits it at the end, and where web cut its body (`bytes_truncated: true`)
  "page_reader": true,        // only when a page reader answered: its offsets count in its own text
  "reader": { "kind": "pdf", "complete": true, "warnings": [] },  // with a page reader's answer: what it says of its read (kind, site, author, published, duration_seconds, complete, paywalled, warnings); it takes what the body leaves of max_bytes, so its warnings may be emptied (the body's heading may hold them) or it left out
  "reader_error": { "error": "refused", "message": "…" },  // when a page reader was asked on a first window and failed: why, beside web's own fetch
  "content_type": "text/html",  // only in page-reading mode (format set)
  "transformed": "markdown"     // only when the body was converted: web's HTML transform, or a page reader's
}
```

**Failure** (`ok: false`) — the fetch never produced a response:

```jsonc
{ "ok": false, "error": "blocked_host", "message": "…" }   // no status field
```

## error → cause → fix

| `error` | Cause | Fix |
|---|---|---|
| `invalid_payload` | Payload failed schema (bad `method`, wrong types). `message` lists the bad fields. | Correct the named fields. |
| `invalid_url` | `url` isn't a parseable absolute `http(s)://` URL. | Pass a full absolute URL incl. scheme. |
| `blocked_host` | Target resolves to a private / link-local / cloud-metadata IP (SSRF guard). | Don't target internal/metadata hosts. For loopback in dev, the operator sets `web.allow_loopback`. |
| `timeout` | Slower than `timeout_ms` (30 s default; 120 s ceiling). A page reader the operator set also answers it while still reading a long page or transcript, and with `offset` past 0 a page reader that ran out of its share of `timeout_ms` leaves it. | A slow site: raise `timeout_ms` (up to the ceiling), with a call timeout of your own at least as long; without `offset`, a smaller `max_bytes` also shrinks the work (with `offset` it shrinks the window, and what is read only for an image). A page reader still reading: its read goes on, and calling again with the same payload, `timeout_ms` unchanged, picks it up. A page reader that ran out of its share past offset 0: raise `timeout_ms`, or follow the message. |
| `too_many_redirects` | More than `max_redirects` (5) hops. | Use the final URL directly, or set `follow_redirects: false` and read the `location` header. |
| `transport_error` | Connection refused/reset, TLS failure, DNS failure, or a redirect `Location` that won't parse; with `offset` past 0, a page reader that did not read this window (its message says how to read on). | Check host/port/cert; retry if transient. |

There is **no `too_large` error** — oversize responses come back `ok: true` with `bytes_truncated: true`. Branch on the flag, not on an error.

# Page reading vs API fetch

Two orthogonal knobs — pick ONE:

- **`response_format`** = transport encoding for APIs/binaries (`text`/`base64`/`json`). The body is returned untouched.
- **`format`** = page-reading mode (`markdown`/`text`/`html`). The request goes out with a browser User-Agent + format-matched `Accept` header, and `text/html` responses are transformed (`markdown` is the right default for reading pages — far fewer tokens than raw HTML). Non-HTML bodies pass through unchanged. If Cloudflare answers `403` with a challenge, the worker retries once with its honest UA (beats the UA-fingerprint rule only, not full JS challenges). For large pages, lower `max_bytes` — conversion runs on the capped body (without `offset`; with it, `max_bytes` is the window and conversion runs on the first `web.max_transform_bytes`, or `max_response_bytes` when that is smaller). When the operator has set a page reader (`web.page_reader`), a plain page-reading request (`format` `markdown` or `text`, a GET with no `body` or `json` that follows redirects, `timeout_ms` of about 4.3 s or more, without `content_filter`, `target_elements`, `excluded_tags`, `include_links` or `include_media`, no headers but `accept`, `accept-language` and `user-agent`, no user or password in the URL) may also return what that reader reads, such as a PDF, an office file, a page that renders in script or a video's transcript, as text, in the same envelope with `headers` empty and `content_type` only as the reader reports it; other requests, and every request without a reader, come back as they do without one. Such an answer is marked `page_reader: true`; its `next_offset` counts in the reader's text, so past offset 0 a reader that fails or runs late is an error (`transport_error`, `timeout`), not the plain fetch: if the earlier windows were marked `page_reader: true`, read again from offset 0 (with `cache-control: no-cache` to read from 0 with the plain fetch alone); if they were not, add `cache-control: no-cache` and call again with the same offset; `cache-control: no-cache` keeps a request from the reader. If the mark comes or goes while paging with `offset`, start again from 0, and if it changes again, add that header and page from 0 with the plain fetch.

Don't combine them: when `format` is set, `response_format` is ignored (treated as `"text"`).

**Images in page-reading mode:** a viewable `image/*` response returns the actual image (plus a one-line text summary like `Image fetched (image/png, 8123 bytes)`) instead of the JSON envelope — providers that support tool-result images (Anthropic) show it to the model; others see the text line. "Viewable" means jpeg/png/gif/webp, 2xx status, complete (not truncated), and non-empty — anything else (svg, error pages served as images, truncated bytes) comes back as the normal envelope with `response_format: "base64"` so a hostile image can't fail the provider request. Without `format`, use `response_format: "base64"` as before.

**Transform bounds:** the HTML→markdown/text conversion runs only on bodies ≤ `web.max_transform_bytes` (1 MiB default) — larger pages come back raw with `transformed` unset (lower `max_bytes` to read huge pages, or page through the text with `offset`, which converts the first `max_transform_bytes` of the page, or `max_response_bytes` when that is smaller). If `web`'s own conversion cut the body at `max_bytes`, the transformed text ends with a visible `[Content truncated at max_bytes — …]` line (a page reader's text says it was cut the same way, with `bytes_truncated`; when you page, the reader's own `next_offset` says where it goes on, unless `web` had to cut that window, which then has none); with `offset`, the line names the limit the page was cut at instead (`max_transform_bytes` or `max_response_bytes`).

# Rules that save a turn

- **`json` vs `body`: set exactly one.** `json` wins if both are present and forces `content-type: application/json`. Use `body` + your own `content-type` for form/text/XML.
- **GET/HEAD ignore the body.** Putting `json`/`body` on a GET sends nothing — switch `method`.
- **`response_format: "json"` can succeed with `parse_error`.** Non-JSON (or truncated) bodies return `ok: true`, no `json`, `parse_error` set; the raw text is still in `body`. Check for `json` before reading it.
- **Caps only go down.** `timeout_ms`/`max_bytes` above the worker ceiling are clamped; you can't request more than the operator allows.
- **Response header keys are lower-cased.** Index `headers["content-type"]`, never `"Content-Type"`.
- **Auth headers don't survive a cross-origin redirect** (see below) — for an authed endpoint, hit the final URL directly.

# SSRF guard (server-side, not optional)

DNS is resolved **once**, every resolved address is checked, then the request is dialed at the **validated IP** (pinned `lookup` + TLS `servername`) — so the IP that passed the check is the IP connected to (no DNS-rebind window).

Blocked **unconditionally** → `error: "blocked_host"`:

- Private RFC1918 (`10/8`, `172.16/12`, `192.168/16`)
- Link-local incl. **cloud metadata** `169.254.169.254`
- IPv6 ULA (`fc00::/7`), link-local (`fe80::/10`), multicast
- **`::ffff:`-mapped IPv4** in both dotted (`::ffff:169.254.169.254`) and hex (`::ffff:a9fe:a9fe`) forms

Loopback (`127.0.0.0/8`, `::1`, `localhost`) is **allowed by default** (dev convenience); operators flip `web.allow_loopback: false` for prod, after which loopback returns `blocked_host`.

On each 3xx the `Location` is re-resolved and **re-validated** before following, and `Authorization` / `Cookie` / `Proxy-Authorization` are **stripped** when the redirect changes host or downgrades `https → http`.

# Examples

```jsonc
// Read a documentation page as Markdown
{ "url": "https://docs.example.com/guide", "format": "markdown" }
// → { ok:true, status:200, body:"# Guide\n\n…", transformed:"markdown", content_type:"text/html" }

// Parse a JSON API
{ "url": "https://api.example.com/status", "response_format": "json" }
// → { ok:true, status:200, json:{ healthy:true } }

// POST JSON (content-type set for you)
{ "url": "https://api.example.com/things", "method": "post",
  "json": { "name": "x" }, "response_format": "json" }

// Authenticated GET (auth stays only because there's no cross-host redirect)
{ "url": "https://api.example.com/me",
  "headers": { "authorization": "Bearer TOKEN" }, "response_format": "json" }

// Bounded download of a maybe-large file
{ "url": "https://example.com/big.log", "max_bytes": 65536 }
// → { ok:true, body:"<first 64 KiB>", bytes_truncated:true }
```

# Authoritative schema

This page covers behavior the schema can't. For exact field types, call
`engine::functions::info { function_id: "web::fetch" }` — the live schema wins if it ever disagrees with this page.

# Related

- [`ide/index`](iii://ide) — local filesystem + process ops; `web::fetch` is the network counterpart (use it, not `shell::exec curl`).
- [`sandbox/index`](iii://sandbox) — code *inside* a sandbox reaches the host engine via the boot-time `III_ENGINE_URL` rewrite, not `web::fetch`.
