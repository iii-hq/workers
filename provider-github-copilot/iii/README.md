# provider-github-copilot in iii

The functions of the worker in Rust beside it, with the same fields, errors, limits and registration token, so it can take its
place. What all providers share is in [`provider-base`](../../provider-base/iii), which it calls. What is here is this
provider's own: the sign-in with GitHub, what a plan has, and the headers that
Copilot wants.

The integration tests of the Rust worker run against this one: see `provider-base/iii/tests/rust`.

## What differs

- It connects to nothing itself. `HTTP_CLIENT_REACHES` of `http-client` can name the machines that all providers may reach.
- Redirects are not followed, and the service is asked with HTTP/1.1.
- A reply of GitHub without a code is not quoted in the error, only the names of its fields are.
- It may read the whole folder `HOME`, for the sign-in of an editor, and writes nothing there.
