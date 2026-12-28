---
name: usage
tags: usage, cost, tokens, statistics
description: >-
  Answer what was used on this engine: how often functions and workers were
  called, and the turns, tokens and cost of chats by model, for any days. Use it
  for "what did I use most", "what did this month cost", "is this worker used
  at all".
---

# usage

`usage::report` answers sums by UTC day. It holds no chat, no message and not who
called, so don't look here for who did something or in which chat.

## When to Use

- "What did I spend this week?", "which model do I use most?": `models`.
- "Is anybody using this worker?", "what is called so often?": `calls`.

### How to answer

1. Call `usage::report` with `from` and `to` as days (`2026-12-28`). Without them
   it is the last 30 days.
2. Where `complete` is false, say "at least".
3. `cost_usd` is the price of the provider's API. If the person has a
   subscription, say that they didn't pay it.
4. `models` is null without the harness worker; `models_missing` says why.

## Boundaries

- Throwing counted days away (`usage::forget`) is the person's to do.
- What one chat cost is not here: ask the harness.

## Functions

- `usage::report`: what was used in the days you name, as sums.
- `usage::forget`: throws counted days away; the person's to call.
