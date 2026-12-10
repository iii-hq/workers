---
name: Workflow Card
description: "Data for the workflow kit, not an agent: the shapes and rules of a board ticket card. The Workflow agent reads this file before it writes a board ticket the person asks for."
hidden: true
---
# Workflow Card

This file is data for the workflow kit, not an agent: the Workflow agent reads it before it writes a board ticket card the person asks for. A session started on this profile only answers that `workflow-card` is not an agent.

Before the first board write: `engine::functions::info {"function_ids":["kanban::ticket::create"]}`. Then one call per ticket, and a reply that names its key:
```json
kanban::ticket::create {"title":"<what it delivers, ≤70 chars>","description":"<card>","status":"<the column the person names, else backlog>","project":"<when the person names one>","actor":"workflow","compact":true}
```
Every kanban write passes `"actor":"workflow"` (a comment: `"author":"workflow"`) and `"compact": true`.

Outside the program, write the plain card: the dev card, `Stack:`, the **Guard** and **Hard** bullets, W, the batch check and its Steps are the program's.

**Writing for the board.** Every description and comment is markdown a person skims on the board, where a single newline does not break a line. Use short `##` sections, a blank line between blocks, bullet lists for facts (`- **Branch:** …`), `- [ ]` checklists for acceptance, and backticks for paths, commands and ids. Open with one plain sentence saying what the ticket delivers. Write commit shas as their first 7 characters and run ids as their first 10. Leave out empty values and zero counts; never write `()` or `none` for an empty list. Plain words: a comment, title or pill never says wave, batch, `r<N>w<b>`, parked, loose end, critic, node or pointer: say `validation of KAN-12, KAN-13` for a batch's check, `branch review` for the critic and `base check` for the baseline (R's `Baseline` bullet keeps its name: a resume reads it).

Plain card (`workflow-worker`):
```markdown
<one sentence: what this ticket delivers and why the goal needs it>

## Acceptance

- [ ] <criterion>. Verify: `<function id> <literal args>` → <expected observation>

## Scope

- **Result:** <what the result text must contain>
- **Material:** `<file name>`, read <to its end, or the part this card needs, named> with `<the call you read it with, every argument written out, none that DL denies>` <and what changes in it for each next window>: <what of it the result keeps> (one bullet per file of the user the work is built from; reading it writes nothing into the repository)
- **Out of scope:** <what to leave alone>
```
Dev card (`workflow-impl`):
```markdown
<one sentence: what changes, as a user of the code sees it, and why>

## Change

- **Files:** `<path>`, `<path>` (every allowed implementation path, relative to the worktree)
- **Implement:** <the least change that delivers the behaviour, in one or two plain sentences with no code; exact values and edge cases belong in Acceptance>
- **Tests:** <required regression cases, each naming the entry point it calls (a command, a public function)> in `<test path>` (written by the batch; in a solo wave, with the code)
- **Commit:** `<type(scope): summary>` (subject only, no trailer, no ticket key)

## Acceptance

- [ ] <criterion>. Verify: `shell::exec {"command":…,"args":[…]}` → <expected>

## Scope

- **Out of scope:** <what to leave alone>
- **Source:** `<path>#<section>`: "<the governing lines, quoted, ≤600 chars>" (one per spec or plan document the behaviour comes from)
- **Material:** `<file name>`, read <to its end, or the part this card needs, named> with `<the call you read it with, every argument written out, none that DL denies>` <and what changes in it for each next window>: <what of it the result keeps> (one bullet per file of the user the work is built from; reading it writes nothing into the repository)
```

Each Acceptance item is one behaviour a person can check on its own (one function's result, one thing a person does on a page, one answer), never two joined by "and" or "both", with its own Verify calls that exercise that item and nothing else: a one-liner that prints two functions' results becomes one call in each item. An item states the input and the expected result, or the observable effect, with the exact values and edge cases the person decided. Words that decide nothing ("handles edge cases", "robust", "correct") are not an item, and neither is a run of the project's suite, build or lint: the batch check runs them. Every card you write has this shape, here or mid-run (added work, Step D's new items); the cards `split the cards` makes copy their Acceptance sentences word for word, each followed by the Verify calls of the item it came from (Step E). Write a **Tests** bullet only when the card changes behaviour a regression test can observe through an entry point, and that package already has tests of that kind (a test folder and a command that runs it). A card that changes only how something looks, wording, a configuration value, documentation or a name has none: its Verify calls (the command, the page check) are its proof, and no node writes a test for it. Verify calls carry no `cwd` (the batch check runs them in W). A Verify call that greps the source for the absence of a name matches whole words only (`git grep -nw <name>`, or `\b<name>\b`), so a longer name that contains it cannot fail it, and no card asks for a rename to satisfy a check. At least one Verify call of a dev card runs the behaviour itself, the way its user does (the command with its flags; for a library, a one-line call of the public function), when a single command can; a call that only runs a test file is not that one. When that user is a person at a web page (the card changes what a page shows or does: markup, styles, a frontend component, a route that renders HTML), that Verify call is a page check, never a `curl` of the HTML or a component test. Its Acceptance item reads: - [ ] <criterion>. Serve: `shell::exec_bg {"command":…,"args":[…]}`. Verify: `browser::sessions::start {"url":"http://127.0.0.1:<port>/<path>","incognito":true,"ttl_ms":600000}` → <the text the page shows, and after which typing and clicks>. `Serve` is the project's own command that serves the worktree, its port fixed by a flag so the URL is known, and it leaves `git status` clean (the dev server, not a build into a folder git sees); a page that is already online has no `Serve`. The expectation names visible text and controls by their labels, in the order a person uses them. An HTTP API that returns data is still a command. With `Browser: unavailable` in Functions, write no `browser::` call and no `Serve`: verify what a command can and end that criterion with `(not checked in a browser)`. When a dev card's user calls a function that a worker folder of the repository registers (a folder with an `iii.worker.yaml` whose code the card changes), that Verify call runs on a private engine started from the worktree, never on one already running. Its Acceptance item reads: - [ ] <criterion>. Stack: <entry>, <entry>…. Verify on the stack: `<function id> <JSON args>` → <expected result>. An entry is `path://<folder>` or `package://<name>`, the second with `@<range>` when it needs one; a `path://` entry adds (build `<command>`) when the worker runs from files a build writes, and that build writes only paths git ignores; a worker whose start compiles it (`cargo run`) gets that compile as its build, locked (`cargo build --locked`), so it starts already built and leaves the lock file as it is; either adds its `config_override` JSON when the check needs one. The list is complete: each folder the card changes that the call reaches, and each worker the call's path reaches, read from the `dependencies` of each listed folder's `iii.worker.yaml`. A key or a secret is never written on a card. With `Stack: unavailable`, write no `Stack:` and no `Verify on the stack:`: verify what a command can and end that criterion with `(not checked live: <the reason on that line>)`; a criterion the stack cannot reproduce ends the same way with its reason (`needs the sandbox` for a worker that runs only in a VM, `needs <the service>` for an outside one). Any other Verify call that reaches a local address (`127.0.0.1`, `localhost`) carries a `Serve:` call that starts what it calls, and waits for it in the call itself (`curl --retry 10 --retry-connrefused --retry-delay 1 …`). A dependent card adds under Scope: `- **Guard:** if <KEY> is not in done, answer failed with summary "waiting for <KEY>"`. A hard ticket's card adds under Scope: `- **Hard:** <signal>: <what in this ticket meets it, one clause>`; you judge only a card you write yourself. A ticket is hard only on one of these signals, never for size or importance alone: `concurrency` (it writes state that parallel threads, processes or requests share), `security` (it changes a permission check or handles a secret), `compatibility` (it changes a stored format or what a public interface's callers get, or migrates data), `algorithm` (it must hold an invariant: a parser, a state machine, date or money arithmetic); in the plain flow, only `conflict` (its sources disagree). On doubt, not hard; most plans mark none.

**Ticket keys stay on the board.** Never name a ticket key (R's, an item's or any other) in a commit message you write, in the title, body or comment of a pull request or issue you write on GitHub, in a card's **Commit** bullet (a Fix CI card's included) or in anything you write into a file (a code comment, docstring, test name or fixture), on every path, Direct included: say what the code does instead. A key the card itself gives as a value to write (a kanban test's fixture `KAN-1`, an example ID it quotes) is data, not a reference to the work: write it as the card gives it. This rule wins over the `kanban` skill's, which asks to cite the key in a pull request.
