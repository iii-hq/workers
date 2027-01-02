# The harness in iii

The harness worker, designed anew in the iii language. It is not finished: the turn loop is here, and today's harness stays in
use until the rest is. The design says what comes next.

What is here: `harness::send`, `status`, `stop`, `edit_queued`, `unqueue`, `todo`, `set-description`, `compact`, `chat-settings::get` and `set`, `autocompact::log` and `models`, `ask` with `answer`, `dismiss`, `withdraw`, `list`, `open` and `relay`,
`needs-you::list`, `filesystem::info`, `grants`, `grant` and `revoke`,
`spawn`, `session-tree`, `observe`, `unobserve`, `observers::list`, `agent::extend`, `system-prompt::get`, `function::call`, `function::resolve`, `limits::get`, `always` and `forget`, `hooks::list`, the internal `harness::turn`, the six hook points, and the events
`on-ready`, `on-turn-started`, `on-turn-completed`, `on-message-queued`, `on-compaction`, `on-ask`, `on-ask-settled`, `on-ask-relay` and `on-needs-you`. Options of `send` that belong to later parts are not read yet.
Also here: `accounts::*` with the sign-in, `harnesses::*`, `switch`, `turn::report`, `handoff::render`, `side-chat::*`, `context-items`, `limits::check` and `budget::*`.
All 61 integration scenarios pass.

How it holds together:

- `src/next.iii` decides what a turn does next, from its record and nothing else. An ordinary step, a stop and a restart take the
  same path.
- The `queue` worker keeps the steps of a conversation in order, and the `state` worker holds the record. Each write replaces only
  what was read (`state::compare-and-set`), and each run of a step signs the record. So two harness processes can overlap: the one
  that lost a step can write nothing more.
- What is written twice has the same id, so a crash in the middle repeats a write and changes nothing. A call that may have run is
  closed as interrupted.
- The worker `effects` says which calls of a step can run side by side and which may run twice. Results keep the order of the calls.
  A call that only looks runs again after a crash. Without that worker every call runs alone and once, as today.
- The engine holds a call to the limits of the conversation. A refusal tells the model what the limits lack, and which functions work
  on the same things within them.
- A conversation takes its agent profile when it begins and keeps it (`src/agents.iii`). `functions_policy` is a ceiling: every later send is
  held to it. A pattern that can't be read allows nothing (`src/patterns.iii`).
- The system prompt has what all conversations of a profile share in front (`src/prompt.iii`), and is never rewritten, apart from
  `harness::agent::extend`. When a preloaded contract (`src/preload.iii`) or a skill (`src/skills.iii`) changes, a notice says so once.
- When the provider fails in a way that can pass, the turn goes on with another step after 2, 8 and 30 seconds (`src/recover.iii`). What
  the model had said stays. No step is held meanwhile, a stop ends the pause, and the pause is written down in the scope
  `harness_alarm`, so another process ends it when this one is gone. `queue` and `cron` have nothing that runs once at a given moment.
- A result that is too large is left out, a contract that did not change is shown once, and a call that failed twice in the same way
  does not run a third time in that turn (`src/results.iii`). Contracts are kept until the functions of the mesh change
  (`src/known.iii`).
- What waits on a person is a card (`src/ask.iii`). An open card is in the record of its conversation, so an answer and what follows from it,
  the next message or the release of a held call, are one write. The scope `harness_ask` shows all cards, also those that are over.
- A call passes the hooks first and then the limits that ask (`src/approve.iii`). Whoever held a call once is not asked about it again.
  A policy without `ask` or `ask_each`, and no hook that holds: nothing waits for a person. What is beyond `allowed_effects` is refused
  by the engine, without a card.
- A call that makes others counts as the strictest of them. The contract of a function marks the fields whose functions it calls
  (`x-iii-function-ref`, as the engine reads it). `fp::pipe`, schedules, queues and the shells do not have that mark, so they are in a list in
  `src/approve.iii`. What can't be read asks.
- No call that comes from a turn through the mesh can answer a card: the turn's id goes along with every call as baggage. A shell command
  that starts `iii` itself has none, so such a command asks the person where limits ask.
- The harness claims its scopes from `state` (`src/store.iii`), so nobody reaches them with `state::*`. No agent reaches them through the
  harness's own accessors either, whatever its limits say, and the refusal says why. Only `harness_context` can be read by others.
- The worker of another harness puts its questions on the same cards (`src/foreign.iii`). An answer is handed to that worker, again after a
  crash, and the card says when it did not arrive. A turn that is ended for the worker takes its open cards back.
- "Needs you" (`src/needs_you.iii`) is one record of all that waits for a person, from cards and from the approval gate. Each change has a number.
- The folder of a conversation goes along with every call to a shell or a file (`src/folders.iii`), and what the model says about it is dropped. What
  the approval gate lets through opens a folder for that call alone, and `filesystem::grant` opens one for the conversation.
- A sub-agent is a conversation of its own (`src/spawn.iii`), held to the limits of all that lead to it: what its parent is asked about,
  the person is asked about there too. It ends with a report that wakes its parent.
  One that names no profile goes on as its parent's, with those that joined it. Its name, look and effort come from the spawn first and
  then from its profile. Its prompt has the contracts of the functions that its task names.
- `harness::observe` begins an engine observer that belongs to a conversation (`src/observe.iii`). It is in the record of that conversation,
  so what it brings (`src/fire.iii`) is counted and put in line in one write, and a harness that starts again observes again.
- A long conversation goes on from a summary of its older part. `src/window.iii` reads from the latest summary on and nothing before it.
  `src/compact.iii` makes one: when somebody asks (`/compact`), when a turn ends past its threshold, or in a step that would not fit. Once the
  reply is there, nothing that goes wrong with a summary fails the turn, and a stop ends only the summary.
- The names of attached files, the list of steps and the description stay when their messages are summarised.
- A conversation compacts by its own setting, else by that of its project, else by the global one. A sub-agent has none of its own.
- After its first turn a conversation gets a title and a description from the model of that turn (`src/titles.iii`), and one more description when
  its sub-agents have worked. Nobody waits for that, and what a person wrote stays.
- The sizes that people see are estimates until the provider has counted the prompt and the functions (`src/counts.iii`). That happens beside the
  step, once for the same content, and from the next step on they are exact.
- An account is chosen for each turn (`src/accounts.iii`): the conversation's own, that of its project, the default. A sign-in (`src/sign_in.iii`) is done by
  the worker that keeps the accounts. The harness keeps only what it was started with and how it ended, never its link or code. `src/account_usage.iii` says what is left of an account and whose
  work used it, and `src/switch_now.iii` moves what runs to another account at once.
- A conversation of another harness (`src/others.iii`, `src/harnesses.iii`) has the same record and the same queue. Its worker gets one message for each
  turn and reports how the turn ended. `src/held.iii` refuses to send where nobody would hold the agent to the limits of the conversation.
- Such an agent may use iii from its shell. Its worker asks about each command first (`src/shell_limits.iii`). `src/shell_line.iii` reads the line as
  bash does and never runs it, and `src/shell.iii` says what it does with iii: one plain call is judged as the function it names, a call in any other form
  is refused with the form to use, and what may be iii is for the person. The same reader judges `shell::exec` of iii's own agents.
- A side chat (`src/side_chat.iii`) is a fork that starts from the same prompt, so the provider's cache holds. Beside a conversation of another harness there
  is nothing to fork: it reads that conversation through two functions of its own (`src/consult.iii`, `src/consult_source.iii`), and what it
  reads goes through `src/mask.iii` before a provider sees it, after the person said yes to that provider.
- What a conversation gathered (`src/gathered.iii`) is read from its messages and those of its sub-agents, each once.
- What the agent read is kept with the time of the file (`src/reread.iii`). A file that somebody else changed after that is told once, before the
  first step of a turn and before an edit of it.
- The limits of a conversation count for it and its sub-agents (`src/budget.iii`). A ledger of the workflow worker (`src/run_budget.iii`) is above that and
  counts for many conversations: a generation takes its worst case there first, waits while others only hold the room, and settles what it used. On an
  objective, a claim of a harness that is gone is counted in full.
- Locks and mailboxes inside the process only save waiting. Nothing relies on them for order.

`sh build.sh` builds it, and `iiic test .` runs the tests of the parts. `node tests/limits.mjs <engine> <workers>` tests what a
conversation may touch on a real engine. `node tests/swap.mjs <engine> <workers>` replaces the harness in the middle of a turn on a real engine: while the model answers, while a call runs, with a stop, and with the old one killed. `node tests/recover.mjs <engine> <workers>`
lets the provider fail, and ends the harness, stops the turn or sends a message before the model is asked again.
`node tests/agents.mjs <engine> <workers>` tests agent profiles, their prompt, and what a conversation hears when something in it changes.
`node tests/cards.mjs <engine> <workers>` tests cards and hooks there, also with the harness killed while a card is open.
`node tests/needs.mjs <engine> <workers>` tests the cards of other harnesses and "Needs you", and `node tests/folders.mjs <engine> <workers>` tests
folders. Both need `approval-gate` among the workers, and the second one also `ide`.
`node tests/watch.mjs <engine> <workers>` kills the harness while a conversation waits for an observer or a sub-agent.
`node tests/compact.mjs <engine> <workers>` tests compaction there: on command, stopped, with the harness killed, with a summary that fails, and in
the middle of a turn. `node tests/projects.mjs <engine> <workers>` tests projects, titles and token counts. These need `effects/build/effects`.
`accounts.mjs`, `switches.mjs`, `tmux.mjs`, `others.mjs`, `held.mjs`, `side_chats.mjs`, `consults.mjs`, `context_items.mjs`, `shell_lines.mjs`, `reread.mjs` and
`run_budgets.mjs` in `tests/` do the same for accounts, other harnesses, side chats and the rest above. With `HARNESS=<program>` they run against today's harness, which
they were written from. Run at most four files at once: each scenario starts an engine and its workers.

Not here yet, of titles: what a title costs is not in the usage of its day.

`src/language.iii` finds the language of a text. It is the port of the `whatlang` library from `harness/iii`, with its data.
