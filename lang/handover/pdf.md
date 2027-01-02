# Gaps met by `pdf`

## 1. The worker `pdf-read`, in Rust

`pdf-inspector` 0.1.8 (82582 lines) with `lopdf` is the whole work of this worker, and nothing for iii. It becomes a worker with
six functions, called only from `src/engine.iii`. It opens no file and knows no settings.

All functions take `{ pdf: base64, options: {..} }`, count pages from 1 in both directions, and are `internal`. **Nobody should be
able to observe them**: `options.password` is a secret, and `pdf` is the document. A document that can not be read fails with the code
`pdf-read::unreadable` and the text of the library as it is (`pdf` looks for `encrypt` in it). `null` in an option is as if it was missing.

`detection` is `{ sample_pages, min_text_ops_per_page, text_page_ratio_threshold }`; `sample_pages: 0` is `ScanStrategy::Full`.

| Function | `options` | Answer | Library |
|---|---|---|---|
| `pdf-read::detect` | `detection`, `password?` | `document_type`, `confidence`, `page_count`, `pages_sampled?`, `pages_with_text?`, `pages_needing_ocr`, `ocr_reasons: [{ page, reasons }]`, `ocr_recommended?`, `title?`, `has_encoding_issues?` | without a password `detect_pdf_type_mem_with_config`; with one `process_pdf_mem_with_options` and `DetectOnly`, which leaves out the counters |
| `pdf-read::markdown` | `detection`, `password?`, `pages?`, `profile`, `include_images`, `strip_headers_footers` | `document_type`, `markdown?`, `page_count`, `pages_with_tables`, `pages_with_columns`, `pages_needing_ocr`, `ocr_reasons`, `has_encoding_issues` | `process_pdf_mem_with_options`, `Full` |
| `pdf-read::pages` | `pages?` | `[{ page, markdown, needs_ocr, ocr_reason? }]` | `extract_pages_markdown_mem`, which counts from 0 |
| `pdf-read::text` | none | the text | `extractor::extract_text_mem` |
| `pdf-read::items` | `pages?`, `most` (0 is all) | `{ items, total_count }`; an item as in `Item` of `src/places.iii` | `extractor::extract_text_with_positions_mem_pages` |
| `pdf-read::regions` | `regions: [{ page, boxes: [[x1, y1, x2, y2]] }]`, `mode: text or table` | `[{ page, regions: [{ text, needs_ocr, ocr_reason? }] }]` | `extract_text_in_regions_mem`, `extract_tables_in_regions_mem`, which count from 0 |

It also has to bring the CJK CMaps and set `PDF_INSPECTOR_BCMAPS_DIR` before it starts threads, as `../src/cmaps.rs` does. Without
them some Chinese, Japanese and Korean documents come out empty and nobody says so. `document` needs `pdf-read::markdown` as well.

## 2. Bytes to another worker

The document goes as base64 in the call, up to `max_input_bytes` (256 MiB by default). If a message of the mesh may not be that big,
a stream of bytes to a function that is called by its id is needed, or a temporary file that only the two can read.
