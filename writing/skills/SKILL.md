---
name: writing
description: >-
  Write a short title for any text (a note, a capture, an email) with the
  project's one small writing model, without a conversation and without choosing
  a model.
---

# writing

`writing::title` names a text the way a person would label it, so they recognize it weeks later. Its registered description says how to call it.

It needs `llm-router` with a provider that is signed in.

## When to Use

- A worker saves something a person wrote or said and needs a title for it.
- A list shows texts that have no name of their own.

## Boundaries

- It only returns the title. Saving it is the caller's job.
- It does not answer, summarize or translate a text. Use `router::complete` for other model calls.
