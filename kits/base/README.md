# base

The kit every iii engine with `iii-directory` starts from: **Default**, the agent profile every new conversation
starts with, and two skills: **`babysit`**, which watches one thing for a chat until it is done, and **`iii-backend`**,
for building backends on iii. It installs no worker.

| Agent profile | What it does |
|---|---|
| [`Default`](agents/default.md) (`default`) | The iii agent: it answers and works in your project, finds the engine's functions with `directory::search_functions` and calls them. It also runs work as sub-agents in agent harnesses (Claude Code, Codex, OpenCode, pi…) when the user asks for one, when one is better suited, or for independent workstreams: it writes the brief into the project, spawns one child per workstream, takes the user's decisions and checks what each child delivers. |

| Skill | What the agent does with it |
|---|---|
| [`babysit`](skills/claude-code/babysit/SKILL.md) | Watches one thing until it is done: a pull request, an issue, a channel or a person, a website, a mailbox. From a link or a description it finds the worker that watches it, observes the worker's event before it starts the watch, says when it stops, acts on each notification within what it was asked, and ends the watch. It never polls: when no worker here can watch the thing, it names the one to install and asks. Say "babysit this" with a link, or name it: `/babysit` in Claude Code, `$babysit` in Codex. It needs a chat of iii, or a coding agent that iii started: one started by itself has no iii session to come back to, and the skill says so. |
| [`iii-backend`](skills/claude-code/iii-backend/SKILL.md) | Designs and builds a lean backend on iii: the registry's workers (`database`, `storage`, `state`, `http`, `queue`, `cron`, `secrets`, `rbac-proxy`…) instead of drivers, ORMs and SDKs, the project's code in one worker (a worker of its own only for what other projects can reuse), live updates through observable functions and `iii-browser-sdk`, and Rust where performance and memory matter. A design guide: it runs nothing and points to the official docs and each worker's registry page. |

## How it installs

iii-directory installs the kit by itself in every project that does not have it, and only writes files that are free:
what is already there is kept. Removed, it stays removed until someone installs it again.

- **`Default`** installs as `agents/default.md` in the project's agents folder. iii-directory builds its own built-in
  `default` from this same file, for projects without the kit; the installed file shadows the built-in one, and
  `iii-minimal` and every profile that `extends: default` build on it.
- **Each skill** is one folder under [`skills/claude-code/`](skills/claude-code/) (`SKILL.md`, frontmatter `name` equal
  to the folder). iii-directory installs it as an iii skill, listed in every chat of iii's own harness and named there
  as `/skill:iii/base/claude-code/<name>`, and copies it for the coding agents found on the engine's machine: to
  `~/.claude/skills/<name>/` for Claude Code, and to `~/.agents/skills/<name>/` for the others (Codex, OpenCode, Gemini
  CLI, GitHub Copilot CLI, pi).

## Versions

Raise `version` in [`iii.kit.yaml`](iii.kit.yaml) and add its `## <version>` section to
[`CHANGELOG.md`](CHANGELOG.md): the merge to `main` publishes it (see `docs/sops/kits.md`). An engine updates the kit
through iii-directory's kits update (plan, review, apply), never on its own.

## Tests

`python -m pytest tests -q` (or `python3 -m unittest discover -s tests`) checks the manifest, the profile and the
skills, and the grader of [`evals/babysit`](evals/babysit/README.md). That eval shows whether a real model follows
`babysit`; it is run by hand against an ADE, not in CI.
