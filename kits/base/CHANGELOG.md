# Changelog

## 0.1.1

- **Default speaks of observers, not wakes.** `agents/default.md` (and the iii-directory prompt it starts with) now
  says an observer with no `target` notifies the session, and that an observer you create on the work in a turn makes
  that turn's children report only their failures, where it said you arm a wake. The rules and their conditions are
  unchanged.

## 0.1.0

- **`Default`** (`agents/default.md`), the agent profile every new conversation starts with, now shipped as a kit:
  the iii agent of iii-directory's built-in `default` (the same text, byte for byte), plus how to run work as
  sub-agents in other harnesses (Claude Code, Codex and others), from `iii base` in `iii/app-skills`: when to
  delegate and when to do the work itself, the brief written into the project, a tool the user names never swapped
  without asking, the child's lifecycle, the user's decisions, checking what each child delivers, and how to hand a
  child a skill. It preloads the five functions it delegates with (`harness::harnesses::list`, `harness::spawn`,
  `harness::status`, `directory::skills::list`, `directory::skills::get`). Installed, it shadows the built-in
  `default`, so `iii-minimal` and every profile that `extends: default` build on it.
- **`iii-backend`**, the design guide for lean backends on iii workers, without iii cloud: no `cloud:` block, no
  deploy section and no other skills to point to. It keeps the `secrets` worker and `secret://NAME` references,
  says to keep nothing on the worker's disk and to retry the first `database::*` call while the resource workers
  start. Its live-list example reads every page of `orders::list`, and a notice applied while the list is being
  read keeps its newer revision.
