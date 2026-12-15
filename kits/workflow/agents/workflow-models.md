---
name: Workflow Models
description: "Data for the workflow kit, not an agent: the models each stage of a run uses, per provider, best first. Edit the table to change them."
hidden: true
---
# Workflow models

This file is data for the workflow kit, not an agent: the Workflow agent reads the table below when a run starts. A session started on this profile only answers that `workflow-models` is not an agent.

One row per provider, named as the `provider` field of `router::models::list` names it. A run uses the row of the provider the Workflow agent's own model belongs to. Each cell lists model ids, best first, separated by commas: the first one the catalog has, with tools, is that stage's model, and an id the catalog does not have is skipped. With a row, nothing outside it is picked: a stage whose cell matches nothing runs on the Workflow agent's own model. A provider with no row keeps the kit's automatic choice.

Each stage gets the smallest model that does its job well:
- `plan`: the design and plan nodes and the one repair of a batch whose check stalled: decomposing the goal, design choices that are costly to undo, a root cause the code model missed twice. The most expensive model, on these nodes only.
- `code`: every node that changes files (the code and solo nodes, the batch's tests and repairs), a hard ticket's work, and the nodes the work model gets one round on: a retry, every ticket of the last round and the synthesis. Under `models=mixed` a light card's code or solo node runs on the `work` model at `low` effort instead, until a retry or the last round. A row with no `code` cell uses its `check` cell.
- `check`: every ticket, batch and card check, the synthesis check (`workflow-verifier-synth`), the critic, every refuter and the second vote on a Hard pass, the design's and the review's, and every judge of the design panel: adversarial review.
- `work`: the baseline and the plain flow's work nodes: running commands, reading and reporting.
- `read`: the explore nodes: reading and summarizing the repository. A row with no `read` cell uses its `work` cell.

| provider | plan | code | check | work | read |
|---|---|---|---|---|---|
| claude-code | claude-code/claude-fable-5-2, claude-code/claude-opus-5-5 | claude-code/claude-opus-5-5 | claude-code/claude-sonnet-5-5, claude-code/claude-opus-5-5 | claude-code/claude-sonnet-5-5, claude-code/claude-opus-5-5 | claude-code/claude-haiku-5-5, claude-code/claude-sonnet-5-5 |
| anthropic | claude-fable-5-2, claude-opus-5-5 | claude-opus-5-5 | claude-sonnet-5-5, claude-opus-5-5 | claude-sonnet-5-5, claude-opus-5-5 | claude-haiku-5-5, claude-sonnet-5-5 |
| openai-codex | codex/gpt-6.2-astra, codex/gpt-6-astra, codex/gpt-6.2-sol | codex/gpt-6.2-sol, codex/gpt-6.1-sol, codex/gpt-6-sol | codex/gpt-6.1-terra, codex/gpt-6.2-sol | codex/gpt-6.1-terra, codex/gpt-6.2-sol | codex/gpt-6-luna, codex/gpt-6.1-terra |
| openai | gpt-6.2-astra, gpt-6-astra, gpt-6.2-sol | gpt-6.2-sol, gpt-6.1-sol, gpt-6-sol | gpt-6.1-terra, gpt-6.2-sol | gpt-6.1-terra, gpt-6.2-sol | gpt-6-luna, gpt-6.1-terra |
| gemini | gemini-4-neon, gemini-4-carbon | gemini-4-hydrogen, gemini-4-neon | gemini-4-hydrogen, gemini-4-neon | gemini-4-hydrogen, gemini-4-neon | gemini-3.8-flash, gemini-4-hydrogen |
| xai | grok-4.7, grok-4.6 | grok-4.7, grok-4.6 | grok-4.7, grok-4.6 | grok-4.7, grok-4.6 | grok-4.7, grok-4.6 |
| deepseek | deepseek-flash, deepseek-v4-pro | deepseek-flash, deepseek-v4-pro | deepseek-flash, deepseek-v4-pro | deepseek-flash, deepseek-v4-pro | deepseek-flash, deepseek-v4-pro |
| zai | glm-5.3, glm-5.2 | glm-5.3, glm-5.2 | glm-5.3, glm-5.2 | glm-5.3, glm-5.2 | glm-5.3, glm-5.2 |
| kimi | kimi-k3.1-pro, kimi-k3 | kimi-k3.1-pro, kimi-k3 | kimi-k3.1-pro, kimi-k3 | kimi-k3.1-pro, kimi-k3 | kimi-k3.1-pro, kimi-k3 |
| openrouter | openrouter/anthropic/claude-fable-5.2, openrouter/openai/gpt-6.2-astra | openrouter/openai/gpt-6.2-sol, openrouter/anthropic/claude-opus-5.5 | openrouter/openai/gpt-6.1-terra, openrouter/anthropic/claude-sonnet-5.5 | openrouter/openai/gpt-6.1-terra, openrouter/anthropic/claude-sonnet-5.5 | openrouter/anthropic/claude-haiku-5.5, openrouter/openai/gpt-6-luna |
| mixed | claude-code/claude-fable-5-2, codex/gpt-6.2-astra, claude-code/claude-opus-5-5 | claude-code/claude-opus-5-5, codex/gpt-6.2-sol | codex/gpt-6.1-terra, claude-code/claude-sonnet-5-5, codex/gpt-6.2-sol, claude-code/claude-opus-5-5 | claude-code/claude-sonnet-5-5, codex/gpt-6.1-terra | claude-code/claude-haiku-5-5, codex/gpt-6-luna |

The `mixed` row is not a provider: a run started with `models=mixed` uses it while its cells hold ids of two families that the catalog has with tools and `skip_models` does not name, and still once a failed sign-in has skipped one family's ids, so no id of the signed-out provider runs again. Families: `anthropic` (providers `claude-code` and `anthropic`) and `openai` (providers `openai-codex` and `openai`); a provider not named here is its own family. The cells alternate families, so an id that fails hands its stage to the other family, and the check runs on the family the code model is not of (a light card's code, on the `work` model, may share it). The row lists subscription ids only, so a failed one never moves a stage to an API key that bills per token; add API ids to it yourself to allow that.

Edit, add or remove rows freely; kit updates keep your edits. An id that fails when a run uses it is skipped for the rest of that run: its stages move to the next id of their cell, else to the Workflow agent's own model. Every new run tries it again, so remove an id your account cannot run, or pass `skip_models=<id>`. A profile pin and the `work_model`, `check_model` and `plan_model` args win over this table, and `models=own` turns it off. The reasoning effort is not set here: it is each profile's `reasoning_effort` (planner, verifier and implementer `high`, worker `medium`), and a light card's code node sets `low` itself.
