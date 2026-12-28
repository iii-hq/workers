# reader

`reader` lets [`web::fetch`](https://github.com/iii-hq/workers/tree/main/web)
read links that come back as bytes: PDFs, Word, PowerPoint, Excel,
OpenDocument, RTF and EPUB files. Your agent calls `web::fetch` as before and gets the text, window by
window. `reader` reads no file format itself. It finds out what a link is and
hands it to [`pdf`](https://github.com/iii-hq/workers/tree/main/pdf) or
[`document`](https://github.com/iii-hq/workers/tree/main/document). Web pages,
images, plain text, CSV and JSON stay with `web`.

**Every link costs one request more:** `reader` fetches its first 256 KiB to see
what it is, and `web` then fetches an ordinary page itself.

## Install

```bash
iii call compose::add worker=reader worker=pdf worker=document
```

`pdf` and `document` do the reading. Without one of them, links of its kind
fail with a message that names it, and everything else still works.

## Quickstart

1. Tell `web` to ask the reader first. Set `page_reader` in **Settings →
   Workers → web**, or in `./config/web.yaml` beside the settings already there:

   ```yaml
   page_reader: reader
   ```

2. Fetch a PDF:

   ```bash
   iii call web::fetch url=https://www.rfc-editor.org/rfc/rfc9110.pdf format=markdown
   ```

   ```jsonc
   {
     "ok": true,
     "status": 200,
     "body": "…",                  // the first 256 KiB of the text, as Markdown
     "transformed": "markdown",
     "bytes_truncated": true,      // it goes on
     "page_reader": true,          // the reader answered, not the plain fetch
     "reader": { "kind": "pdf", "complete": true, "warnings": [] }
   }
   ```

3. Read it in windows: pass `offset=0`, then each answer's `next_offset` as the
   next `offset`, until there is none.

`complete: false` means that something of the original is missing. `warnings`
says what, for example which pages need OCR.

A large file can take longer than the call. Then the answer is
`error: "timeout"`, and the read goes on. Call again with the same url, and you
get its result. `fresh=true` reads a link again that is still kept.

See which kinds of links can be read now, and what is missing for the others:

```bash
iii call reader::status
```

```json
{"kinds": [{"kind": "pdf", "readable": true},
  {"kind": "document", "readable": false,
   "missing": "The document worker is missing. Add it to read office files: iii call compose::add worker=document"}]}
```

## Configuration

```yaml
max_download_bytes: 20971520   # the largest file to read (at most 40 MiB)
keep_minutes: 10               # how long a text stays in memory for its next windows
```

The settings are the entry `reader` of the `configuration` worker (or
`III_CONFIG_NAME`) and take effect without a restart.

- **`max_download_bytes`** alone doesn't let larger files through. `web` stops
  at its own `max_response_bytes`, 5 MiB unless you raise it. The smaller of
  the two decides, and the message of a refused file names it.
- **Links with a query** (`?…`) don't reach the reader unless you set
  `page_reader_allow_query: true` in `web`. The reader then sees every query,
  access tokens in them included.

## What it keeps

Texts stay in memory for `keep_minutes`, at most 64 MiB together, and the
oldest go first. `reader` writes nothing to disk and logs neither links nor
texts. Whoever asks for the same link with the same `accept` and
`accept-language` within that time gets the same text; `fresh=true` reads it
again. Four files are read at a time, and more wait for their turn.

`web`, `pdf` and `document` record what they are asked and what they
answer in iii's traces, links and texts included, unless
`III_DISABLE_TRACE_PAYLOADS=1` is set for them. `reader` never does.

When a text is gone, the next window comes from a new read of the link. If the
file has changed meanwhile, that window doesn't fit the ones before it. If the
link can't be read any more, the window is an error and never a piece of
another text. For that `reader` remembers for a day which links it answered,
only as hashes and in memory.
