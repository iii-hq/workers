# Changelog

## 0.5.0

- **`iii-canvas`**, a new skill: the screens of a design, a prototype or a new UI are agreed on before the code, on a
  canvas of the engine's `canvas` worker, which the user sees, plays and writes notes on in the iii app. It works in an
  iii conversation, where the notes come back as a message, and in a plain terminal, where the agent waits for them
  with `canvas::notes::wait`. It uses the conversation's own engine and id when there is one, offers to add the worker
  when it is missing (it brings `browser` and `ui-runtime`; the browser that makes the pictures is the user's to
  download), reads the worker's own guide instead of repeating it, pulls what a canvas has in one block that changes
  nothing (folder, screens, what was decided, the last rounds and their notes), saves by functions or by the files of
  the canvas's folder, and takes the agreed canvas into the code. The `iii base` profile lists it.

## 0.4.1

- **`native-ui`** and **`iii-native-ui`** settle where the person opens the screen before writing it. The ADE doesn't draw a
  native screen and the iii app doesn't show an ADE page, and neither skill said so: a person in the ADE got a screen they
  couldn't see there. `native-ui` reads where the conversation comes from (`session::get`, `metadata.surface`): in the iii
  app it goes on and says where the screen opens, and in the ADE it lets the person choose between it and an ADE page.
  Claude Code can't tell where its user is, so it asks when they didn't say.

## 0.4.0

- The kit brings the **`ui-simulator`** worker, which shows and uses a worker's screen on a phone, a tablet and a computer,
  and at every width between them, before a person opens it. Installing the kit adds it to the compose file.
- **`native-ui`**, a skill for iii's own agents: the same screen as `iii-native-ui` makes, with function calls only.
  `iii-native-ui` runs the `iii` CLI in a shell, which the harness doesn't let its agents do.
- **`iii-native-ui`** looks at the screen with `ui-simulator` before the worker starts, and says how a page follows its
  width. It said "no layout per device", which gave a computer the phone's page, stretched.

## 0.3.3

- **`iii-native-ui`** takes the SDK from npm. It copied it from one commit of `iii-hq/workers` written in the skill,
  which had catalogues 1 and 2 while the skill taught up to 5: the components from 3 on weren't there. The worker's
  workspace also exempts the SDK from pnpm's minimum release age, which takes an older version without a word, and the
  build block says when npm has a newer one. `git` is no longer needed. A worker that holds a copy keeps it until the
  user says otherwise.

## 0.3.2

- **`iii-backend`** follows `iii/base` 0.1.3: one worker per domain, in the language of the domain's ready library. It
  said all of a project's own code is one worker, with a module per business context, and Rust by default. Each domain's
  worker now registers only its own functions and applies its own migrations, in Rust where no library decides;
  existing code is not split unasked. A step two domains must both take is a row in the caller's transaction,
  enqueued after the commit and again on a schedule until it is marked sent, to a queue defined with
  `queue::define`, no longer a topic. The compose example and "Ready for iii cloud" speak of several
  workers: `cloud.build` is one command run in every worker's folder, and each worker waits for the database when
  it starts. The README states the same rule.

## 0.3.1

- **`iii-native-ui`** knows the catalogues past 2: what each one added up to catalogue 5 (time and data: `Countdown`,
  `Timeline`, `Dial`, `HeatGrid`, `Slider`, `TimePicker`, `Sentence`, `DataGrid`, `ValueView`, `Diff`, `Treemap`,
  `Flow`), that an app declares the lowest it needs and the worker serves the same number, and that times go to the
  iii app as instants, which it writes in the person's zone (a day's start comes from the worker, given
  `iii.env.timeZone`). It said only catalogue 2, so an agent had no word for the newer pieces.

## 0.3.0

- **`iii-cloud-deploy`**, a new skill: the first deploy of an iii backend to iii cloud, done by the agent with the
  person acting at five moments only (the account at cloud.iii.dev with **Continue with GitHub**, the worker's
  sign-in code, **Create** on the iii cloud page, the keys, **Deploy**). It suggests iii cloud once, when the backend
  works or the person asks where to host it; installs the `iii-cloud` worker on the person's own engine (never in
  the project's compose file, and always with `--engine`, since `iii call` in the project's folder reaches the
  project's engine); checks iii cloud's plan on the copy the page prepares and fixes the agent's problems there;
  lists the keys by name with where to get each, for the person to type on the page; follows the deployment (and,
  when a newer one replaces it, the one that replaced it) and calls the health path before it says the app works. It
  never sees a secret and never calls the page's own functions.
  - **A project already in iii cloud** gets its copy before the check, which refuses to run without one
    (`NO_PROJECT`): the person picks the environment on the page ("<project> is already on iii cloud") and presses
    **Open <environment>**; with no console, the agent asks which environment and prepares a separate copy of it
    (`iii-cloud::project::use`, `mode: worktree`), never the person's own folder.
  - **The engine for the worker** is never chosen for being the compose project of the folder the agent works in:
    when several engines answer, the agent asks which is the iii app's. The engine discovery of every skill now
    starts with a `HERE=` line; `iii-storage`, `iii-database` and `iii-native-ui` keep preferring the folder's own
    engine, as before.
  - A missing lock is written with `iii compose build`: iii has no `iii compose lock`.
  - **The project it works on is the folder's:** when the worker still has another project open, the status says
    so and the person presses **Open** on this project's row of the page, so the check never runs on the other one.
    The environment and the address it calls at the end come from a status read after the copy is ready.
  - **The deployment it follows is the one of the checked commit** (or the commit given, for production), never the
    newest one listed: a status whose refresh failed keeps an older list. A status that fails is said as such, and
    production is selected in the worker before its deployment is followed and its health called at its own address.
  - **Keys read through `secrets`** (`secret://NAME`) are in the list of values the person sets; with an `iii-cloud`
    worker that lists only `${NAME}` uses, the agent reads them from the compose file iii cloud uses.
  - **A second login to a database an environment already has** is attached in the console's plan (**Attach
    database** on the connection's row of Resources); the page's row then reads **Attached**.
  - The `warning:` line iii 0.27 can print before an answer is left out of what the blocks read.
- **`iii-backend`**: a new section 10, "Ready for iii cloud", so a backend it builds deploys with no change: the
  `cloud:` block from the start (`rbac-proxy` at `/`, the `http` routes under `/api` with `strip: false`, a health
  route), the locks committed, every key a `secret://NAME` named in the config of the container that reads it (iii
  cloud reads the compose file, not the code, to fill its own `secrets` vault), invariants in constraints and triggers
  rather than in a narrower database role (on iii cloud every connection of a database logs in as its owner),
  migrations when the worker starts (iii cloud runs no `scripts.pre_run`) after waiting for the `database` worker (on
  iii cloud it starts in another pod), a compiled worker's binary path with no `${VAR}`, and nothing kept on the
  worker's disk. The layout, the compose example, the anti-patterns and the checklist follow. A project built with
  0.2.4 stopped on each of these at its first deploy: its two database roles became two databases, the code's defaults
  held its key references, and it had no lockfile.
- **`iii base`**: the skills index lists `iii-cloud-deploy`.

## 0.2.4

- **`iii base`**: Claude Code's own sign-in is managed by iii (tmux's Claude Code accounts, signed in from the iii
  app or the ADE): the agent never tells the person to run `claude` or `/login`, or to set `CLAUDE_CONFIG_DIR`. A
  Claude Code child that failed on its sign-in runs again once on its own; once its account is signed in, the agent
  retries it with a `harness::spawn` into the same `session_id`, since agents cannot call `harness::retry`. An agent
  once read Claude Code's "Not logged in · Please run /login" in its child's failure and sent the person into a
  Claude Code session to sign in.

## 0.2.3

- **`iii base`**: `iii` always runs a sub-agent (`harness::spawn` without `harness`), although
  `harness::harnesses::list` reports `delegation: false` for it: the flag is only about external harnesses. The old
  sentence let an agent with no external harness read the flag as "cannot spawn" and do the whole job alone.

## 0.2.2

- **`iii base`**: "A tool the user names" delegates first. A ready external harness (Claude Code and the like) runs
  with the person's own tools, integrations and signed-in accounts, which the agent cannot see, so it gets the whole
  job: reach the tool with its own means, ask the person to sign in when needed, do the work there and check it, or
  stop and report what it tried without making a substitute. The agent opens no browser, installs nothing and asks
  nothing before that child has tried; its own search and browser session are the path only without such a
  harness. In 0.2.1 the agent, with the tool out of its own reach, tried its own browser and asked the person to
  install one while a ready Claude Code child was never tried. The profile test now reads the section without its
  line breaks.

## 0.2.1

- **`iii base`**: a tool, product or service the user names for the work (a design app, a platform, a provider) is
  part of the deliverable. A new section, "A tool the user names", has the agent look for real access first (a
  function or installable worker, a ready harness that checks and reports, a web app driven in an interactive
  browser session with the person signing in) and, when no path works or one needs the person, ask with
  `harness::ask` before doing anything else. 0.2.0's plan B ("if it is not reachable, say so and do Y") let the
  agent decide alone that a named tool was out of reach after one empty function search, build a substitute, record
  the swap as an assumption and tell the child it had no access nobody had tested. The plan B no longer replaces a
  named tool unless the user chose it, the swap is never a recorded assumption, and it joins the refusals.

## 0.2.0

- **`iii base`** (`agents/iii-base.md`), the kit's first agent profile. It coordinates work across agent harnesses
  (Claude Code, Codex, OpenCode, pi and others) as sub-agents: it lists the harnesses that are ready and can delegate
  (`harness::harnesses::list`), writes the context into the project (the spec, downloaded references, the decisions)
  and points the `task` to those files, spawns one `harness::spawn { harness }` per workstream, ends its turn until
  each child's notification arrives, takes to the user only the questions that change the deliverable
  (`harness::ask`), checks the deliverables with `coder::*` before it reports, and refuses to invent a harness, a
  model, an access or a function id. Its skills index points Claude Code children to this kit's skills by name and
  other harnesses to the skill file's path. Delegating to another harness needs harness 1.21.0 or later; it extends
  the bundled `default` profile and installs no worker.

## 0.1.1

- **`iii-backend`**: the project's own code is one worker, with one module and one function prefix per business
  context. A worker of its own is only for a capability the registry lacks that other projects can reuse as it is,
  such as an adapter for an external API, a protocol or a file format, kept free of the project's business rules.
  0.1.0 asked for one domain worker per business context, which split even a small app into a worker per area. The
  skill now notes that a function's prefix is a name, not a process; the layout, the compose example, the
  anti-patterns and the checklist follow, and moving a module to its own process waits for a measurement.

## 0.1.0

- **`iii-backend`**: how to design and build a lean backend on iii 0.28. Every infrastructure need goes to a registry
  worker (`database`, `storage`, `state`, `http`, `queue`, `cron`, `secrets`, `rbac-proxy`…) added with
  `compose::add`, never a driver, ORM or SDK in project code; one domain worker per business context owns its
  tables and announces changes through a `private` `x::on-changed { id, revision }` after the commit. Live updates
  use observable functions (not the deprecated `iii-stream` and `pubsub`), with `iii-browser-sdk` through
  `rbac-proxy`: an authentication function, a middleware and an observer hook that take the tenant from the session,
  and clients that observe first, read, apply by revision and read again on reconnect. It weighs Rust for domain
  workers (its skeleton is checked against `iii-sdk` 0.28.0) and the options for native mobile apps. A design guide:
  it runs no command.
- The other three skills point to `iii-backend` where design questions start, and `iii-native-ui`'s example pins
  `iii-sdk` 0.28.0.
- **`iii-storage`**, the first app skill. A Claude Code agent on the engine's machine uploads a file to the engine's
  storage and gives the user the key, a signed download link (24 hours) and an `iii://storage/<bucket>/<key>` link that
  opens the file in the iii app's Storage. It finds the engine by itself (the one the user names, iii's default
  address, else `iii ps --json`, asking when several qualify or one does not answer), uses the engine's own buckets
  (asking when there are several, stopping when there are none), never overwrites a key (`-2`, `-3`…), checks the
  stored size (a short copy is reported by key, never deleted on its own), and refuses obvious secret files and key-
  or token-shaped text, also inside archives and in a folder before it is packed.
- **`iii-database`**: the agent works with the engine's databases through the `database` worker, so the iii app's
  Database shows it (an open table's "Table changed", the connection's Logs). It lists the connections and asks
  which one when several qualify, reads the schema and runs read-only queries with a row limit (stopping when two
  columns share a name), runs writes as one transaction, and saves a query as a formatted `.sql` file in the
  connection's queries folder, which the app lists under Queries. A batch that removes or overwrites data or
  structure runs only with the code the block printed for it, after the user's yes; a write with no answer in time
  is reported as unknown, never retried blindly. It never manages connections or passwords.
- **`iii-native-ui`**: the agent gives a worker its own native screen in the iii app. It copies the native UI SDK
  at a pinned commit from the public workers repository into the worker (never replacing a changed copy without a
  yes), writes the app from templates (TSX, tests in the SDK's test host), serves it with an internal
  `<ns>::native-ui` function (descriptor and bundle, hot reload with `NATIVE_UI_WATCH=1`), asks before starting,
  stopping or restarting any worker, and checks the descriptor, the icons and the bundle's sha256 the way the app
  does.
