# judge in iii

The same functions, fields, settings, mention hook and pages as the Rust worker, from `src/`. `build.sh` builds the page first.

## What differs
- `--provider` and `--mentions` are not there. `JUDGE_PROVIDER` and `JUDGE_MENTIONS` are; with `JUDGE_MENTIONS=false` the hook
  is registered and passes everything through.
- A counter that a judge leaves out and one that it gives as null are the same.
- `unreadable view` in the log comes without the reason.

## Requests that are none
A request that does not fit its schema throws the code `invalid_request`, without quoting it. The original answers
`{"status":"error","code":"invalid_request",..}` as a normal result: `misread` can only throw (gap 1 in `gaps/judge.md`).
The same goes for `timeout_ms: 0`. The schemas do not say `additionalProperties: false`, the largest sizes of lists and maps,
or which kinds of JSON a description may be; the handler checks all of it.

## What is not there yet
- **The judge that a session chose is not seen.** The original reads `iii.judge.provider` from the baggage of the call. iii can
  not read baggage, so the default judge answers, and a session's `off` only counts when the caller sends it as `provider`.
- A harness that refuses an observer with `input` is not asked again without it.
- Whether the runtime puts payloads into traces is not known. The original turns that off with `III_DISABLE_TRACE_PAYLOADS`.
