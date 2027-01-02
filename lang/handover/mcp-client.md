# mcp-client

2. **Functions that come and go while the program runs**, with a schema, a description and metadata that only the running
   program knows, and any JSON as input: `const f = offer(..)`, `f.stop()`. Now: `mesh.iii` (170 lines) speaks the protocol.
3. **`observable: false` on an export, and `caller()` that says whether an observer called** (`activation.observer_id`). Access
   to managed entries depends on it: an observer may not act for the worker it observes. Now: 13 functions over `mesh.iii`.
4. **Where a name leads, before connecting.** `connect("m:443", only: public)` or `lookup(name): String[]`. A sign-in document
   can name any host, and this worker must not even knock at one in the local network. Now: the address of the other side
   is checked after the connection stands, and nothing is sent before.
5. **A failure as a value.** In `f() ?> { Err(Silent) => .., Err(e) => classify(e) }` `e` is only code and message, so who wants
   to look at its fields twice writes an arm for each variant. Now: `tried` in `servers.iii`.
6. **`throws A | B`, and a variant of `B` that is handled still counts as thrown:**
   `fn f() throws A { g() ?> { Ok(_) => {}, Err(SomeB) => {}, Err(e) => throw e } }` with `fn g() throws A | B` and one variant in `B`
   asks for `throws A | B`. Now: `g` answers a variant of its result.
7. **Two constants of one name in two files are no error.** `const X = 500` in `a.iii` and `const X = 50` in `b.iii`: `check` is
   silent, and one of them counts. That is a fault of the compiler.
8. **`uptime()` is a large number in a test and a small one in a program.** A deadline that is a constant is long past in the
   one and far away in the other. A word in `learn` would do.
9. IDNA for host names, and a hook for log lines, to take secrets out of those that the language writes.
10. `config` with a default for a `Map`.
11. HTTP/2 and gzip for outgoing requests.
Needed of shell: `shell::program::open` with `clear_env: true`, so that a program gets only what `env` names. Now: `ONLY_THESE` in
`src/programs.iii` runs `/bin/sh`, which unsets the others. On Windows there is none.
Needed of shell, or to be decided: an entry that names `PATH`, `HOME` or `NODE_OPTIONS` in its `env` is refused with `S210`, where the Rust
worker passes them on. Nothing is built around that refusal.
