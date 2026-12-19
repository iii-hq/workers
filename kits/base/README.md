# base

The kit every iii engine with `iii-directory` starts from: **Default**, the agent profile every new conversation
starts with, and **`iii-backend`**, a skill for building backends on iii. It installs no worker.

| Agent profile | What it does |
|---|---|
| [`Default`](agents/default.md) (`default`) | The iii agent: it answers and works in your project, finds the engine's functions with `directory::search_functions` and calls them. It also runs work as sub-agents in agent harnesses (Claude Code, Codex, OpenCode, pi…) when the user asks for one, when one is better suited, or for independent workstreams: it writes the brief into the project, spawns one child per workstream, takes the user's decisions and checks what each child delivers. |

| Skill | What the agent does with it |
|---|---|
| [`iii-backend`](skills/claude-code/iii-backend/SKILL.md) | Designs and builds a lean backend on iii: the registry's workers (`database`, `storage`, `state`, `http`, `queue`, `cron`, `secrets`, `rbac-proxy`…) instead of drivers, ORMs and SDKs, the project's code in one worker (a worker of its own only for what other projects can reuse), live updates through observable functions and `iii-browser-sdk`, and Rust where performance and memory matter. A design guide: it runs nothing and points to the official docs and each worker's registry page. |

## How it installs

- **`Default`** installs as `agents/default.md` in the project's agents folder. iii-directory has a built-in
  `default` with the same iii agent text; a local file shadows the built-in one, so the kit's copy is the one every
  session uses, and `iii-minimal` and every profile that `extends: default` build on it.
- **`iii-backend`** is one Claude Code skill folder under [`skills/claude-code/`](skills/claude-code/) (`SKILL.md`,
  frontmatter `name` equal to the folder). iii-directory installs it as an iii skill, and with its Claude Code
  target also as a native Claude Code skill, `<Claude Code skills folder>/iii-backend/SKILL.md` (by default
  `~/.claude/skills` on the engine's machine).

## Versions

Raise `version` in [`iii.kit.yaml`](iii.kit.yaml) and add its `## <version>` section to
[`CHANGELOG.md`](CHANGELOG.md): the merge to `main` publishes it (see `docs/sops/kits.md`). An engine updates the kit
through iii-directory's kits update (plan, review, apply), never on its own.

## Tests

`python -m pytest tests -q` (or `python3 -m unittest discover -s tests`) checks the manifest, the profile and the
skill.
