# rbac-proxy, in iii

The `rbac-proxy` worker written in the iii language: the same rules, messages, close codes, hooks and settings as the Rust
worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .              # its own tests
iiic test tests/wires    # a worker, the proxy and an engine that is none
```

`src/serve.iii` and `src/sockets.iii` are copies of those in `http/iii`.

What differs:

- **Where it listens** is fixed when the worker is added. On `127.0.0.1` it takes `port` of the settings. For any other
  `host`, `RBAC_PROXY_LISTEN` says it too (`0.0.0.0:49200` by default). When the settings ask for another place, the worker
  does not start, and says so.
- A changed `host`, `port` or `engine_url` needs a restart. With a new `host` or `port` the last configuration stays in
  force as a whole. With a new `engine_url` new connections are closed with 1011 until then.
- The schema in the configuration worker takes any JSON as a rule of `expose_functions` and `expose_endpoints`. The proxy
  checks them itself: with a wrong one it does not start, and a reload keeps the last good configuration.
- The answer to a discovery call is filtered by what the answer says it is, and not only by the id of the call. Two calls
  with one id can not get one of their lists through unfiltered.
- A `null` in a grant of the auth function or of `loopback_auth` refuses the session, as before, with another text.
- A client has 10 seconds for its first byte and 10 more for the rest of its head.
- A whole number in a message that is larger than 9223372036854775807 comes out as a number with a fraction.

What is NOT there yet:

- `--instance` and `RBAC_PROXY_INSTANCE`: the worker refuses to start with them, so there is one proxy for each engine and
  namespace. What the other one needs to see that its name is taken is not there either.
- `rbac-proxy::on-config-change` is the function that the language makes: it answers `null`, without `applied_config`,
  `bound_host`, `bound_port` and `registration_namespace: true`. Who pins sessions to a namespace and asks for that last one
  refuses this proxy, though it does pin them.
- `--config` and `--manifest`. With `--config` the worker does not start.
- Loading again at once when its observer of the configuration becomes active: a change in the moment of the start waits for
  the next one.
