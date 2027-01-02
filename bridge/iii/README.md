# bridge, in iii

The `bridge` worker written in the iii language: `bridge.invoke`, `bridge.invoke_async`, the `forward` and `expose` entries,
their errors, defaults and settings are those of the Rust worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .              # its own tests
iiic test tests/wires    # the bridge and an engine that is none
```

`src/serve.iii` and `src/sockets.iii` are copies of those in `http/iii`. `src/link.iii` is the second connection to an
engine, which the language does not have.

What differs:

- The functions of `forward` belong to a worker `bridge-here:<8 digits>` of this engine, and not to `bridge`: they are on a
  connection of their own, because a function in iii can not take arguments of any shape.
- At the other engine the bridge is `bridge-there:<8 digits>`, where the Rust worker is `<host>:<process id>`.
- Another `url` takes a restart. Until then the whole last configuration stays, and the log says so.
- A missing `function_id` is `deserialization_error`, as before. A `function_id` or `timeout_ms` of the wrong kind is refused
  with the error that iii has for such arguments.
- A failure of an exposed function keeps its `code` and `message`, and not its `stacktrace`.
- The traces of the two engines are not connected: the calls of `forward` and `expose` start a new one.

What is NOT there yet:

- `bridge::on-config-change` is the function that the language makes: it answers `null` and not `{ ok: true }`.
- `--config` and `--manifest`. With `--config` the worker does not start.
- Messages beyond what one WebSocket frame may hold (16 MiB), for which the Rust SDK has channels.
