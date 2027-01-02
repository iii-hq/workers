# llm-router in iii

The same functions, with the same fields, error codes, limits, settings and events, as the worker in Rust beside it. It keeps
the same things under the same keys (`configuration`, `state`, `secrets`), so it can take its place.

```bash
sh build.sh     # needs `iiic`, and builds the pages of ../ui when they are missing
iiic test .     # its own tests
```

## What differs

- A router that starts while an older one is still connected did not reach every observer with `router::on-ready` in a trial. Whether the
  Rust worker does there was not tried.
- A provider belongs to the worker that registered it, by the name that the engine gives for who calls. A worker that asks for
  another one, as `provider-base` does, says for whom with `for_worker`. Such a provider needs no registration token, and none
  is kept. One that brings its token goes on as before, and `by_name` in the answer of `router::provider::register` tells them apart.
- `router::read_pipe` is new and internal. The router reads what a provider writes through it. Only who knows the key of the
  pipe, which is random and lives as long as one answer, can write there.
- When the caller of `router::chat` goes away, the provider hears it one frame later.
- The keys in the environment are read from a fixed list of 14 names: those that the providers of this repository declare.
  A provider of somebody else needs its key in the settings or in `secrets`. The list is `key_in_environment` in `src/secrets.iii`.
- An error of a provider whose code the router does not know comes as `invocation_failed`, with the code before its text.
- `router::embed` also takes the next provider when one fails with the code `provider/not_configured`. The other one looks
  only at the text.
- The schemas say `object` for `inputs` of a model and for `error_details` of a message. What is in them is read and kept as before.

The integration tests of the Rust worker run against this one too, as they are:

```bash
cd tests/rust && III_ENGINE_BIN=.. III_STATE_BIN=.. cargo test
```

One of them can not pass: `resolve_precedence_config_over_env_over_none` sets a variable in its own process, where the Rust router runs,
and this one is a program of its own.

`a_talk_goes_to_the_provider_it_names_and_to_no_other` does not wait until its provider is registered. On a busy machine it fails now and
then, with either router: 4 of 18 runs each, six at a time.
