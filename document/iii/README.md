# document in iii

The functions, settings and texts of `../`. **Of the twelve formats only CSV is converted so far.** What each function does is in
`../README.md`.

## Not there yet

- **Word, PowerPoint, Excel, OpenDocument, RTF, EPUB and PDF.** The original reads them with the library `anydoc`, about 17000
  lines of Rust beside this worker, and PDFs with another library. iii can use neither, can not unpack ZIP parts and can not read
  XML. `document::to-markdown`, `document::extract-assets` and `document::ocr` of an office document end with
  `.. failed: format_unavailable: ..`. `src/convert.iii` is the one place where the formats come in.
- `document::detect` names all formats, but says `convertible: true` only for CSV, and `has_assets` is always false. The original
  says what its library can do.
- A ZIP package is told by its stored part `mimetype` or by the usual names of its parts. What the original reads besides, the
  packed content types and the manifest of a package without `mimetype`, needs unpacking. Then the ending of the name decides.
  ZIP64 is not read.
- The command line: `--config` with a first configuration in YAML, `--url` and `--manifest`.

## What is there

Loading with `fs_scope` and the limits, detection, CSV as the original writes it, and `document::ocr` for pictures and for PDFs,
with the old browser, the check of the model and the cache. The keys of the cache are the same.

## What differs

- The original checks, measures and reads a file through one open handle. Here each step names the file by its real path, and the
  path is looked up again after the read. Somebody who can write in the folders of a session could still swap a file for a link and
  back between two steps.
- Errors of files and of base64 have the words of iii: `NoFile`, `Denied`, `Invalid symbol`.
- A limit of 0 that must be at least 1 is refused by the schema of the settings, without the explanation of the original.
- There is no function `document::on-config-change`: a change of the settings holds from the next call.

Checked and tested with `iiic` only, with stand-ins for `browser`, `llm-router` and `state`. It has not run with an engine, and its
CSV was not compared with what the original prints for the same files.
