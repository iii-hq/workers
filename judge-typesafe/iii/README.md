# judge-typesafe in iii

The same functions, fields, settings, limits and page as the Rust worker. `judge-base` does what the judges share: requests, retries,
limits, cancelling and error texts. Here is only what TypeSafe has for itself. `build.sh` builds the page first.

`JUDGE_TYPESAFE_URL` in the environment of its process puts another machine in the place of TypeSafe, for tests. No setting and no caller
can. No request was made to TypeSafe: the tests of the Rust worker run against it in `judge-base/iii/tests/rust`, with a server of their own.

## What differs
- A request that does not fit its schema, such as `timeout_ms: 0`, throws the code `invalid_request` without quoting it. The Rust
  worker answers `{"status":"error","code":"invalid_request",..}` as a normal result
- A secret is asked for with each call and not kept. While the secrets worker is away, calls fail with `missing_key`
- The size limit counts the spaces of a `state` that came with some
- Dates in `Retry-After` are read in the usual form only (`Wed, 21 Oct 2015 07:28:00 GMT`)
