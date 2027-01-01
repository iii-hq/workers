# usage

Counts how often each function on your engine is called, day by day, and answers with one call what was used: the calls,
and the turns, tokens and cost of your chats by model. Everything stays in the engine's own State: this worker sends
nothing anywhere, and it is a different thing from the anonymous telemetry that iii itself collects.

## Install

```bash
iii call compose::add worker=usage
```

It needs the [`state`](https://github.com/iii-hq/workers/tree/main/state) worker, which comes with it. Tokens and cost
come from the [`harness`](https://github.com/iii-hq/workers/tree/main/harness); without it a report has the calls alone.

## Quickstart

```bash
iii call usage::report from=2026-12-01 to=2026-12-28
```

```json
{
  "from": "2026-12-01",
  "to": "2026-12-28",
  "calls": {
    "complete": false,
    "total": 48210,
    "days": [{ "day": "2026-12-27", "calls": 21904, "complete": false }, { "day": "2026-12-28", "calls": 26306, "complete": true }],
    "groups": [{ "group": "state", "calls": 19055 }, { "group": "harness", "calls": 8120 }],
    "groups_left_out": 0,
    "functions": [{ "function": "state::get", "calls": 11873 }],
    "functions_left_out": 212
  },
  "models": {
    "complete": true,
    "turns": 64, "input_tokens": 912004, "output_tokens": 88120, "cache_read_tokens": 7120400, "cache_write_tokens": 310220,
    "cost_usd": 14.2,
    "by_model": [{ "model": "anthropic::claude-opus-5-6", "turns": 51, "cost_usd": 12.9 }]
  }
}
```

(shortened)

Without `from` and `to` it answers the last 30 days, and with `by_day=true` `models` also has `days`, the same numbers
for each day. An agent may call it too: "what did I use most this week?" is one call.

## In the console

The page **Usage** draws the same numbers: cost, tokens or calls per day for the last 7, 30 or 90 days or 12 months (then a bar is a week), and a table by
model, by agent or by day; calls by group and function, or by day. It is the place to throw counted calls away, after a question
that says how many. The browser keeps nothing of it but what you chose: view, period, and the switch below.

Above them are the plan limits of each account the harness knows: how much of the five hours and the week is used, a
line where even use would be, and when it is back. Those are the figures the harness has, and they follow it while the
page is open: an account somebody signs in comes by itself. **Read now** asks the providers.

A click on a model shows it alone: day by day, what a million of its tokens cost, and how much of its input came from the
cache. A click on an agent's name below the chart leaves it out of all numbers, until you click it again or close
the page.

## What was used outside iii

Another worker may know what your other tools used. Then the page has a switch, **In iii** and **Everywhere**. iii's own chats
may be among that worker's numbers, and it can't say which. So the two are never added: for each provider and day either
its numbers count or the harness's. The page says where they are from, up to when, and how much was in iii.

**To be such a worker,** register `<worker>::usage::source`. It is asked `{ from, to }`, the first and the
last day in UTC, at most 366 days, and answers

```json
{ "title": "All my tools", "until_ms": 1798502400000,
  "covers": [{ "provider": "claude", "agents": ["claude-code", "anthropic"], "whole": true }],
  "days": [{ "day": "2026-12-28", "complete": true, "models": [
    { "provider": "claude", "model": "claude-opus-5-6", "requests": 12, "failed": 0, "unpriced": 0,
      "input": 41000, "cache_read": 902000, "cache_write": 38000, "output": 12000, "cost_usd": 1.21 }] }] }
```

- `covers` names, for each provider, every agent of iii with even one turn that you counted too, as the harness calls it.
  `whole` is false when one of them also has turns that you didn't see. An agent you leave out is counted
  twice, unless it has the provider's name. When an agent runs a model that you list under another provider, it counts
  there: a GPT model in Claude Code is no Claude.
- `until_ms`: up to when you know everything, 0 as long as you know nothing. A day counts as known in full only when you
  knew it to its end or, today, up to five minutes ago, and you say `complete: true`. Give `complete: false` whenever
  something of a day is missing. Of a day known in part the higher of the two numbers is shown, as "at least".
- `input` is without the cache. Leave `cost_usd` out when nobody knows it; `unpriced` says of how many requests.
- Any other field is refused with the whole answer: no accounts, no hours, no texts.
- It says what somebody used in all their tools. So register it with `observable(false)`; agents may not call it.

## An export for an estimate

"How many subscriptions would we need?" can be worked out from what was used so far. On the Usage page, **Export for an
estimate** shows the tokens and the cost of weeks that are over, saves them as a file with every provider and model (JSON,
or CSV for a spreadsheet), and you hand it over yourself. They are the sums of everybody who uses the engine. **Show the
file** shows its text, letter by letter what is saved.

It has no calls and no function, and only names from a list: a model that isn't on
[the list of public ones](../packages/public-models) is "other model". Tokens are rounded to thousands and the cost to
cents. Of the days, the JSON has the sum of each week's busiest one, without saying which; you can put every day in, which
shows on which days you worked. It's for the person: the page has it.

## What the numbers say

- **`complete: false` means "at least".** A day is complete when the engine and this worker were there for all of it.
  The engine forgets its counts when it stops, and this worker reads them every five minutes and when it is stopped
  itself, so a crash loses up to five minutes. The engine has no event for its counts, so there is none to wait for.
  When it was away over midnight, the calls of that time are on no day, because nobody knows on which they belong. The
  day on which you install it is never complete.
- **Days are UTC,** as in the harness. A call within minutes of midnight may be on the day beside it.
- **Every call counts,** also those workers make among themselves, and this worker's own. A call that a worker answers
  itself, without the engine, is told to the engine every ten seconds, so the last few are missing when a worker stops.
- **A group is the part of a function's id before the first `::`,** mostly a worker. A day names 2,000 functions; the
  calls of any more are together under `other`.
- **The cost is at the price of the provider's API.** With a subscription nobody paid it.
- **They are for looking, not for billing:** a day can be incomplete, and a call counts whoever made it. So don't hang a
  limit, a bill or a permission on them.

## Who sees it

A report has the sums of everybody who uses this engine. If agents shouldn't see them, put `usage::report` on `never` in
the settings of the [`approval-gate`](https://github.com/iii-hq/workers/tree/main/approval-gate) worker, or on
`always_ask` to be asked, except in a chat where somebody has already said "always" to it:

```json
{ "never": ["usage::report"] }
```

## What is kept, and how it goes away

The names of the functions that were called and how often, for the last 400 days that were counted. No arguments, no
answers, and not who called. They are in private scopes of State, and iii's rules for agents deny them those.

Functions that are there for one tab, connection or process only are counted together, under their group (`ade::*`). The
other names stay as they are. So a name you gave yourself is in it, such as that of a function you wrote or of an MCP
server you added.

`usage::forget from=2026-12-01 to=2026-12-07` throws those days away, and `usage::forget all=true` all of them. It can't
be undone, and iii's rules for agents deny it to them. How far the engine's own counts were read stays until the engine
starts again, so that nothing thrown away is counted anew. The tokens and the cost are the harness's and stay there.

## Configuration

There is none.
