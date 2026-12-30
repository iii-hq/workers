# Changelog

## Unreleased

### Fixed

- **A compaction keeps the last question when a notice came after it.** A
  caller that adds user messages of its own (a notice, a reminder) lists them
  in `options.notice_indices`, on `context::assemble` and `context::compact`.
  No turn begins at one of them, so the tail starts at the question, and they
  don't use up `tail_turns`. A last turn too large to keep whole is still cut
  as before. Without the option nothing changes.
- **A model keeps its limits while the router cannot name them.** When the
  router was away, or a provider had not declared its catalog again yet, a
  model's window was taken for 8,192 tokens: a healthy conversation was cut
  and summarised for good, or refused as `context/overflow`. The limits the
  router gave for that model since this worker started now stand in until it
  answers again, and `context::assemble` answers `model_resolved: "remembered"`
  for them. One case is left: a plain model id sent without its provider still
  gets the guess when the router answers that it has no such model, so those
  conversations can still be shortened while a provider restarts. Update the ADE
  before this worker: an older one lets you switch to a model the router no longer
  lists, because it only refuses `"fallback"`.

### Added

- **A summary that reads the conversation from the provider's cache.**
  `context::compact` takes `options.chat_request`, the conversation's last
  `router::chat` request (system prompt and sections, tools, messages,
  thinking level). The summary is asked for in one more message of it. When
  the reply is no whole summary, calls a function, does not fit or takes too
  long, the head is summarised in a prompt of its own, as before. The response
  says which way it was with `used_chat_request`.

## 1.4.0

### Added

- **The summary's share of the system prompt.** `context::assemble`'s
  breakdown reports `summary_tokens`, the compaction summary's share of the
  system prompt: the summary section with its heading, whether it came from
  `options.previous_summary` or from the call's own compaction; 0 without a
  summary. `system_prompt_tokens` still includes it, so a reader that sums the
  breakdown gets the same total as before.

## 1.3.0

A caller can ask for compaction before the model's limit, on the
conversation's account, and learn why a summary failed. Earlier versions were
published from `main` without a changelog.

### Added

- **A soft compaction budget.** `context::assemble` takes
  `options.compaction_budget`: prune and compaction start once the request
  passes `min(usable, compaction_budget)`. Emergency reduction and the
  `context/overflow` error still hold to `usable` alone, so a busy or failed
  summariser at a low budget never drops content the model could still read,
  nor fails the call.
- **The echo.** The response's `compaction_budget` is the threshold the call
  applied (`min(usable, compaction_budget)`), or `null` without the option. It
  is always present, so a caller can tell an older context-manager, which
  drops the option silently, by the field's absence.
- **The compaction report.** When the call tried an inline compaction, the
  response carries `compaction: {trigger, status, failure?}`: `trigger` is
  `budget` (the request passed the budget while still within `usable`) or
  `usable` (the model's limit, as before); `status` is `compacted`, `failed`,
  `busy` (the lease is held) or `skipped` (nothing to summarise without taking
  the whole request).
- **Instructions for the inline compaction.**
  `options.compaction_instructions` steers the inline summary as
  `context::compact`'s `instructions` do: trimmed, ignored when blank, cut past
  2000 characters.
- **`provider_options`.** `context::assemble` and `context::compact` take
  `options.provider_options` (namespaced by provider id, such as the
  conversation's account under `claude-code`) and forward them to every
  `router::chat` call the summary makes. Without them the summary runs on the
  router's defaults, as before.
- **Why a summary failed.** `context::compact`'s `overflow` carries
  `failure: {kind, message, error_details?}`, and so does the assemble's
  `compaction.failure`. `kind` is `usage_limit`, `rate_limited`,
  `input_too_large`, `timeout`, `unavailable` or `other`; `input_too_large` is
  the only one a larger context window would fix. `error_details` is
  llm-router's (`{usage_limit, window?, resets_at_ms?}`), passed through, and
  `usage_limit: true` makes the kind `usage_limit`. A `context/overflow` error
  that follows a failed inline compaction ends with `; compaction failed: `
  and the failure as one JSON object; the message before it is unchanged.

### Changed

- **The provider's count starts earlier with a budget.** The estimate used to
  be checked against the provider's count only past a third of `usable`; with
  a budget it is checked from `min(usable / 3, 0.8 × compaction_budget)`. On a
  1M window a third is about 305k, so a 160k budget was decided on the
  estimate alone.
- **Summariser failures keep their cause.** Instead of all reading as one
  failure, each source is classified by its own fields:
  - a `router::chat` reply with `ok: false`, by its ErrorShape's `code`,
    `kind` and `error_details`;
  - a stream `error` frame, or a `stop` with `stop_reason: "error"`, by the
    `error_kind` and `error_details` it carries (a later `error` frame wins
    over the `stop` before it, which has no details);
  - a bus error, by its `router/…` code, or, when its message is an
    ErrorShape as one JSON object (`code`, `kind` or `error_kind`, `message`,
    `error_details`), by that object's fields, so a usage limit survives the
    bus; a bus timeout is `timeout`;
  - the pipeline's own deadline (`timeout`) and limits (`input_too_large`).

  A `router/context_overflow` refusal is still retried with less history.
- **A missing router is only the engine's `function_not_found`.** A remote
  error with that code (for `router::chat`, and for `router::models::budget`'s
  fallback to `router::models::get`) means llm-router is absent. A provider
  error whose text merely says "not found" used to read the same way; it is
  now the provider's own failure.

### Compatibility

- Only fields were added. An older harness reads `{status: "overflow"}` as
  before and ignores `failure`; the `context/overflow` code, and its message
  when no compaction failed, are unchanged.
- An older context-manager ignores the new options without an error. A caller
  that needs the budget checks for the `compaction_budget` echo.
