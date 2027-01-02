# bridge

1. **A second engine.** `resource Other = engine(setting "url", "ws://0.0.0.0:49134")`, then `call("a::b", {..}) with { engine: Other }`
   and `offer(f, "id") with { engine: Other }`. Now: `link.iii` (150 lines) speaks the protocol of a worker itself: its name,
   `registerfunction`, calls and their answers, and connecting again. Without traces, `fx` and large messages.
2. **A function that takes any arguments.** `offer(forward, "orders::get", given: { name })` with
   `fn forward(name: String, all input: Json)`, where `input` is what the caller sent. Observers can (`~> (r: Json)`),
   functions can not. Now: those functions are on a connection of their own in `link.iii`. mcp-client and mcp-server need the
   same.
3. **An id that is not `<worker>::<name>`.** `export fn invoke as "bridge.invoke"` becomes `bridge::bridge.invoke`. Now:
   `offer` in `start`. The functions are then not in `interface.json`, and `misread` can not stand at them.
4. **A connection to another `url` while the worker runs** (point 3 of `http.md`).
5. **`stacktrace` of a failure**: `Failure` has `code` and `message`.
6. **Waiting for an answer with an end to it** (point 6 of `http.md`). Now: a `turn` that somebody gives away, and a timer for
   each call that lives as long as its timeout.
