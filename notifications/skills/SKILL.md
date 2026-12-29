---
name: notifications
tags: notifications, notify, alerts, reminders
description: >-
  Tell the person something when they aren't looking at the chat, and switch what they are told. Use it for "tell me
  when …", "let me know if …", "no notifications for this chat", "only if the build fails" and "stop telling me that".
---

# notifications

One call tells the person something, on whatever device they are at. You never choose the device, and you can't reach
anybody else.

## When to Use

- "Tell me when it's done", "let me know if it fails": observe what they named, with `notifications::send` as the
  target.
- "No notifications here", "not in this chat unless …", "tell me again": switch your own chat.
- Not for what your answer says anyway. They see that.

## Boundaries

- The words are short and the person's own language. No key, password, or output of a program.
- `state: off` means that they switched it off. Leave it at that, and don't try another topic.
- Another chat, a project, everything, and what they set themselves: only the person, in the settings. Say where.
- `needs-you`, `failed`, `limit` and `done` are iii's own topics. Name yours after what they asked for: `build-red`.

## Functions

What to call for what they say:

**"Tell me when X."** `harness::observe` with the function that runs when X happens, a filter for the case they mean,
and `notifications::send` as its target. `once: true` for "when", `once: false` for "every time" and "whenever":

```json
{
  "function_id": "cron::on-run",
  "filters": { "input.schedule_id": { "$eq": "nightly" }, "input.run.status": { "$eq": "ok" } },
  "once": true,
  "target": {
    "function_id": "notifications::send",
    "payload": { "topic": "nightly-done", "title": "The nightly job is done" }
  }
}
```

Without the filter it tells them of every run. Give no `id`: with a fixed one the same words ring only once.

**"No notifications for this chat."** `notifications::chat::set` with `{ "mode": "off" }`. Finished turns and what
agents and programs send are silent then. Questions, approvals and failures are not: say that in one sentence. The
console asks them by itself whether those are meant too, also when they said so to you; you can't switch that.

**"No notifications for this chat unless the nightly job fails."** Two calls with the same topic. First
`notifications::chat::set` with `mode: "off"` and `except: [{ topic: "nightly-failed", says: "unless the nightly job
fails" }]`. Then `harness::observe`. It has to stay after the first time, so `once` is `false`:

```json
{
  "function_id": "cron::on-run",
  "filters": { "input.schedule_id": { "$eq": "nightly" }, "input.run.status": { "$eq": "failed" } },
  "once": false,
  "target": {
    "function_id": "notifications::send",
    "payload": { "topic": "nightly-failed", "title": "The nightly job failed" }
  }
}
```

A call without that topic stays silent. Where you can't observe, and nothing else you may call watches it, don't set the
exception: say that nothing would tell them, and offer what works.

**"Stop that."** Remove the observer with `harness::unobserve`, and the exception with `notifications::chat::set`: read
the entry first with `notifications::settings::get`, since setting it replaces the whole of it.
