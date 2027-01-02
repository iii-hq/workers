# provider-base

What the model providers share, as a worker that they call. A provider says what is its own in a `Dialect` and hands over the
writer of the router. One call answers a chat, and no token passes through the provider.

- `chat`, `stop`: a chat in Chat Completions, Responses, Anthropic's Messages or Google's Interactions, as the dialect or the end of the address says, streamed to the router's `writer_ref`
- `join`, `on_ready`: registers a provider with `llm-router`, again each time that the router starts
- `look`, `offer`: what a service lists as its models, and the list that the router gets
- `send`, `ask`: one request to the service, with the provider's key and address
- `prompt`, `prompt_items`: the messages and tools as Chat Completions and Responses get them, to count them
- `gpt_tokens`: how many tokens a prompt has for a GPT, counted here with `tokenizer`
- `vectors`: texts as vectors, on the `embeddings` route
- `live`: a WebSocket beside the address, with the provider's key
- `refuse`, `on_refused`: a chat that a provider ends itself, and the event of each one that a service refused
- `place_of`: where the router's configuration says that the provider is

It sends all requests of the providers. `PROVIDER_HOSTS` can name the machines that they may go to.

## Tests

    iiic test .
    cd tests/rust && III_ENGINE_BIN=.. III_STATE_BIN=.. III_E2E_REQUIRE=1 cargo test    # build the workers first, with `iiic build`

`tests/rust` runs the integration tests of the Rust providers, unchanged, against the ones in iii. `examples/streaming.rs`
there measures streaming through a provider of either kind: `streaming rust <folder of the programs>` or `streaming iii`.
