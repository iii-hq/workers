# writing

One small model writes the short texts of a whole iii project: a title for any text, and drafts such as a commit message or an email, in your style. It also checks whether an agent's text shows that a goal is reached. Any worker can ask for one, without a conversation and without choosing a model, and can add kinds of text of its own. A draft is only returned; sending it stays your decision.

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

```bash
iii call writing::draft kind=greeting instructions="Two warm sentences to a new colleague" text="Ana joins the team on Monday, she did the maps at her last job"
```

```json
{ "text": "Welcome, Ana! …", "model": "openai-codex::codex/gpt-6-luna" }
```

## Functions

| Function | Input | What it does |
|---|---|---|
| `writing::title` | `{ kind, text, scope?, previous_title? }` | Writes a title: one line of at most 60 characters, never empty. Returns `{ title, model, usage? }` |
| `writing::draft` | `{ kind, text, scope?, instructions?, previous?, change? }` | Writes a draft of a text of this kind. Returns `{ text, model, usage? }` |
| `writing::check` | `{ goal, text, scope? }` | Checks whether the end of an agent's turn shows that a goal is met. Returns `{ met, asks, reason, model, usage? }` |
| `writing::kinds` | `{}` | Lists the kinds of text: `{ kinds: [{ id, label, worker, running, settings }], complete }` |
| `writing::on-config-change` | the `configuration::on-updated` event | Internal: reads the settings again |

`scope` says where a text belongs, as a list from general to specific, such as `["project:prj_1", "repo:owner/name"]`. The names are up to the callers. See [Configuration](#configuration) for what it changes.

`usage` is what the router reported for the call: `input`, `output`, `cache_read`, `cache_write` and `cost_usd`, as far as it knows them, added up over every answer that was read, unusable ones and those of models that failed included. It is left out when nothing was reported, and an error carries none.

The worker stores nothing and changes nothing, so a call can be repeated. One call takes up to 105 seconds, so give it a timeout of 120 seconds.

### Titles

`kind` says what the text to name is, as one short lowercase word such as `capture`, `note` or `email`. It goes into the prompt; there is no list of allowed kinds. Only `chat`, the first message of a chat with an agent, has rules of its own. A text over 8,000 characters keeps its start and its end.

With `previous_title`, the title a conversation has now, `text` is that conversation in USER and ASSISTANT sections. The model is told to keep the title when it still fits, so the answer can be the same one. Of a conversation over 8,000 characters only the end is read.

### Drafts

`kind` says what to write, as the id of a kind. A kind that no running worker brings is refused with `writing/unknown_kind`, unless the call has `instructions` that say what to write. `text` is the material, such as a diff, notes or a conversation; over the limit of the kind, 60,000 characters when it names none, it keeps its start and its end. `instructions` are extra rules for this one call.

`previous` is a draft to change. `change` says how: `shorter`, or `again` for another version. Without `change`, the draft is changed to follow `instructions`.

### Checks

`goal` is what a person wants to reach, in their own words, and `text` the end of what an agent wrote in its last turn. The answer says whether that text shows the goal is met:

```bash
iii call writing::check goal="All tests of the parser pass" text="I fixed the two broken cases. cargo test: 41 passed, 1 failed (empty_input)"
```

```json
{ "met": false, "asks": false, "reason": "The test empty_input still fails.", "model": "openai-codex::codex/gpt-6-luna" }
```

| `met` | Meaning | `reason` |
|---|---|---|
| `true` | The text shows that every part of the goal is reached | What shows it |
| `false` | Something is still missing | What is missing, so that the agent can go on with it |
| `null` | The model can't tell from the text, for example because the agent only claims to be done | What the text would have to show |

`asks` is `true` when the agent waits for an answer or a decision of the person. Don't start another turn then: it would answer in their place.

`reason` is one line of at most 200 characters, never empty. Of a text over 8,000 characters only the end is read; a goal over 8,000 characters keeps its start and its end, and is never called met. If you cut the text yourself, leave more than 8,000 characters: the model is told that something is missing only when this worker cut it.

The model judges the text alone. It runs nothing and opens no file, so an agent that makes up an output can still pass. Only `met: true` means met: an error or `null` never does. An answer with anything around the verdict is not read, but asked for again.

Your style, instructions, templates and the settings of kinds don't apply to a check. `model`, `thinking` and `fallback_models` do, and the `model` and `thinking` of a scope. Unlike in the other functions, a field that doesn't exist is refused.

### Add a kind of text

A worker adds a kind by putting `writing_kind` into the metadata of a function it registers anyway:

```json
{
  "writing_kind": {
    "id": "commit",
    "label": "Commit message",
    "instructions": "First line: an imperative summary of at most 72 characters. Then, if needed, a blank line and why.",
    "max_input_chars": 60000
  }
}
```

`id` is one short lowercase word of letters, digits and `-`; `id`, `label` and `instructions` are required. Optional are `template`, a text whose structure a draft follows unless the person's style, instructions or template say otherwise, `max_chars`, the longest draft, and `max_input_chars`, how much of the material is read. A draft over `max_chars` is cut.

This worker lists the functions at most every 15 seconds, and sooner when a draft needs a kind it doesn't know yet, so nothing has to be registered again when either side restarts. When two functions bring the same kind, the one whose id sorts first counts. `title` and `chat` are built in and can't be replaced.

While a kind's worker is stopped, `writing::kinds` lists the kind with `running: false` if it has saved settings. A draft of it then needs `instructions`; its settings still count. When the engine doesn't answer, `complete` is `false`: the list is the last one it gave, and a draft of a kind that isn't in it fails with `writing/no_model`, also with `instructions`.

### Errors

The error's `code` says what to do:

| Code | Meaning | What to do |
|---|---|---|
| `writing/no_model` | Nothing could write now: no model is set up, a provider is down, a limit is used up, it took too long, every model ran out of output tokens, or the engine didn't list the kinds | Try again later, a limited number of times |
| `writing/bad_answer` | A model answered twice, without a usable text or verdict | Keep your own title, let the person write, or take the goal as not checked |
| `writing/invalid_request` | `text` or `goal` is empty, `kind` is malformed, `change` comes without `previous`, or `writing::check` got a field it doesn't know | Fix the call |
| `writing/unknown_kind` | `writing::draft` only: no running worker brings this kind, and the call has no `instructions` | Start the worker that brings it, or send `instructions` |

While the worker is stopped, the engine answers `function_not_found`. Treat it like `writing/no_model`.

## Which model writes

1. `model`, when you chose one.
2. The models of `fallback_models`, in order, as far as the router lists them for a provider that is running and has its key or a sign-in of its own. For a model several providers have, one with its own sign-in (a subscription) goes before one paid by an API key.

Nobody else is asked. The standard order ends with `default`, the default model of every such provider; leave it out, and only what you list gets a text. With an empty `fallback_models` only `model` does, for example to keep every text on a local model. When the router can't list its models, only `model` and the entries that name a default can be asked.

The settings of a kind or a scope can name another model for step 1.

At most six models are asked for one text, each for at most 40 seconds per answer; a slower one is ended with `router::abort`, so that it doesn't go on costing. If that call fails, the model may still be writing, so nobody else is asked and the call ends with `writing/no_model`. Otherwise the next one is asked when a model fails, takes too long or runs out of output tokens. A model that answers without a usable text is asked once more, and then the call ends with `writing/bad_answer`.

The default order is GPT-6 Luna, Claude Haiku 5.5, Composer 2.5, Big Pickle, Antigravity's default model, then every provider's default model. It is a list of preferences: a model the router doesn't have is skipped.

## Configuration

The settings are the worker's entry in the `configuration` worker. The ADE has no form for them yet: change them with `configuration::set`, or in the entry's YAML file under `./config`. A change applies to the next call. A field that doesn't exist is refused, so that a misspelled one can't leave a default in place.

| Field | Default | Meaning |
|---|---|---|
| `model` | `null` | The model that writes, as `provider::model`, or any other entry `fallback_models` can have. Empty follows the fallback order |
| `thinking` | `low` | `default` (the model's own), `minimal`, `low`, `medium`, `high` or `xhigh` |
| `fallback_models` | see above | `gpt-6-luna` is that model from any provider, `openai-codex::gpt-6-luna` from this one only, `antigravity::default` a provider's default model, `default` that of every provider. `[]` turns the fallback off |
| `title_instructions` | empty | Your own rules for titles, such as "Always in English". They win over the built-in ones. `kinds.title.instructions` wins over them |
| `style` | empty | Your style for every text, such as "Plain words, no exclamation marks" |
| `kinds` | `{}` | Per kind: `model`, `thinking`, `instructions`, `template`, `max_chars` |
| `scopes` | `{}` | Per scope: `style`, `model`, `thinking`, and `kinds` as above |

Every field can be left out. What counts is decided field by field: the kind's setting before the general one, and a scope's before both. Of several scopes in a call, the last one that has a setting wins; within a scope, the setting of the kind does. What no setting says comes from the worker that brings the kind.

```yaml
style: Plain words, no exclamation marks
kinds:
  commit:
    instructions: Use Conventional Commits
scopes:
  repo:owner/name:
    kinds:
      commit:
        model: claude-code::claude-code/claude-haiku-5-5
```

`writing::title` uses the settings of the kind `title`, whatever the text is, and never writes more than 60 characters. For `chat`, those of the kind `chat` come first.

## Privacy

The text, and the goal of a check, go to the provider of each model that is asked, through `llm-router`, and to no provider outside `model` and `fallback_models`. This worker keeps them out of its own logs, errors and traces. It can't do that for the others: the worker that calls it, `llm-router` and the provider's worker record their calls in traces with the text, unless they run with `III_DISABLE_TRACE_PAYLOADS=1`.

## Tests

`tests/e2e/run-tests.sh` runs this worker on a real iii engine with the real `state`, `llm-router` and `provider-openai` workers, built from this repository. Only the model's HTTP server is made up, to answer with a used-up limit, a refusal or a cut-off answer on demand. It needs no key, and CI runs it when one of these workers changes.

`tests/prompts` has fixed cases for the prompts, to be written by a real model: four languages, code identifiers, a planted instruction, your own rules, a template and more. Run them before and after a change to a prompt. `run.sh` starts an engine of its own with the released `llm-router` and `provider-anthropic`, and makes about 180 short calls:

```bash
ANTHROPIC_API_KEY=… tests/prompts/run.sh
```

Each case is written three times, and the run fails when fewer than 90 % of the texts pass the checks of their case. The checks are plain code, such as the length or a word that must or must not be there, so they don't say whether a title is a good one. The script runs them a second time without the editorial rules, and that has to fail: if it passes, the cases don't notice the rules. The verdicts of `writing::check` have cases of their own, also three times each and with the same 90 %, where one goal called met that isn't fails the whole run. CI does this every Monday with a fixed model (`writing-prompts.yml`), and the result is in the run's summary. For another provider, run the test itself on an engine that has it: `III_URL`, `III_NAMESPACE` and `WRITING_MODEL=<provider::model>`, then `cargo test --test prompts -- --ignored --nocapture`.

## License

Apache-2.0. The rules for titles and drafts and the fallback order are adapted from T3 Code (MIT); see [NOTICE](https://github.com/iii-hq/workers/blob/main/writing/NOTICE).
