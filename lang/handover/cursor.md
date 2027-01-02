# cursor

1. **A place whose port is known only while running.** `resource Loopback = tcp("127.0.0.1:*")` is refused: "does not say which port".
   The Bridge picks its port. Meanwhile `tcp("*")`, and `loopback_url` in `src/http.iii` lets only this machine through, so the
   interface says more than the worker does.
2. **Functions under a second front.** `functions:` gives one front, and this worker has `cursor::*` and `provider::cursor::*`.
   Meanwhile the four of the provider are put there with `offer(..)` when it starts (`src/provider.iii`).
3. **A program that gets only some variables**, needed of `ide`: `shell::program::open` and `run` add to an environment and cannot take
   from it. Wanted: `only_env: ["HOME", "PATH"]`. Meanwhile `sh -c 'exec env -i ${HOME+HOME="$HOME"} .. "$@"'`, which sets nothing new.
4. **A caught error as a value.** `Err(e) => e` is a `Failure` and not the enum, so `src/run.iii` names each variant to hand it on, and
   `text_of` says the text again.
5. A schema for a request with one shape for each `runtime` and one without it: `enum .. by "runtime"` has no variant for "not there".
