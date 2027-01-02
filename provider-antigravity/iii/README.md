# provider-antigravity, in iii

The `provider-antigravity` worker written in the iii language, with the functions, events, settings, texts and registration token
of the Rust worker in the folder above, which stays the one that is released.

**It cannot answer yet.** iii cannot run another program, and this worker is there to run `agy`. Each turn ends with
`provider-antigravity in iii can not run the Antigravity CLI yet`. Do not put it in the place of the Rust worker.

```bash
./build.sh      # copies the page to dist/ and builds
iiic test .     # its own tests
```

What is NOT there yet:

- Everything that runs `agy`: turns, the list of models (only `antigravity/default` is registered), its version, the quota, and
  who is signed in. What it is asked, what its answers mean and what the router is told are written and tested with texts, but
  never with an `agy`. Only the functions in `src/programs.iii` are missing.
- Signing in through `accounts::sign_in::*`: it needs a hidden terminal, and that part is not written. `sign_in` is empty in
  `accounts::describe` and `accounts::list`, `start` answers `not_supported`, and the other three answer `gone`.
- The MCP server for the functions of the caller (`mcp-stub`) answers as it should, but cannot read its input yet.
- A turn that is going on when the worker stops is not ended with `antigravity provider is shutting down`.
- `accounts::sign_in::*` can be observed like other functions. In the Rust worker they cannot, as an observer would see codes.

What differs:

- The folder of a turn has a longer random name.
- An abort and a router that is gone are noticed within a quarter of a second, and not at once.
- On a computer without `/proc`, its name comes from `HOSTNAME`.
- It has no `--manifest` and no `--config`.
