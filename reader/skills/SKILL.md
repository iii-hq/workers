---
name: reader
description: >-
  Lets web::fetch read PDFs and office files. Read it when web::fetch answers with reader_error, a timeout that says
  the read goes on, or a page_reader: true answer you want to read to its end.
---

# reader

The reader worker stands behind `web::fetch`. When `page_reader: reader` is set
in web's settings, `web::fetch` with `format: "markdown"` or `"text"` asks the
reader about a link first. The reader finds out what the link is by its bytes,
and has the `pdf` or `document` worker read it. Web pages, images, plain text
and JSON are passed back to `web`.

There is nothing to call for a read: use `web::fetch` as always. The answer
carries `page_reader: true` and a `reader` object when the text came from here.

## When to Use

- `web::fetch` answered `error: "timeout"` and says that the read goes on: call
  it again with the same url. It joins the read, nothing starts over.
- The answer has a `next_offset`: pass it as `offset` for the next window. Start
  with `offset: 0`.
- `reader.complete` is `false`: `reader.warnings` says what is missing, such as
  the pages of a PDF that need OCR. Say so instead of treating the text as whole.
- `reader_error.error` is `worker_missing`: tell the person which worker to
  add. The message names the command.
- `reader_error.error` is `too_large`: the message names the setting that would
  let the file through.
- A link may have changed since you read it: pass `fresh: true` once.

## Boundaries

- Never call `reader::web::fetch`; it is for `web` alone.
- For a file on disk or in memory, use `pdf` or `document` directly.
- It signs in nowhere. A link that needs one fails with `sign_in_required`.
- It doesn't do OCR. `document::ocr` does, for a file you have.
- It doesn't run a page's scripts.

## Functions

- `reader::status` — which kinds of links can be read now, and what is missing
  for the others.
