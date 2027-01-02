# http, in iii

The `http` worker written in the iii language: the same routes, filters, middleware, timeouts, limits, CORS answers, error
bodies and settings as the Rust worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .              # its own tests
iiic test tests/wires    # those that connect to it
```

`src/serve.iii` (HTTP/1.1) and `src/sockets.iii` (WebSocket) are the same files in each worker with a door of its own.
Change them here and copy them.

What differs:

- **Where it listens** is fixed when the worker is added. On `127.0.0.1` it takes `port` of the settings. For any other
  `host`, the environment says it too: `HTTP_LISTEN` (`0.0.0.0:3111` by default) and `HTTP_WEBHOOK_LISTEN`
  (`0.0.0.0:3112`). When the settings ask for another place, the worker does not start, and says so. It never listens
  where the settings do not ask for it.
- A changed `host` or `port` needs a restart. `http::status` says so in `last_reload_error`, and the old listener goes on.
  The webhook listener can be turned off and on again live.
- A request is stricter to read: one that says its length twice or with two headers, a header that goes on in the next
  line, and a lone line end are `400`. After its first byte a request has 60 seconds for its head, and each part of a body
  has 60 seconds.
- A `content-length` or `transfer-encoding` that a target sets is left out, except `content-length` for a `HEAD`.

What is NOT there yet:

- `port_up_to`: when the port is taken, the worker does not start, and does not try the next one.
- One call of `http::on-request` for each request. The worker calls the target itself, as the http worker and not through
  the observer: the observer's `metadata` does not reach the target, the engine counts no fires, and the trace has no call
  of `http::on-request`.
- The check of `middleware_function_ids` against the iii fx tier of the worker that adds the route.
- The request's own span, its parent span and `baggage`, and the counter `iii.http.requests`. The trace id of a
  `traceparent` goes on.
- A target whose client went away is not told to stop: only its channel ends.
- HTTP/2.
- `http::on-config-change` is the function that the language makes for every worker with settings: it answers `null` and
  not `{ ok: true }`.
- `--config` and `--manifest`.
