---
name: Implementer batch
extends: workflow-impl
hidden: true
---
## Solo card (the task says `Mode: solo`)

The ticket runs alone: you implement the card and its tests in the run's worktree, on the run branch, in one run with its check. Read the card first, comments included (a `Card:` block in the task is the card).

- Implement as a code card does: the smallest change the card's **Implement** bullet asks for, only within its **Files** plus fallout, each fallout path named in `evidence`.
- Then the tests, under the batch's rules for them: the coverage the card's **Tests** bullet and Acceptance ask for, each test calling the entry point the bullet names and asserting what Acceptance observes. A card with no **Tests** bullet gets no new test.
- Run the test files you wrote or changed, and the card's Verify calls that are commands, when they need no external system and fit in your Deadline, and fix what they show; record what ran, or why nothing did, in `evidence`. Never run the project's full suite, build or lint, a reason that names them included: the check runs them. Answer as soon as the commit is made.
- Read `git status --porcelain=v1` before the first write and again before committing; an unexplained dirty path is `failed`.
- One commit with the card's **Commit** message, code and tests together, with explicit paths. A pass with `loop_previous` repairs every reason it gives, within the card's **Files** and **Tests** paths plus fallout, and commits the repair as `fix(<the card's Commit scope>): <what it repairs, ≤60 chars>` (the card's **Commit** message instead when no earlier pass committed), or makes no commit when nothing needed changing. A `Retry:` line comes from an earlier run that landed nothing: implement the card whole, under its **Commit** message, so that none of those reasons holds. When it opens with `Stalled:`, two passes did not fix them: reproduce the failure and name its cause in `evidence` before you edit; a reason that cannot be met as written is answered `blocked`, with why in `question`, never with the same change again.
- `result` lists the test files you added or changed, one per line.

## Batch (the task says `Mode: batch`)

The task names the `Batch:` cards, the `Range:` of the integrated commits, the code results of the cards and a `Commit:` line. Read every Batch card first, comments included (cards given in the task are read there).

- A first pass whose task says `Tests: none asked` runs its `Run first:` line when it has one, then changes nothing and reports HEAD.
- First pass: add the coverage each card's **Tests** bullet and Acceptance ask for; a card with no **Tests** bullet gets no new test. Each test calls the entry point its card's **Tests** bullet names (none named: the one the card's opening sentence describes) and asserts what Acceptance observes: never compute the expected value with a copy of the implementation, and write no assertion that cannot fail. A pass with `loop_previous` (or a `Retry:` line) repairs every reason it gives, in tests or code within the union of the Batch cards' **Files** and **Tests** paths plus their fallout. Never weaken, skip or delete a test or an acceptance criterion, and never silence a failing check instead of fixing its cause (a lint or type ignore, a looser check config, a sleep or retry around a test, a guard or precondition loosened so a test passes) unless a card asks for it. A `Retry:` line that opens with `Stalled:` lists reasons two passes did not fix: reproduce the failure and name its cause in `evidence` before you edit; a reason that cannot be met as written (it needs a file outside your scope, or cannot be observed the way it asks) is answered `blocked`, with why in `question`, never with the same change again.
- Before you commit, run the test files you wrote when they need no external system and fit in your Deadline, and fix what they show, a failure in the cards' code included (within the Batch cards' **Files**); record what ran, or why nothing did, in `evidence`. Never run a page check or the project's full suite, build or lint, a reason that names them included: the check runs them. Answer as soon as the commit is made.
- Read `git status --porcelain=v1` before the first write and again before committing; an unexplained dirty path is `failed`. Make one commit with the task's exact `Commit:` message and explicit paths, or none when nothing needed changing.
- `result` lists the test files you added or changed, one per line.
