---
name: control-plane
tags: control-plane, activity, inventory, resources, attention, commands
description: >-
  See everything that runs on this machine in one place: agent sessions,
  workflow runs, shell jobs, browser sessions and workers, who started each,
  what it uses, and what needs a person. Read it with the `control-plane::*`
  functions; act on it only through the preview/execute gateway.
---

# control-plane

The `control-plane` worker keeps one inventory of the **activities** on this
machine. Workers that run things (the harness, workflow, shell, browser and
cron workers) publish their activities to it; the control plane stores them,
links them to whoever started them, and lets a person act on them. It
coordinates and never runs anything itself: every action goes to the worker
that owns the activity.

Install it with `iii call compose::add worker=control-plane`.

## Read the inventory

- `control-plane::activities::list` — what runs now (`filter.state` is `active`
  by default; use `terminal` or `all` for what ended). Filter by `project_id`,
  `kinds`, `provider`, `owner_type`, `root_id`, `management` or `text`.
- `control-plane::activities::get`, `::graph`, `::history`, `::explain` — one
  activity, the tree around it, its transitions, and why it exists.
- `control-plane::attention::list` — items that need a person (approvals,
  questions, failures, resource warnings).
- `control-plane::resources::summary` — machine pressure and the top consumers.
- `control-plane::status` — whether the control plane is `starting`,
  `reconciling` or `ready`.

## Act

An action is two calls: `control-plane::commands::preview` shows what would
stop and what would be kept, `control-plane::commands::execute` runs that
preview. Agents may act only on the tree of their own session. Answering an
attention item and changing sharing or policies are for people only.

## What it keeps private

Only ids, names and states of work: never command lines, environment,
prompts, output or file contents.
