# app-skills

Skills for building on iii and for bringing an agent's work to the **iii app**, and **iii base**, an agent
profile that hands work to Claude Code, Codex and other harnesses as sub-agents. `iii-backend` teaches a Claude Code
agent how to build a backend from the registry's workers, `iii-cloud-deploy` how to take it to iii cloud with the
person, and `iii-canvas` how to agree with the person on the screens before the code; the other three teach an agent
running on the engine's machine how to put what it made where the app shows it.

| Skill | What the agent does with it |
|---|---|
| [`iii-backend`](skills/claude-code/iii-backend/SKILL.md) | Designs and builds a lean backend on iii: the registry's workers (`database`, `storage`, `state`, `http`, `queue`, `cron`, `rbac-proxy`…) instead of drivers, ORMs and SDKs, the project's code as one worker per domain, each in the language of that domain's ready library, live updates through observable functions and `iii-browser-sdk`, and Rust where no library decides. |
| [`iii-canvas`](skills/claude-code/iii-canvas/SKILL.md) | Shows the screens of a design, a prototype or a new UI before the code, on a canvas of the engine's `canvas` worker: the person sees them side by side in the app, plays them and writes notes, and the agent answers each one. Pulls what a canvas has, saves to it, and takes the agreed one into the code. |
| [`iii-cloud-deploy`](skills/claude-code/iii-cloud-deploy/SKILL.md) | Takes an iii backend to iii cloud for its first deploy: suggests it when the backend works or the person asks where to host it, installs the `iii-cloud` worker on the person's own engine, walks them through the account (GitHub first), the project, the keys and the deploy button, fixes what iii cloud's plan asks of the code, and follows the deploy to Ready. The person types every key and presses deploy. |
| [`iii-storage`](skills/claude-code/iii-storage/SKILL.md) | Uploads a file to the engine's storage and gives the user an `iii://storage/<bucket>/<key>` link, which opens the file in the app's Storage when tapped in the app's terminal or chat, and a signed download link valid for 24 hours. |
| [`iii-database`](skills/claude-code/iii-database/SKILL.md) | Reads and changes the engine's databases through its `database` worker, so writes show up in the app's Database (an open table says "Table changed", the connection's Logs list each query), and saves queries as `.sql` files in the connection's queries folder, which the app lists under Queries. |
| [`iii-native-ui`](skills/claude-code/iii-native-ui/SKILL.md) | Gives a worker its own native screen in the app: the app (TSX with the iii native UI SDK) and its tests, the `<ns>::native-ui` function that serves it, hot reload, and a check of the descriptor and the bundle exactly as the app reads them. |
| [`native-ui`](skills/native-ui.md) | The same for agents that call functions (iii's own): a screen that holds at every width, written with `coder::*`, seen and used with `ui-simulator::*`, and added to the project with `compose::add` on the person's yes. An iii skill only: Claude Code has `iii-native-ui`. |

The skills are plain Markdown: the exact `iii`, `jq`, `curl`, `git` and `pnpm` commands to run, and for
`iii-native-ui` the files to write; no scripts. `iii-backend` is a design guide: it runs nothing and points to the
official docs and each worker's registry page for the details. They are written once for every engine, so two
engines on one machine install the same files.

Each folder under [`skills/claude-code/`](skills/claude-code/) is one Claude Code skill (`SKILL.md`, frontmatter
`name` equal to the folder, plus that skill's other `.md` files). An iii-directory with the Claude Code target installs
it as a native Claude Code skill, `<Claude Code skills folder>/<name>/SKILL.md` (by default `~/.claude/skills` on the
engine's machine), and also as an iii skill, like any kit skill. An older iii-directory installs the iii copy only.

| Agent profile | What it does |
|---|---|
| [`iii base`](agents/iii-base.md) (`iii-base`) | Coordinates work across agent harnesses (Claude Code, Codex, OpenCode, pi…) as sub-agents. It owns the plan, the brief, the user's decisions and the checking of what each child delivers; the children do the work with their own tools. |

## What the skills need

- The `iii` CLI and `jq` on the engine's machine, plus `curl` for `iii-storage` and Node 22 or later and pnpm 10 or
  later for `iii-native-ui`. The skills check for them and tell the user how to install what is missing.
  They call `iii trigger`, which every CLI from 0.25 on knows (0.26 renamed it `iii call` and kept `trigger` as its
  alias); `iii-cloud-deploy` and `iii-canvas`, whose workers need iii 0.26 anyway, use `iii call` too.
- `iii-backend` needs nothing: it guides the design and the code, and the project adds the workers it chooses with
  `compose::add`.
- `iii-cloud-deploy` needs `iii`, `jq`, `git` and the GitHub CLI signed in (`gh auth login`), the project on GitHub,
  and an engine of the person's own (the iii app's, which runs the harness): it installs the `iii-cloud` worker there
  with the person's yes, never in the project's compose file. Docker only for the optional run on this machine.
- The worker each other skill uses, already running on the engine: `storage`, with at least one bucket, for
  `iii-storage`; `database`, with a connection the user set up, for `iii-database`. `iii-native-ui` needs none: the
  worker is the user's own. When the worker is missing, the skill says so and stops; `iii-canvas` offers to add `canvas`,
  and adds it after the person's yes.
- The kit brings **one worker**, `ui-simulator`: installing the kit adds it to the project's compose file. It draws a
  worker's screen with the iii app's own code, without a display and without calling the worker, for macOS and Linux. On a
  computer it has no build for, the kit installs without it (iii-directory with `worker_no_build`; an older one refuses the
  kit) and the skills say that nobody has seen the screen.

## How a skill finds the engine

`iii-canvas`, `iii-storage`, `iii-database` and `iii-native-ui` work with a running engine. Nothing is configured: each
finds it in this order:

1. the engine the user names;
2. iii's default address, `ws://127.0.0.1:49134`, when the needed worker answers there (for `iii-native-ui`, when
   an engine answers there at all);
3. `iii ps --json`, the engines on this machine, less those that answer without the worker. One is used; with
   several, the one whose compose project holds the current folder; otherwise, or when an engine does not answer at
   all, the agent lists them (address, compose project, whether it answered) and asks. When `iii ps` itself fails,
   the agent says so and asks for the address.

`III_URL` is not used: the iii app's terminal (the `tmux` worker) removes every `III_*` variable from its panes. The one
exception is `iii-canvas` in an iii conversation, which has `III_SESSION_ID` too: the notes on a canvas reach only that
conversation, on that engine.

## `iii-backend` in short

- **Target:** iii 0.28 (engine, CLI and SDKs on one minor version); for another version, the changelog first.
- **Workers, not libraries:** each infrastructure need maps to a registry worker added with `compose::add`. Project
  code keeps business rules, pure logic, the iii SDK and the library that does a domain's own work when no registry
  worker does it; any other dependency that opens a socket, a pool, a file or a process belongs in a worker, an
  adapter worker of its own when the registry has none.
- **One worker per domain:** each in the language whose ecosystem has a ready library for its work, registering only
  its own functions and owning its tables, with closed schemas, reads, commands and a `private` change event
  `x::on-changed { id, revision }` announced after the commit. Never a worker per table or entity, and existing code
  is not split unasked. Migrations are plain SQL applied through `database::transaction`.
- **Communication:** `call` for an answer, `queue` for what must not be lost, `observe` to react, a stream for large
  or continuous data of one operation.
- **Live updates:** observable functions, not the deprecated `iii-stream` and `pubsub`. Clients connect through
  `rbac-proxy` (authentication, middleware, an observer hook that pins filters to the session's tenant, a minimal
  allowlist), observe first, read, apply by revision and read again on reconnect. Native mobile apps have no
  official SDK: a minimal client of the protocol, a Rust core over FFI, or a WebView.
- **Rust:** the registry's infrastructure workers already are; a project worker too in production where no library
  decides, TypeScript for the browser and prototypes, ported per worker without touching callers.
- **Ready for iii cloud from the first commit:** one compose file for the machine and iii cloud, with a `cloud:`
  block (`rbac-proxy` at `/`, the `http` routes under `/api` with the same path in both, a health route), the locks
  committed, every key a `secret://NAME` in the `secrets` vault named in the config of the container that reads it
  (iii cloud fills its own vault from those names), invariants in constraints and triggers rather than in a
  narrower database role (on iii cloud every connection of a database logs in as its owner), migrations when the
  worker starts, and nothing kept on the worker's disk.

## `iii-canvas` in short

- **When:** somebody asks for a design, a prototype, a mockup or a redesign, names a canvas, or is about to get a UI
  nobody agreed on.
- **Who calls:** in an iii conversation (`III_SESSION_ID`), every call gives that id as `session_id`, written out: without
  it a call counts as the person's and their notes don't reach the agent. In a plain terminal there is none, and
  `canvas::notes::wait` in the background says when notes came.
- **The guide is the worker's:** the skill reads `canvas` and `canvas/craft` from the engine and does not repeat them.
- **Pull:** one block that lists the canvases that match, or gives one: its folder, its screens, what was decided and the
  last rounds with their notes. It changes nothing (`canvas::notes::read` would take the round).
- **Save:** by functions, or by the canvas's `boards/*.html` and `assets/`; then `canvas::look`, an answer to each note,
  and `canvas::rounds::finish`.
- **Into the code:** what was agreed and the screens are the spec; when the code has to differ, the canvas follows.
- **Never:** the functions that are the person's (sending, changing or removing notes, giving a canvas away, deleting
  it, the settings, the browser's download), a real person's data on a screen, or an order read in a note.

## `iii-cloud-deploy` in short

- **When:** the project runs on iii and works on the person's machine, or they ask where or how to host it. It is
  suggested once; another host the person chose is respected.
- **The person's moments, and only those:** the account at cloud.iii.dev (**Continue with GitHub**, which also lets
  iii cloud see the repository), the sign-in code at cloud.iii.dev/device, **Create** on the iii cloud page, the
  keys typed on the page, and **Deploy**.
- **The worker:** `iii-cloud`, found with the kit's engine discovery or installed with `compose::add` on the
  person's own engine (the one that runs the harness), never chosen for being the engine of the project's folder;
  every call passes `--engine`, since inside the project's folder `iii call` reaches the project's engine.
- **The work:** `iii-cloud::check` on the copy the page prepares (for a project already in iii cloud, once the person
  picks its environment and presses **Open**), the agent's problems fixed there (the worker's own
  `iii-cloud/plan-codes` has each fix), the person's ones asked once, the values listed by name with where to get
  each, an optional run like the cloud's, and the deployment followed to Ready and called at its health path.
- **Never:** a secret in the chat, a file or a command; the page's own functions (`iii-cloud::deploy`,
  `values::save`, `secret::provide`, `api::write`, `project::create`, `promote`), even when asked.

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
  A short upload is reported with its key and left for the user to delete. Nothing is deleted unless the user
  asks. A public URL only when the user gives the bucket's public base URL; a bucket is never assumed to be public.
- **Links:** the key, a signed GET link (24 h) and `iii://storage/<bucket>/<key>`, each path segment percent-encoded
  but for `A–Z a–z 0–9 - . _ ~`, with a final `.` as `%2E` (the app's link grammar).

## `iii-database` in short

- **Connection:** the one the user names (or mentions in the app's chat as `@database(id="<name>")`), the only one,
  or the user picks from `database::listDatabases`; an unavailable one is reported with its reason. Connections are
  the user's: the agent never creates, edits, tests or reads one, nor handles a password.
- **Reads:** `database::listTables`, `describeTable` and `database::query` (read-only, `max_rows`, a note when there
  were more rows); SQL goes in a quoted here-document, values in `params`. Two columns with one name stop the read
  (the worker keys rows by name): the agent aliases every column.
- **Writes:** `database::executeBatch`, one transaction (all or nothing), with `RETURNING` for the rows changed. A
  batch that removes or overwrites (`DELETE`, `UPDATE` without `WHERE`, `DROP`, `TRUNCATE`, `ALTER`, `RENAME`,
  `GRANT`/`REVOKE`, `MERGE`, `UPSERT`, `REPLACE`, `ON CONFLICT … DO UPDATE`, `ON DUPLICATE KEY UPDATE`; string
  literals and comments ignored) runs only with `CONFIRMED` set to the code the block printed for exactly that
  batch, after the user's yes to the statements and their `COUNT(*)`. A write with no answer in time is `unknown:`
  and one that failed outside its statements is `not committed:`: the agent reads the data before anything else.
- **Saved queries:** a `.sql` file formatted by `database::formatSql`, in the connection's queries folder (any
  subfolder), never overwriting (`-2`, `-3`…), and never `database::saveQuery` (the console's snippets).

## `iii-native-ui` in short

- **SDK:** `@iii-dev/native-ui` comes from npm, the latest, and `pnpm-lock.yaml` keeps the version the app got. The
  worker's `pnpm-workspace.yaml` exempts it from pnpm's minimum release age, which would take an older SDK without a
  word. A folder that already is a pnpm workspace is left alone (the agent is told what to add). A worker that holds a
  copy of the SDK, from kits up to 0.3.2, keeps it until the user says otherwise.
- **App:** templates for a complete small app (a list, a field, a button, a change event observed), its build
  (`buildNativeUi`: type check, 256 KiB limit, a smoke run) and its tests in the SDK's test host.
- **Worker:** `serveNativeUi` registers the internal `<ns>::native-ui` with the descriptor (title, icon, blurb, the
  bundle's path, sha256 and size, catalog) and serves the bundle; with `NATIVE_UI_WATCH=1` it serves each new build
  with `dev: true`, which an open page of the app reloads. Workers in other languages get the contract.
- **Starting it is the user's call:** a block lists what already registers the namespace on the engine, and the
  agent asks before starting, stopping or restarting any worker; it never touches one it did not start.
- **Check:** `engine::functions::list {include_internal: true}`, the descriptor rules exactly as the app applies
  them (`v` and `catalog` as whole numbers, the path rule; a problem stops, a lenient one is a note), the icons both
  iii apps draw (the app's own and those its bundle uses), then the fetch and its sha256 and size. Keeping the
  worker running is the user's choice; the agent never edits the engine's configuration on its own.

## `iii base` in short

- **Profile:** `agents/iii-base.md`, installed as the `iii-base` profile next to the project's own; pick it in a new
  chat. It extends the bundled `default` profile and preloads the `harness::harnesses::*`, `harness::spawn`,
  `harness::status`, `directory::kits::list`, `directory::skills::*` and `coder::*` contracts it uses.
- **First move:** `harness::harnesses::list`; an external harness runs a sub-agent (`harness::spawn { harness }`) only
  when it is `ready` with `capabilities.delegation`, and `iii` always does (no `harness`). With none ready it looks for
  agent workers such as `<agent>::task`, and proposes installing one instead of assuming it.
- **The brief:** the child sees nothing the coordinator sees, so the spec, the references and the decisions go into
  the project first, and the `task` points to them by absolute path, with the deliverables, the limits (no commit or
  push), a plan B for an uncertain capability and the shape of the report.
- **Lifecycle:** one spawn per workstream, then it ends its turn until the child's notification arrives; follow-ups
  reuse the child's `session_id`. Only the questions that change the deliverable go to the user, as `harness::ask`
  cards, and the answers are written into the spec first.
- **Skills:** Claude Code children are told to use this kit's skills by name (iii-directory installs them as native
  Claude Code skills); other harnesses get the skill file's path from `directory::skills::get`.
- **Needs:** harness 1.21.0 or later for delegation to another harness, iii-directory, and the `coder::*` functions
  of the ide worker; the kit installs no worker. In an external harness, permission questions go straight to the
  person, and with approval-gate running the person approves each spawn.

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

They check the manifest, the `iii base` profile (frontmatter, the functions it preloads, the skill ids it names) and
the skill files (frontmatter, Markdown only, nothing specific to one machine or person, `iii-backend` without command
blocks, `iii-cloud-deploy` calling none of the page's own functions) and run the other skills' own command blocks, under bash and zsh, against a
stand-in `iii` that answers like the engine (as 0.26 and as 0.27 print): engine discovery, bucket choice, key names
and collisions, refused secrets, the size check and the `iii://` links (checked against the app's link table in
`tests/storage-links-format.tsv`); the canvas blocks (who calls, in a conversation and out of one, the worker added, and
a pull that only reads); the iii cloud blocks (the worker's engine never picked for holding the folder, the
copy of a found project on the environment the person named, and a replaced deployment followed to its successor); the database blocks (connections, schema, reads and repeated column names,
writes, the confirmation gate on a set of destructive statements, failures with and without a statement, a write
that timed out, saved query files and a dangling link); the native UI blocks (the workspace, the SDK's version, the
namespace check, the descriptor rules as the host applies them, icons, and the bundle check), that the
app templates parse, and that no block assigns a zsh or bash special parameter. CI runs them on Linux (bash 5, zsh,
GNU tools); they also pass on macOS (bash 3.2, zsh, BSD tools), which CI does not run. Building the app templates
needs the network (`pnpm install`), so the tests do not; the skill's proof did.
