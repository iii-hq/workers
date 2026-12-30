# writing

One small model writes the short texts of a whole iii project: a title for any text, and drafts such as a commit message or an email, in your style. Any worker can ask for one, without a conversation and without choosing a model, and can add kinds of text of its own. A draft is only returned; sending it stays your decision.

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
| `writing::draft` | `{ kind, text, answering?, scope?, instructions?, previous?, change? }` | Writes a draft of a text of this kind. Returns `{ text, model, usage? }` |
| `writing::kinds` | `{ scope? }` | Lists the kinds of text: `{ kinds: [{ id, label, worker, running, settings, defaults, asks }], refused: [{ id, function, worker, problem }], automatic_model, chosen_model, model_chosen, complete }` |
| `writing::on-config-change` | the `configuration::on-updated` event | Internal: reads the settings again |
| `writing::configuration-id` | `{}` | Internal: the id of the settings entry, `{ id }` |
| `writing::ui-content` | `{ path }` | Internal: the files of the settings page |

`scope` says where a text belongs, as a list from general to specific, such as `["project:prj_1", "repo:owner/name"]`. The names are up to the callers. See [Configuration](#configuration) for what it changes.

`usage` is what the router reported for the call: `input`, `output`, `cache_read`, `cache_write` and `cost_usd`, as far as it knows them, added up over every answer that was read, unusable ones and those of models that failed included. It is left out when nothing was reported, and an error carries none.

The worker stores nothing and changes nothing, so a call can be repeated. One call takes up to 105 seconds, so give it a timeout of 120 seconds.

### Titles

`kind` says what the text to name is, as one short lowercase word such as `capture`, `note` or `email`. It goes into the prompt; there is no list of allowed kinds. Only `chat`, the first message of a chat with an agent, has rules of its own. A text over 8,000 characters keeps its start and its end.

With `previous_title`, the title a conversation has now, `text` is that conversation in USER and ASSISTANT sections. The model is told to keep the title when it still fits, so the answer can be the same one. Of a conversation over 8,000 characters only the end is read.

### Drafts

`kind` says what to write, as the id of a kind. A kind that no running worker brings is refused with `writing/unknown_kind`, unless the call has `instructions` that say what to write. When its `writing_kind` is invalid, it is refused even then. `text` is the material, such as a diff, notes or a conversation; over the limit of the kind, 60,000 characters when it names none, it keeps its start and its end. `instructions` are extra rules for this one call.

`answering` is a text by somebody else that this one answers, for a kind of any worker. The model gets it apart from `text` and is told that only `text` is the person speaking; over 20,000 characters it keeps its start and its end.

`previous` is a draft to change. `change` says how: `shorter`, or `again` for another version. Without `change`, the draft is changed to follow `instructions`.

### Everyday kinds

Five kinds belong to no single worker, so this one brings them: `email`, `message` (one for a chat such as Slack), `invitation` (for a calendar), `ticket` and `release-notes`.

```bash
iii call writing::draft kind=message text="tell the team the release waits until Thursday, one test is still red"
```

`text` is the person's note of what to say. An `email` starts with its subject and an `invitation` or `ticket` with its title, alone in the first line and with a blank line after it; an `email` that answers one has no subject. This worker sends nothing: the text goes back to whoever asked.

A worker that knows better, such as one for a single mail service, brings a kind with the same id, and that one counts while it runs.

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

`id` is one short lowercase word of letters, digits and `-`; `id`, `label` and `instructions` are required. Optional are `template`, a text whose structure a draft follows unless the person's style, instructions or template say otherwise, `max_chars`, the longest draft, and `max_input_chars`, how much of the material is read. A draft over `max_chars` is cut. A field that doesn't exist is refused, so that a misspelled limit isn't missing without a word: `writing::kinds` names such a declaration under `refused` with what is wrong. Unless another function brings the kind, a draft of it fails with `writing/unknown_kind` and the same reason, also with `instructions`.

For a draft, this worker lists the functions at most every 15 seconds, and sooner when it needs a kind it doesn't know yet. `writing::kinds` lists them on every call. Nothing has to be registered again when either side restarts. When two functions bring the same kind, the one whose id sorts first counts. `title` and `chat` are built in and can't be replaced; the [everyday kinds](#everyday-kinds) can. A declaration that loses is under `refused` too, with what holds its id.

In `writing::kinds`, `defaults` is what the worker says about its kind: `instructions`, `template` and `max_chars`. `settings` is what the person saved for it. `asks` names every model that may get a text of this kind, as `provider::model` and in the order they are asked: the settings of the kind and of `scope` count, and the next model gets the text only when the one before can't write. It is empty when nothing can write now, and `null` when the router doesn't say. A page that tells a person where their text goes names all of them. `automatic_model` is the model that writes now while none is chosen, or `null`. `chosen_model` is the one chosen for all texts, always as `provider::model`, also when a shorter name such as `gpt-6-luna` was saved: then the first provider that has it and can write now, the one this worker asks first too. It is `null` when none is chosen, and when a shorter name can't be told now because no such provider can write or the router doesn't answer. `model_chosen` keeps the two apart: `true` whenever a model is saved for all texts. A worker that sends texts to the chosen model sends them to nobody while `model_chosen` is `true` and `chosen_model` is `null`, or when `model_chosen` is missing (an older `writing`).

While a kind's worker is stopped, `writing::kinds` lists the kind with `running: false` and `defaults: null` if it has saved settings. A draft of it then needs `instructions`; its settings still count. When the engine doesn't answer, `complete` is `false`: the list is the last one it gave, and a draft of a kind that isn't in it fails with `writing/no_model`, also with `instructions`.

### Errors

The error's `code` says what to do:

| Code | Meaning | What to do |
|---|---|---|
| `writing/no_model` | Nothing could write now: no model is set up, a provider is down, a limit is used up, it took too long, every model ran out of output tokens, or the engine didn't list the kinds | Try again later, a limited number of times |
| `writing/bad_answer` | A model answered twice, without a usable text | Keep your own title, or let the person write |
| `writing/invalid_request` | `text` is empty, `kind` is malformed, or `change` comes without `previous` | Fix the call |
| `writing/unknown_kind` | `writing::draft` only: no running worker brings this kind and the call has no `instructions`, or the worker's `writing_kind` is invalid | Start the worker that brings it, send `instructions`, or correct the `writing_kind` as the message says |

While the worker is stopped, the engine answers `function_not_found`. Treat it like `writing/no_model`.

## Write a text yourself

In the ADE, open the command palette (Ctrl K, or Cmd K on a Mac), type `write` and choose **Write a text**, or one of the everyday kinds such as **Write: Email**. Type what you want to say, and what it answers if it does. **Generate** writes it; **Shorter** and **Try again** write another version, and **Undo** and **Redo** step through all of them. After you change the note, the kind or whose settings count, **Generate** starts a new text. **Into the chat** puts it into the message box of the open chat without sending it, and **Copy** on the clipboard.

## Which model writes

1. `model`, when you chose one.
2. The models of `fallback_models`, in order, as far as the router lists them for a provider that is running and has its key or a sign-in of its own. For a model several providers have, one with its own sign-in (a subscription) goes before one paid by an API key.

Nobody else is asked. The standard order ends with `default`, the default model of every such provider; leave it out, and only what you list gets a text. With an empty `fallback_models` only `model` does, for example to keep every text on a local model. When the router can't list its models, only `model` and the entries that name a default can be asked.

The settings of a kind or a scope can name another model for step 1.

At most six models are asked for one text, each for at most 40 seconds per answer; a slower one is ended with `router::abort`, so that it doesn't go on costing. If that call fails, the model may still be writing, so nobody else is asked and the call ends with `writing/no_model`. Otherwise the next one is asked when a model fails, takes too long or runs out of output tokens. A model that answers without a usable text is asked once more, and then the call ends with `writing/bad_answer`.

The default order is GPT-6 Luna, Claude Haiku 5.5, Composer 2.5, Big Pickle, Antigravity's default model, then every provider's default model. It is a list of preferences: a model the router doesn't have is skipped.

## Configuration

Open **Settings › Writing** in the ADE. From top to bottom: the model and your style for all texts, each kind of text, what is different in one of your chat projects, what is different in a repository, a channel or an account, and the order models are tried in. An empty field shows what is used instead, and saves nothing. The part on projects needs `harness`. The page saves a repository as `repo:owner/name`, a channel as `channel:<name>` and an account as `account:<name>`; a caller that sends the same name in `scope` gets its settings.

The settings are the worker's entry in the `configuration` worker, so `configuration::set` and the entry's YAML file under `./config` work too. A change applies to the next call. A field that doesn't exist is refused, so that a misspelled one can't leave a default in place.

| Field | Default | Meaning |
|---|---|---|
| `model` | `null` | The model that writes, as `provider::model`, or any other entry `fallback_models` can have. Empty follows the fallback order |
| `thinking` | `low` | `default` (the model's own), `minimal`, `low`, `medium`, `high` or `xhigh` |
| `fallback_models` | see above | `gpt-6-luna` is that model from any provider, `openai-codex::gpt-6-luna` from this one only, `antigravity::default` a provider's default model, `default` that of every provider. `[]` turns the fallback off |
| `title_instructions` | empty | Your own rules for titles, such as "Always in English". They win over the built-in ones. `kinds.title.instructions` wins over them |
| `style` | empty | Your style for every text, such as "Plain words, no exclamation marks" |
| `kinds` | `{}` | Per kind: `model`, `thinking`, `instructions`, `template`, `max_chars` |
| `scopes` | `{}` | Per scope: `style`, `model`, `thinking`, and `kinds` as above |

Every field can be left out. As in every entry of the `configuration` worker, `${NAME}` and `${NAME:default}` stand for an environment variable, in instructions and templates too. While one without a default isn't set, all texts count as they are written. What counts is decided field by field: the kind's setting before the general one, and a scope's before both. Of several scopes in a call, the last one that has a setting wins; within a scope, the setting of the kind does. What no setting says comes from the worker that brings the kind.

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

The text goes to the provider of each model that is asked, through `llm-router`, and to no provider outside `model` and `fallback_models`. This worker keeps it out of its own logs, errors and traces. It can't do that for the others: the worker that calls it, `llm-router` and the provider's worker record their calls in traces with the text, unless they run with `III_DISABLE_TRACE_PAYLOADS=1`.

## Tests

`tests/e2e/run-tests.sh` runs this worker on a real iii engine with the real `state`, `llm-router` and `provider-openai` workers, built from this repository. Only the model's HTTP server is made up, to answer with a used-up limit, a refusal or a cut-off answer on demand. It needs no key, and CI runs it when one of these workers changes.

`tests/prompts` has fixed cases for the prompts, to be written by a real model: four languages, code identifiers, a planted instruction, your own rules, a template, the everyday kinds and more. Run them before and after a change to a prompt. `run.sh` starts an engine of its own with the released `llm-router` and `provider-anthropic`, and makes about 120 short calls:

```bash
ANTHROPIC_API_KEY=… tests/prompts/run.sh
```

Each case is written three times, and the run fails when fewer than 90 % of the texts pass the checks of their case. The checks are plain code, such as the length or a word that must or must not be there, so they don't say whether a title is a good one. The script runs them a second time without the editorial rules, and that has to fail: if it passes, the cases don't notice the rules. CI does this every Monday with a fixed model (`writing-prompts.yml`), and the result is in the run's summary. For another provider, run the test itself on an engine that has it: `III_URL`, `III_NAMESPACE` and `WRITING_MODEL=<provider::model>`, then `cargo test --test prompts -- --ignored --nocapture`.

## License

Apache-2.0. The rules for titles and drafts and the fallback order are adapted from T3 Code (MIT); see [NOTICE](https://github.com/iii-hq/workers/blob/main/writing/NOTICE).
