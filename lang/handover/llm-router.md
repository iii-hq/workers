# llm-router

## Reading an own channel for a limited time
What for: `router::chat` hands a place to write to the provider and reads it, with a limit on silence and an end when the
caller goes. `channel()` makes one, but a function that goes on by itself can not have its reader ("belongs to this call"), and
a `spawn` is waited for, so a silent provider would hold the chat. Wanted:

    c.reader.take(300000) ?> { Some(f) => .., None => .. }
    c.reader.close()

Meanwhile: `src/pipe.iii`, with an internal function `router::read_pipe` and bells. Closing reaches the writer one frame late.

## The refusal of `joins` without `for ()`
`joins` without `for ()` is refused with a message that does not name `for ()`.

## Facts on a span
What for: `gen_ai.request.model`, `gen_ai.usage.input_tokens`, `error.type`, `iii.tag.outcome`, and the state of the span.

    trace.set("gen_ai.request.model", model)

Meanwhile: not written.

## `env(name)` with a name known only when it runs
What for: a provider declares the name of its variable (`credential_env_var`).
Needed: `env(name)` with a list of patterns of the names it may read. Meanwhile: 14 names in `key_in_environment`.

## An error with a code known only when it runs
What for: codes of the provider go to the caller unchanged, also those of other people's providers.

    throw Failure { code: e.code, message: e.message }

Meanwhile: `coded()` knows ours, the rest is `invocation_failed` with "code: text".

## Smaller ones
- Own functions with a type between `<>` are refused at the call.
