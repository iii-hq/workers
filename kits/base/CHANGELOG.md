# Changelog

## 0.2.0

- **`babysit`**, a new skill: say "babysit this" with a link or a description, and the chat is told when that thing
  needs it, until it is done. The agent finds the worker that watches such a thing by its functions
  (`<worker>::<thing>::watch` and `on-event`), observes the event before it starts the watch, says when it stops,
  observes again after each notification, checks that the watch still runs, and ends it when the job is done. An event
  without a watch, such as new mail, is observed with filters and an end. When no worker here can watch the thing, it
  names the one to install and asks; it does not check in a loop instead.

## 0.1.2

- **Default speaks of observers, not wakes.** `agents/default.md` now says an observer with no `target` notifies the
  session, that an observer you create on the work in a turn makes that turn's children report only their failures,
  and that a child is finished once it is no longer `observing` (`expects_wake` on a harness before 1.23.6), where it
  said you arm a wake and checked `expects_wake`. The rules and their conditions are unchanged.

## 0.1.1

- **A child spawned at the session's 64-observer limit is no longer left to chance.** Default counts its wakes and
  timers against the limit too (`harness::observe` refuses one more), checks `harness::observers::list` before
  spawning and spawns no more children than there are free observers. When a spawn still says "No report will
  come", it follows the child with a deadline timer (which leaves the other children's reports as they are), freeing
  for it only an observer it no longer needs, never another child's report, or waiting for a report to free one.
  When the timer fires it reads `harness::status { session_id, verbose: true }` and takes an `iii` child's `result`
  as its report only for the turn the spawn started, once that turn has ended and no wake of the child's own is
  left (`expects_wake` false); an external child's status has no result, so near the limit its `task` names a
  result destination, read once it has ended. It removes the timer when the child ends or the user stops the
  work. Before, it armed a wake that the limit refused, or waited to check the child "when it next acted", which
  nothing triggered.
- **A child in the `iii` harness gets the skill's id as well as its path**: it may have no file reader loaded, and
  reads the same file with `directory::skills::get`.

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
