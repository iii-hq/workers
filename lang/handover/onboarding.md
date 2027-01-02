# onboarding: what the language lacks

1. **An HTTP client.** For one POST with a deadline, no redirect followed. Meanwhile `sent`, `read_answer` and `unchunked` in
   `src/signup.iii` (35 lines). Needed: `List.post(url, headers:, body:, within:, redirects: false)` that gives status, headers and body.
2. **A URL as a place**: `tls(env "III_LEARN_III_SIGNUP_URL", "https://iii.dev:443")` holds only when the port is written. Without one
   the usual port of `https` and `http` should count. And the same variable is needed for `tls` and `tcp`, by its scheme.
3. **A stand-in for a function of another worker in a test**: `with state::get = (scope, key) => kept` says "nobody has a function
   `state::get`" when that worker isn't in the folder beside this one. Meanwhile the tests stop before the calls.
4. **Hot reload of embedded files** while one works on a page.
5. An object with a key that is known only at run time needs a `Map` with a type: `{ [key]: value }` would do.
