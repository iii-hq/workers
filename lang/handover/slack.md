# slack

Nothing of this stops the worker. Each point: what it is for, the smallest example, what stands in for it now.

1. **The rest of the arguments, with the known ones in the schema.** `slack::chat::post-message` hands on every argument of
   Slack's that it does not know. `all input: Json` takes them, but then the schema says nothing of `channel` and the others, which
   an agent needs. Wanted: `type Post = { channel: String, ..rest: Map<String, Json> }`. Now: unknown ones are refused, and
   `slack::call` takes them.
2. **A type with known fields and any others**, for answers: `type SlackAnswer = { ok: Bool, ..more: Map<String, Json> }`.
   Now: `Json`, and the schema says nothing.
3. **`observe(.., to: f)` refuses an `f` that reads a stream**, and a route wants its `request_body`. Now: `hand_in_event` and
   `hand_in_click` pass the request on with one more call.
4. **The bytes of a request body as they came**, for a signature. `request_body: Stream<Bytes>` wants base64. Now:
   `Stream<String>` joined. A piece that starts with `"` is read as JSON, which matters only for a body of more than one piece:
   its signature is then refused.
5. **`String.json()` is None for what is no JSON.** `"<html>".json()` is `Some`, and the call stops at the first look into it.
   Now: `is_json` in `json.iii`.
6. **`why` in the message of `Unreachable` and `Disconnected`.** `Err(e) => e.message` is only the name. Now: each case by hand.
7. **The error as the enum it is.** In `Err(e)` after the other cases, `e` can be thrown and not kept in a record.
8. **`${NAME}` in the settings from the worker's own environment**, when the engine has none. Now: the start fails.
9. (Solved: `changed`.)
10. **The first of several that wait.** `first { task.join(), sleep(ms) }`. Now: `carried_out` in `approvals.iii` asks a resource
    each 400 ms, and the WebSocket looks up each second.
11. **All ports of one machine in `tcp`**, `tcp("localhost:*")`. Now: one port, or `SLACK_PLAIN_HOSTS`.
12. (Solved: `with other::thing` in a test.)
