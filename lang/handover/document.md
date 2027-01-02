# document

Eleven of twelve formats are missing. Detection, CSV, the limits and OCR of pictures and PDFs are written.

## XML (blocks the same formats)

A tree of elements with resolved namespaces, attributes and text in their order, with limits for depth (256) and number of nodes
(2000000), and without entities from outside.

```iii
const root = bytes.xml()    // Element?: root.ns, root.name, root.attr(ns, "val"), root.children
```

## The library itself, which is work and not a gap

`document/vendor/anydoc` has about 17000 lines: one reader for each format, one model and one markdown writer. RTF, DOC and PPT need
nothing that iii lacks. The others need XML, and XLS and XLSX also a part of `calamine`. PDF needs `pdf-inspector`. Somebody has to decide
whether all that is written in iii, or whether a worker in Rust does the converting and this one calls it. Meanwhile `not_read` in
`src/convert.iii` throws `format_unavailable`.

## An open file (a check that is not as strong as the original)

The original opens a file once, and asks the handle for its kind and size and reads from it. In iii each of `info` and `read_part`
looks up the path again, so a file can be swapped for a link after `fs_scope` was checked.

```iii
using f = Disk.at(path).real().open() then f.close()
f.info(); f.read_part(0, most + 1)
```

Meanwhile `read_file` in `src/source.iii` looks up the real path again after the read, and refuses when it has changed.

## Smaller things

- `with browser::screenshot = ..` in a test needs that worker in a folder beside this one. For a worker that is called by `call(..)`
  because it may be missing, the test can not stand in for it. The tests of `document::ocr` as a whole ran in a folder for trying.
