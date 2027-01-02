# provider-opencode-go in iii

The functions of the worker in Rust beside it, with the same fields, errors, limits and registration token, so it can take its
place. What all providers share is in [`provider-base`](../../provider-base/iii), which it calls. What is here is this
provider's own: its models and prices, its address, and its words for a level of thinking.

The integration tests of the Rust worker run against this one: see `provider-base/iii/tests/rust`.

## What differs

- It connects to nothing itself. `HTTP_CLIENT_REACHES` of `http-client` can name the machines that all providers may reach.
- Redirects are not followed, and the service is asked with HTTP/1.1.

## Not there yet

- `count_tokens` is not registered, because iii can not read this vocabulary yet. Callers estimate, as they do for a provider
  without it.
