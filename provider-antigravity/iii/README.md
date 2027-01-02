# provider-antigravity, in iii

The `provider-antigravity` worker written in the iii language, with the functions, events, settings, texts and registration token
of the Rust worker in the folder above, which stays the one that is released.

[`provider-base`](../../provider-base/iii) joins it to the router and takes its models there.

**It has not run with a real `agy` yet.** `provider-base/iii/tests/rust/tests/antigravity.rs` has the Rust worker and this one do
the same side by side, with the made-up `agy` of the Rust tests: answers, aborts, sign-ins and usage.

```bash
./build.sh      # copies the page to dist/ and builds
iiic test .     # its own tests
```

What is NOT there yet:

- A turn that is going on when the worker stops is not ended with `antigravity provider is shutting down`.

What differs:

- The hidden terminal of a sign-in comes from the program `script` (Linux with util-linux, macOS), in calls that nobody can observe.
  Without `script` a sign-in fails. A second process of this worker on the same computer is not seen, so two sign-ins there can
  get in each other's way.
- Each answer has a folder in `TMPDIR`, where `programs` runs agy. A sealed worker has a `/tmp` of its own, so set `TMPDIR` to a folder that both see when it runs sealed.
- `PATH` and `HOME` are those of the `shell` worker, which lets nobody else set them.
- `agy` runs in the `shell` worker, in calls that nobody can observe. `/bin/sh` takes away every variable that it may not see.
- The MCP server that names the functions of the caller is a small script (`src/mcp-stub.sh`) for `sh` and `awk`, and not this
  program. So it does not run on Windows.
- The folder of a turn has a longer random name.
- An abort and a router that is gone are noticed within a quarter of a second, and not at once.
- On a computer without `/proc`, its name comes from `HOSTNAME`.
- It has no `--manifest` and no `--config`.
