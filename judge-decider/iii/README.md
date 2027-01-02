# judge-decider in iii

**This worker can not judge yet.** llama.cpp can not be called from iii, so no model is loaded: `judge-decider::evaluate` and
`judge-decider::models::list` answer `provider_unavailable` with the reason, and nothing is ever made up. What is missing stands in
`src/llama.iii`, in `load_models` and `forward`, and in `gaps/judge-decider.md`.

What is there, with tests: the settings, the page, the functions with their checks, limits, deadlines and cancelling, the life of
the model (one load for all, released after 10 idle minutes, tried again after 30 s, kept while the hub selects this judge),
the prompts, and the way from scores to answers.

## What differs
- `threads` is 8 unless it is set. The original takes the number of cores when that is lower.
- `III_DECIDER_GGUF` only from the environment, not as flags. They are not read yet.
- The model card says 255 options. The original counts the labels that are one token.

## Requests that are none
A request that does not fit its schema throws the code `invalid_request`, without quoting it. The original answers
`{"status":"error","code":"invalid_request",..}` as a normal result: `misread` can only throw (gap 1 in `gaps/judge.md`).
The same goes for `timeout_ms: 0`. The schemas do not say `additionalProperties: false`, the largest sizes of lists and maps,
or which kinds of JSON a description may be; the handler checks all of it.

## The page
`dist/` holds empty stand-ins, because `../ui/dist` was not built here. `build.sh` builds the real page and puts it there.
