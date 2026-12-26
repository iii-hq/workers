# writing

One small model writes the short texts of a whole iii project. Today that is a title for any text; any worker can ask for one, without a conversation and without choosing a model.

## Install

```bash
iii call compose::add worker=writing
```

It needs `llm-router` with at least one provider that is signed in.

## Quickstart

```bash
iii call writing::title kind=note text="Call the dentist on Monday, the crown on the left side came off again"
```

```json
{ "title": "Dentist for loose crown", "model": "openai-codex::codex/gpt-6-luna" }
```

## Functions

| Function | Input | What it does |
|---|---|---|
| `writing::title` | `{ kind, text }` | Writes a title: one line of at most 60 characters, never empty, in the language of the text. Returns `{ title, model }` |
| `writing::on-config-change` | the `configuration::on-updated` event | Internal: reads the settings again |

`kind` says what the text is, as one short lowercase word such as `capture`, `note` or `email`. It goes into the prompt; there is no list of allowed kinds. A text over 8,000 characters keeps its start and its end.

The worker stores nothing and changes nothing, so a call can be repeated. One call takes up to 100 seconds, so give it a timeout of 120 seconds and don't make a person wait for it.

### Errors

The error's `code` says what to do:

| Code | Meaning | What to do |
|---|---|---|
| `writing/no_model` | Nothing could write now: no model is set up, a provider is down, a limit is used up, it took too long, or every model ran out of output tokens | Try again later, a limited number of times |
| `writing/bad_answer` | A model answered twice, without a usable title | Keep your own title |
| `writing/invalid_request` | `text` is empty or `kind` is malformed | Fix the call |

While the worker is stopped, the engine answers `function_not_found`. Treat it like `writing/no_model`.

## Which model writes

1. `model`, when you chose one.
2. The models of `fallback_models`, in order, as far as the router lists them for a provider that is running and has its key or a sign-in of its own. For a model several providers have, one with its own sign-in (a subscription) goes before one paid by an API key.

Nobody else is asked. The standard order ends with `default`, the default model of every such provider; leave it out, and only what you list gets a text. With an empty `fallback_models` only `model` does, for example to keep every text on a local model. When the router can't list its models, only `model` and the entries that name a default can be asked.

At most six models are asked for one title, each for at most 40 seconds per answer; a slower one is ended with `router::abort`, so that it doesn't go on costing. If that call fails, the model may still be writing, so nobody else is asked and the call ends with `writing/no_model`. Otherwise the next one is asked when a model fails, takes too long or runs out of output tokens. A model that answers without a title is asked once more, and then the call ends with `writing/bad_answer`.

The default order is GPT-6 Luna, Claude Haiku 5.5, Composer 2.5, Big Pickle, Antigravity's default model, then every provider's default model. It is a list of preferences: a model the router doesn't have is skipped.

## Configuration

The settings are the worker's entry in the `configuration` worker. The ADE has no form for them yet: change them with `configuration::set`, or in the entry's YAML file under `./config`. A change applies to the next call. A field that doesn't exist is refused, so that a misspelled one can't leave a default in place.

| Field | Default | Meaning |
|---|---|---|
| `model` | `null` | The model that writes, as `provider::model`, or any other entry `fallback_models` can have. Empty follows the fallback order |
| `thinking` | `low` | `default` (the model's own), `minimal`, `low`, `medium`, `high` or `xhigh` |
| `fallback_models` | see above | `gpt-6-luna` is that model from any provider, `openai-codex::gpt-6-luna` from this one only, `antigravity::default` a provider's default model, `default` that of every provider. `[]` turns the fallback off |
| `title_instructions` | empty | Your own rules for titles, such as "Always in English". They win over the built-in ones |

## Privacy

The text goes to the provider of each model that is asked, through `llm-router`, and to no provider outside `model` and `fallback_models`. This worker keeps it out of its own logs, errors and traces. It can't do that for the others: the worker that calls it, `llm-router` and the provider's worker record their calls in traces with the text, unless they run with `III_DISABLE_TRACE_PAYLOADS=1`.

## License

Apache-2.0. The title rules and the fallback order are adapted from T3 Code (MIT); see [NOTICE](https://github.com/iii-hq/workers/blob/main/writing/NOTICE).
