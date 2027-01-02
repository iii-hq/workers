# provider-base

What the model providers share, as a worker that they call. A provider says what is its own in a `Dialect` and hands over the
writer of the router. One call answers a chat, and no token passes through the provider.

- `chat`, `stop`: a chat in chat completions, streamed to the router's `writer_ref`
- `join`, `on_ready`: registers a provider with `llm-router`, again each time that the router starts
- `look`, `offer`: what a service lists as its models, and the list that the router gets
- `send`, `ask`: one request to the service, with the provider's key and address
- `prompt`: the messages and tools as the service gets them, to count them
- `place_of`: where the router's configuration says that the provider is

All requests go through `http-client`.

## Tests

    iiic test .
    cd tests/rust && III_ENGINE_BIN=.. III_STATE_BIN=.. III_E2E_REQUIRE=1 cargo test    # build the workers first, with `iiic build`

`tests/rust` runs the integration tests of the Rust providers, unchanged, against the ones in iii. `examples/streaming.rs`
there measures streaming through a provider of either kind: `streaming rust <folder of the programs>` or `streaming iii`.
