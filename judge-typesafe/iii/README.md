# judge-typesafe in iii

The same functions, fields, settings, retries, limits and page as the Rust worker, from `src/`. Files that another judge also
has are copies: change them in all of them. `build.sh` builds the page first. No request was made to TypeSafe, and no engine ran it:
only its own tests did.

## What differs
- HTTP/1.1 over TLS, and a connection for each request. Cancelling counts within about 100 ms; while a connection is being
  made it can take up to 10 s.
- When one evaluation fails, the others stop the same way.
- The size limit counts the spaces of a `state` that came with some.
- The key is not wiped from memory after use, because a text can not be.

## Requests that are none
A request that does not fit its schema throws the code `invalid_request`, without quoting it. The original answers
`{"status":"error","code":"invalid_request",..}` as a normal result: `misread` can only throw (gap 1 in `gaps/judge.md`).
The same goes for `timeout_ms: 0`. The schemas do not say `additionalProperties: false`, the largest sizes of lists and maps,
or which kinds of JSON a description may be; the handler checks all of it.

## What is not there yet
- A proxy of the environment (`HTTPS_PROXY`) is not used.
- Dates in `Retry-After` are read in the usual form only (`Wed, 21 Oct 2015 07:28:00 GMT`).
