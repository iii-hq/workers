---
name: reader
description: >-
  Lets web::fetch read PDFs and office files. Read it when an answer of web::fetch has a `reader` object and you want
  to use its text.
---

# reader

With this worker behind it, `web::fetch` answers the text of a PDF or an office
file. There is nothing to call: use `web::fetch` as always.

## When to Use

- `reader.complete` is `false`: something of the file is missing, and
  `reader.warnings` says what. Tell the person, and don't treat the text as the
  whole file. Pages that need OCR can be read from a file you have, with
  `document::ocr`.

## Boundaries

- It signs in nowhere. If a link needs a sign-in, ask the person for the file.
