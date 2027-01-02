# llm-router in iii

The same functions, with the same fields, error codes, limits, settings and events, as the worker in Rust beside it. It keeps
the same things under the same keys (`configuration`, `state`, `secrets`), so it can take its place.

```bash
sh build.sh     # needs `iiic`, and builds the pages of ../ui when they are missing
iiic test .     # its own tests
```

## What differs

- `router::read_pipe` is new and internal. The router reads what a provider writes through it. Only who knows the key of the
  pipe, which is random and lives as long as one answer, can write there.
- When the caller of `router::chat` goes away, the provider hears it one frame later.
- `router::ready` goes to every observer again when a new one joins, and not to the new one alone. Providers register again
  then, which changes nothing.
- The keys in the environment are read from a fixed list of 14 names: those that the providers of this repository declare.
  A provider of somebody else needs its key in the settings or in `secrets`. The list is `key_in_environment` in `src/secrets.iii`.
- An error of a provider whose code the router does not know comes as `invocation_failed`, with the code before its text.
- `router::embed` also takes the next provider when one fails with the code `provider/not_configured`. The other one looks
  only at the text.
- The schemas say `object` for `inputs` of a model and for `error_details` of a message. What is in them is read and kept as before.

## Not there yet

- **Nobody can say here that a function is not to be observed.** `router::provider::register`, `router::provider::resolve`,
  `router::provider::update_credential` and `router::models::reconcile` carry registration tokens and keys. The worker in Rust
  registers them as unobservable. Here an observer that may follow these functions sees them. Until that is there, allow
  observers of `router::provider::*` to nobody that may not see the keys.
- The facts on the spans (`gen_ai.*`, `error.type`, `iii.tag.outcome`). Calls are traced, without them.
