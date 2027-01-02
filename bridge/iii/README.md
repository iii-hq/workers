# bridge, in iii

The `bridge` worker written in the iii language: `bridge.invoke`, `bridge.invoke_async`, the `forward` and `expose` entries,
their errors, defaults and settings are those of the Rust worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .              # its own tests
iiic test tests/wires --orders=1               # the bridge and an engine that is none
python3 ../../scripts/beside/calls.py bridge   # two engines, with this bridge and with the one in Rust between them
```

`src/link.iii` holds the socket to the other engine. `BRIDGE_HOSTS` can name the engines that it may reach, which is every one without it.

What differs:

- At the other engine the bridge is `bridge:<8 digits>`, where the Rust worker is `<host>:<process id>`.
- A missing `function_id` is `deserialization_error`, as before. A `function_id` or `timeout_ms` of the wrong kind is refused
  with the error that iii has for such arguments.
- A failure of an exposed function keeps its `code` and `message`, and not its `stacktrace`.
- A call of an `expose` entry goes on in the trace of the other engine. A call of `forward` or `bridge.invoke` starts a new one there.
- A call with a `timeout_ms` of 0 always ends without an answer. In Rust a quick answer can still be in time.

What is NOT there yet:

- `bridge::on-config-change` is the function that the language makes: it answers `null` and not `{ ok: true }`.
- `--manifest`.
