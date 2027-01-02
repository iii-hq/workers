# http

Each point: what it is for, the smallest example, what stands in for it now.

1. **Delivering an event oneself** (`on_observation_deliver` in the SDK). One request is one call of `http::on-request`, and
   the worker chooses the one observer and gives back what its target answers.
   `export event on_request(..) for (..) delivers (call, observers) => { .. return observers[0].call(input) }`.
   Now: the event has `if false`, and `deliver.iii` calls the one observer with `through`. `target_of` still reads
   `engine::observers::list` for the filters. Lost: a call of `http::on-request` in the trace, around the middleware.
2. **A place from two settings, or a range of ports.** `resource Door = port(setting "host", setting "port")`, and
   `port("0.0.0.0:3111-3999")` with `Door.listen(3112)`. Now: `open_door` in `door.iii` throws `LISTEN_FAILED`. `port_up_to`
   does nothing.
3. **A place that moves while the worker runs**, for a changed `port`. Now: an error in `last_reload_error`.
4. **Listening with HTTP/2** (the original answers it where a client starts with it). Nothing stands for it.
5. **Streams of bytes beside texts.** A target writes `{"type":"set_status"}` as a text and the body as bytes.
   `Stream<T>` makes no difference between the two, and a `Sink` sends only text. Now: `channels.iii` opens the channels of
   the engine as WebSockets by itself. Wanted: `enum Part { Text(String), Raw(Bytes) }` in `Stream<Part>` and
   `Sink<Part>`, and `pipe()` for a new one.
6. **The first of several that wait, and giving up a call.** `first { call(..), c.read(..), sleep(ms) }`, where the others
   end. Now: the call runs on by itself and closes the channel to wake who reads it. The target of a client that went away
   is not stopped.
7. **Spans and counters of one's own**: a span with a name for each request, and `iii.http.requests`.
8. **A function id in the type of an argument** (`PayloadFunctionRef` in the SDK), so that the engine checks
   `middleware_function_ids` against the tier of who observes.
9. **`Connection.peek()`**: whether the other side is still there, without taking what it sent. Now: `is_there` waits for a
   text that nobody sends.
10. **`Bytes ^ Bytes`**, for the mask of each WebSocket frame. Now: byte by byte in `unmasked`, slow for large messages.
11. **`why` in the message of `Unreachable` and `Disconnected`.** `Err(e) => e.message` is only the name of the error.
12. **The id of the settings' own function.** `http::on-config-change` is taken by the language, so a worker can not answer
    `{ ok: true }` there, nor run something after the settings were read. Wanted: `config { .. } changed => { .. }`.
13. **Resources for tests only.** A test that connects to its own worker needs a `tcp` resource, which the real worker then
    has too. Now: `tests/wires` is a worker of its own with links to the same files. Wanted: `test resource Self = tcp(..)`.
14. **Defaults in a type**, such as `type Hook = { port: Int = 3112 }`. Now they are optional, and the schema does not say
    the default.
