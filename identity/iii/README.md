# identity, in iii

The `identity` worker written in the iii language: the same 12 functions, event, settings and files as the Rust worker in the
folder above, which stays the one that is released.

What is not there yet:


What differs:

- A change of `data_path` takes effect at the next start.
- A call to a team on another engine goes over a WebSocket that the `http-client` worker holds (`src/engine.iii`). It may go to any
  machine; `HTTP_CLIENT_REACHES` of that worker narrows it. A code of the other side that this
  worker does not know comes back as `invocation_failed`, with that code in its text.
- `identity::team::call` and the events say less in their schemas: the answer is any JSON, and not one of five records.
- An error about a request that does not fit, or a file that does not read, does not say at which place.
- A `team.json` that somebody wrote by hand has to have `members`, `invites`, and `admin` and `machines` of each member. The
  Rust worker always writes them.

```bash
iiic check .
iiic test .
```

## The tests of the Rust worker

Its end-to-end tests start the program by its path, so they run on this one too:

```sh
cargo test --locked --no-run                          # in identity/, builds the tests and the Rust program
cp iii/tests/as_rust.sh target/debug/identity         # in its place: this worker, with http-client; needs III_WORKERS
III_E2E_REQUIRE=1 cargo test --locked --test e2e      # with the III_*_BIN variables that tests/e2e.rs names
```
