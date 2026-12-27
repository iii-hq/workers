# document

Read office documents on the machine, with no conversion service and no API
key. This worker takes a Word, PowerPoint, Excel, OpenDocument, RTF, EPUB or CSV
file and returns markdown that keeps its headings, lists, tables and notes, in
single-digit milliseconds for a typical document. It identifies a file from its
bytes rather than trusting its name, so a mislabelled attachment still converts.
And it hands back the images markdown cannot carry, which is what a deck of
diagrams actually holds. Nothing is uploaded, and a long document is capped
rather than dumped, so a report does not swallow the context an agent needed for
the answer.

## Install

```bash
iii call compose::add worker=document
```

Reading a scanned document also needs something to turn its pages into pixels
and something to read them, neither of which ships here:

```bash
iii call compose::add worker=browser
```

With [browser](https://github.com/iii-hq/workers/tree/main/browser) installed and a vision model configured through
[llm-router](https://github.com/iii-hq/workers/tree/main/llm-router), `document::ocr` transcribes scans. Every other
function works without both.

## Quickstart

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let markdown = iii.call(CallRequest {
        function_id: "document::to-markdown".into(),
        payload: json!({ "path": "/tmp/quarterly.docx" }),
        action: None,
        timeout_ms: Some(60_000),
    }).await?;
    // { "format": "docx", "family": "prose", "detected_from": "content",
    //   "body": { "text": "# Quarterly Notes\n…", "chars": 5693,
    //             "total_chars": 5693, "truncated": false },
    //   "asset_count": 0, "elapsed_ms": 4, … }

    println!("{markdown:#?}");
    Ok(())
}
```

A document with no path goes in as `bytes_base64` instead — the shape a composer
attachment takes. Add `file_name` with it: a CSV carries no signature of its
own, and without a name it cannot be recognised.

## Formats

| Format | Extensions |
|---|---|
| Word | `.doc`, `.docx`, `.docm` |
| PowerPoint | `.ppt`, `.pps`, `.pot`, `.pptx`, `.pptm`, `.ppsx`, `.ppsm` |
| Excel | `.xls`, `.xlsx`, `.xlsm`, `.xlsb` |
| OpenDocument | `.odt`, `.ods`, `.odp` |
| Rich Text | `.rtf` |
| EPUB | `.epub` |
| CSV | `.csv` |
| PDF | `.pdf` (text-based; see below) |

Container variants collapse onto one name: `.docm` is `docx`, `.xlsb` is
`excel`. A caller matches on the format, never on the extension it happened to
send.

### PDFs

A text-based PDF converts here, which makes this worker a complete answer for a
mixed pile of attachments on its own. When the [`pdf`](https://github.com/iii-hq/workers/tree/main/pdf) worker is
installed it is the better route for them: it classifies scanned versus
text-based and names the individual pages that need OCR, where this worker can
only convert or fail.

## Detect before you convert

`document::detect` reads the signature in the first bytes of a file and answers
in microseconds. It exists for the case where something arrives and nobody knows
what it is.

```json
{
  "format": "pptx",
  "family": "presentation",
  "detected_from": "content",
  "convertible": true,
  "has_assets": true,
  "size_bytes": 184320,
  "source": "roadmap.pptx",
  "elapsed_ms": 0
}
```

`detected_from` is the field worth reading. `content` means the bytes named the
format, which is the strong answer. `extension` means they did not, and only the
file name suggested it — expected for a CSV, and a reason for suspicion on
anything else. A `format` of `null` is an answer too: this is not a document
this worker reads, not a document that is broken.

## The images markdown drops

Markdown renders an embedded image as its alt text. For prose that is right. For
a deck built out of diagrams it throws away the content and leaves a page of
titles, which reads as a document that had little to say.

`document::to-markdown` reports `asset_count` so that case is visible, and
`document::extract-assets` returns the bytes:

```json
{
  "format": "pptx",
  "assets": [
    {
      "index": 0,
      "media_type": "image/png",
      "origin_part": "ppt/media/image1.png",
      "size_bytes": 48211,
      "bytes_base64": "iVBORw0KGgo…"
    }
  ],
  "total_count": 1,
  "truncated": false
}
```

Three ceilings apply, and all of them report what they dropped rather than
trimming silently. `max_assets` bounds how many come back. `max_asset_bytes`
bounds one payload, and `max_assets_total_bytes` bounds the response as a whole,
because two dozen assets each just under the per-asset limit still add up to a
quarter of a gigabyte once base64 inflates them. An asset left out either way is
still listed with its type and size, with `omitted` saying which ceiling it hit
(`too_large` or `budget_spent`), so a caller can ask for it on its own.
`include_bytes: false` inventories a document without moving anything.

## Reading a scan

A scanned page holds no text to extract: the characters exist only in the
pixels. `document::ocr` renders those pages and reads them with a vision model.

```json
{
  "via": "pdf-render",
  "body": { "text": "INVOICE 4471\nDue 30 June…", "chars": 812, "truncated": false },
  "pages": [{ "page": 1, "text": "INVOICE 4471…", "chars": 812, "cached": false }],
  "pages_transcribed": 1,
  "pages_cached": 0,
  "model": "claude-haiku-4-5"
}
```

Three inputs, one answer. An image goes straight to the model. A PDF is
rendered a page at a time by the [`browser`](https://github.com/iii-hq/workers/tree/main/browser) worker, which is the
only thing that turns a page into pixels. An office document whose text came
back empty has its embedded images pulled out and read the same way.

Both of those dependencies are soft. Neither is declared in
`worker-compose.yaml`, every other function works without them, and a call that
needs one it cannot reach says which to install. Someone who installed this
worker to read a `.docx` never pays for Chromium.

This is the one function here that costs money, so nothing runs it implicitly.
`pdf::classify` reports which pages are scans, and passing that list is the
difference between transcribing one page of a report and all four hundred:

```json
{ "path": "/tmp/report.pdf", "pages": [1], "model": "claude-haiku-4-5" }
```

The model is checked for vision support before anything is rendered, because a
model that cannot see fails on the first page after the render has been paid
for.

Page transcriptions cache in the `state` worker, keyed by the rendered PIXELS
and the model that read them. Keying on the image rather than the source
document is what makes the cache self-correcting: a page that rendered badly
hashes differently once the render is fixed, so bad entries fall out instead of
being served forever. A hit still re-renders — that is a second of local
Chromium — and skips the model call, which is the part that costs money. The
OCR cache stores text only. When tracing is enabled, the
[Rust SDK](https://docs.rs/crate/iii-sdk/0.27.0/source/src/dispatch.rs)
can record invocation payloads, including PDF bytes, page images and text.
Set `III_DISABLE_TRACE_PAYLOADS=1` in the environments of both `document` and
`browser` to disable their SDK payload events. Other workers, the engine
and model providers have their own tracing and retention policies.

For scale: one rendered page of a text PDF measured about 1,400 input tokens on
`claude-haiku-4-5`, or roughly $0.0016 a page.

This worker reads the PDF itself, with the same filesystem scope check as
every other function here, and hands its bytes to
`browser::render-pdf-page` one page at a time. The browser draws them in a
separate context without navigating to a file. PDFs can come from
`bytes_base64` or `path`, and the browser's allowed URL schemes need not
include `file`.

An explicit `pages` list preserves order and duplicates up to `max_ocr_pages`.
Without it, OCR stops when two consecutive captures match. This detects
Chromium repeating the last page past the end, but adjacent identical pages
can also stop the scan early.

PDF OCR accepts up to 47 MiB decoded (49,283,072 bytes), even when the
general document size limit is higher. Base64 and the call envelope must
fit the [SDK's 64 MiB JSON message limit](https://docs.rs/crate/iii-sdk/0.27.0/source/src/iii.rs).
A lower document limit or browser `render_pdf_max_bytes` still applies.
Split larger PDFs before calling OCR. A size error never triggers a retry
over `file://`.

Only a lookup failure naming `browser::render-pdf-page` on the first call
selects the older browser's fallback. It opens `path` over a `file://` URL,
so it cannot use `bytes_base64` and needs
`file` in the browser's allowed URL schemes (its Behavior settings, or
`allowed_schemes`). The browser does not check that path against the caller's
filesystem scope the way this worker does, which is why the bytes path is
preferred.

## Response caps

Every text-bearing response is capped and says so. `truncated: true` with a
`total_chars` far above `chars` means you are holding a fragment. `max_chars: 0`
takes the whole document, and belongs in a pipeline moving a document to
storage rather than in a call whose result lands in a conversation.

## Configuration

Configuration lives in the `configuration` worker under the id `document` and
every field hot-reloads: the worker observes `configuration::on-updated` for
its entry and re-reads it. Nothing here needs a restart.

```yaml
max_input_bytes: 67108864   # largest document accepted, before parsing
max_chars: 40000            # default cap on returned markdown
preview_chars: 600          # leading characters shown alongside a capped body
max_assets: 24              # assets returned in one response
max_asset_bytes: 8388608    # largest single asset returned with its bytes
max_assets_total_bytes: 33554432  # total asset payload one response may carry
ocr_model:                  # vision model document::ocr reads with; unset = every call chooses
max_ocr_pages: 20           # pages one document::ocr call transcribes
ocr_timeout_ms: 120000      # budget for one render or one model read
ocr_render_settle_ms: 2000  # how long the browser lets a page paint before capturing it
ocr_cache: true             # cache page transcriptions in the state worker
```

A per-call `max_assets` narrows this ceiling and cannot raise it: the limit
bounds one response, and a caller asking for a thousand images is the case it
exists for.

Defaults live in [`src/config.rs`](src/config.rs).

## Called on demand

This worker registers no harness hook and injects nothing into any prompt. A
conversation that never touches a document never pays for it, and there is no
per-turn cost to having it installed. An agent finds it the ordinary way,
through the function registry and [`skills/SKILL.md`](skills/SKILL.md).

## What this worker does not do

It does not run OCR by itself. `document::ocr` renders and asks a model, which
means a scan costs money per page and needs a vision model configured. Nothing
transcribes implicitly.

It does not write documents. Conversion is one way, into markdown.

It cannot open an encrypted document. There is no password parameter, because
there is nothing behind it that could decrypt one.
