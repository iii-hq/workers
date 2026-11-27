# app-skills

Claude Code skills that bring an agent's work to the **iii app**. Each skill teaches a Claude Code agent running on
the engine's machine how to put what it made where the app shows it.

| Skill | What the agent does with it |
|---|---|
| [`iii-storage`](skills/claude-code/iii-storage/SKILL.md) | Uploads a file to the engine's storage and gives the user an `iii://storage/<bucket>/<key>` link, which opens the file in the app's Storage when tapped in the app's terminal or chat, and a signed download link valid for 24 hours. |

The skills are plain Markdown: the exact `iii`, `jq` and `curl` commands to run, no scripts. They are written once for
every engine, so two engines on one machine install the same files.

Each folder under [`skills/claude-code/`](skills/claude-code/) is one Claude Code skill (`SKILL.md`, frontmatter
`name` equal to the folder, plus that skill's other `.md` files). An iii-directory with the Claude Code target installs
it as a native Claude Code skill, `<Claude Code skills folder>/<name>/SKILL.md` (by default `~/.claude/skills` on the
engine's machine), and also as an iii skill, like any kit skill. An older iii-directory installs the iii copy only.

## What the skills need

- The `iii` CLI, `jq` and `curl` on the engine's machine. The skills check for them and tell the user how to install
  what is missing. They call `iii trigger`, which every CLI from 0.25 on knows (0.26 renamed it `iii call` and kept
  `trigger` as its alias).
- The worker each skill uses, already running on the engine: `storage`, with at least one bucket, for `iii-storage`.
  The kit installs **no worker** (`workers: {}`): installing it never changes a project's compose file. When the
  worker is missing, the skill says so and stops.

## How a skill finds the engine

Nothing is configured. In this order:

1. the engine the user names;
2. iii's default address, `ws://127.0.0.1:49134`, when the needed worker answers there;
3. `iii ps --json`, the engines on this machine, less those that answer without the worker. One is used; with
   several, the one whose compose project holds the current folder; otherwise, or when an engine does not answer at
   all, the agent lists them (address, compose project, whether it answered) and asks. When `iii ps` itself fails,
   the agent says so and asks for the address.

`III_URL` is not used: the iii app's terminal (the `tmux` worker) removes every `III_*` variable from its panes.

## `iii-storage` in short

- **Bucket:** the one the user names, the only one, or the user picks from the engine's list
  (`storage::listBuckets`). No bucket: the agent explains how to add one (the app's Storage, **New bucket**) and stops.
- **Key:** `<project>/<YYYY-MM-DD>/<file>`, where `<project>` is the git repository's name (the main checkout's
  inside a worktree), else `files`; a folder the user asks for replaces it. File names lose accents and spaces. An
  existing key is never overwritten: `-2`, `-3`… go before the extension.
- **Upload:** a signed PUT (`storage::presignUrl`) with `curl -T`, any size; the stored size is compared with the
  file's (`storage::headObject`).
- **Safety:** obvious secret files (`.env`, keys, credentials, dumps) and text with key- or token-shaped strings are
  refused, inside archives too (member names and contents); a folder is checked file by file before it is packed.
  A short upload is reported with its key and left for the user to delete. Nothing is deleted unless the user asks. A public URL only when the user gives the bucket's public base
  URL; a bucket is never assumed to be public.
- **Links:** the key, a signed GET link (24 h) and `iii://storage/<bucket>/<key>`, each path segment percent-encoded
  but for `A–Z a–z 0–9 - . _ ~`, with a final `.` as `%2E` (the app's link grammar).

## Install

Through iii-directory, like any kit:

```bash
iii call directory::download-kit --json '{"kit":"iii/app-skills","apply":true}'
```

The iii app offers it when it connects to an engine whose iii-directory can install Claude Code skills, and it stays
in Agents → Kits, where updates and removal work as for any kit.

## Tests

```bash
python3 -m pytest kits/app-skills/tests -v
```

They check the manifest and the skill files (frontmatter, Markdown only, nothing specific to one machine or person)
and run the skill's own command blocks, under bash and zsh, against a stand-in `iii` that answers like the engine:
engine discovery, bucket choice, key names and collisions, refused secrets, the size check and the `iii://` links
(checked against the app's link table in `tests/storage-links-format.tsv`). CI runs them on Linux (bash 5, zsh, GNU
tools); they also pass on macOS (bash 3.2, zsh, BSD tools), which CI does not run.
