---
name: iii-directory
description: >-
  Discovery entry point for the engine — search the live function catalog,
  read the skills, system prompts, and agent profiles that installed workers
  ship off local disk, browse the public iii workers registry over HTTP, and
  install new worker bundles and kits (published bundles of agent profiles,
  skills and workers). Reach for it first to find out which workers exist and
  how to call them.
---

# iii-directory

The directory worker is how an agent finds its way around the engine. It exposes
five surfaces: function search (`directory::search_functions`), installed-worker
docs (`directory::skills::*`), chat identity prompts
(`directory::system-prompts::*`), reusable agent profiles
(`directory::agents::*`), and the public worker catalogue
(`directory::registry::*`). A download pulls a bundle
onto disk, and each filesystem-backed family also takes direct `create` /
`update` / `delete` calls — those are this worker's only writes. Everything
else here is read-only.

Two kinds of id flow through this worker and they must not be mixed up. A
**callable id** uses `::` (`directory::skills::get`) and goes in the `function:`
field of `agent_call`. A **skill id** uses `/` (`iii-sandbox`,
`agent-memory/observe`) and names a *document* — pass it as the `id` argument to
`directory::skills::get`. The ids that `list` and `index` print are skill ids; a
worker's overview is the bare worker name (`iii-sandbox`, not `iii-sandbox/index`,
and the `iii-` prefix is never dropped). Use the id you were given — do not
invent one.

Only **installed** workers are visible. `index`, `list`, and `get` show on-disk
skills for installed workers, plus this worker and the `iii` engine which are
always present. A skill you know exists stays invisible until its worker is
downloaded, so when one is missing, install it and look again. With
`auto_download` enabled the worker pulls the skills of every `compose::status`
worker installed from the registry at boot, and again whenever a worker connects
(it observes `engine::on-workers-changed`), so a package added with
`compose::add` appears once it is up, without a manual download. A worker that
runs from a folder (`path://`, version `local`) is left out. Unless asked to, do
not download skills by its name: a registry package of that name may be another
worker. Read its functions with `engine::functions::info`, or its own guide if
the project has one under `local_skills_folder`. System-installed agent skills
under the read-only `agents_skills_folder` (`.agents/skills` under
`III_COMPOSE_DIR`, or the process current directory when standalone), and
those in `~/.agents/skills` and `~/.claude/skills`, are
also always visible in `list`/`get` — they are skills, not workers, so they
never appear in `index` and `update`/`delete` refuse them.

## When to Use

- You need functions for a step's unmet capabilities (usually one to six, at most eighteen) — `directory::search_functions`.
- You need to see which workers are installed — `directory::skills::index` (token-light; start here).
- You need to read a worker's overview or a deeper doc it linked to — `directory::skills::get`.
- You need to find a skill across the repo with filters — `directory::skills::list`.
- You need the system prompts the chat picker offers as an identity override — `directory::system-prompts::list` / `get`.
- You need a reusable agent profile (display name, emoji logo, skill selection, and its system prompt) — `directory::agents::list` / `get`.
- You are deciding whether to install a worker — `directory::registry::workers::info` is the pre-install card: public function names with descriptions (event sources included), config, dependencies, skill paths (no schemas; `readme: true` adds the README). Contracts come from `engine::functions::info` after install.
- You need to install a published worker's skills — `directory::skills::download_from_registry`.
- You were asked to install or update a kit (`<author>/<kit>`: agent profiles, skills and workers published together) — `directory::download-kit` plans it; a human reviews the plan in the ADE (Agents & Skills → Kits) or you apply it with `directory::kits::apply`.
- You can only reach the `directory::` namespace but need one engine function's exact schema — `directory::engine::functions::info`.

## Boundaries

- Only installed workers are visible. If the engine daemon is unreachable at boot, filtering is skipped and everything on disk is shown instead.
- Writes are downloads plus the per-family `create` / `update` / `delete` calls; every read function leaves disk untouched.
- Skills under `agents_skills_folder` are read-only: `update`/`delete` refuse them (`D116`), and `create` refuses ids in their namespaces (`D115`). Edit them with their owning tool, or copy one into `skills_folder` on disk to fork it.
- Not the live-connection view. `directory::*` reflects what is on disk or in the registry, not what is connected right now. For that, call the engine directly (`engine::functions::list`, `engine::workers::list`, …); for the workers a compose project declares but that are not connected yet, merge `compose::status` by `name`.
- Do not put a skill id (`/`) in `agent_call`'s `function:` field, and do not pass a function id (`::`) to `directory::skills::get`.
- System prompt files without a `description:` in frontmatter are silently skipped by `directory::system-prompts::list`.
- Skills and system prompts share `skills_folder`; a `system-prompts/` path component selects the prompt family, other `prompts/` paths are ignored, and `agents/` is reserved. Agent profiles are direct `<agents_folder>/<id>.md` files.
- An agent profile's `skills:` list is its PRELOADED skills, the twin of `functions:`: the harness freezes each skill's body into the prompt of every session running as the profile (parents' lists included, root-first). It grants no access and never narrows the skills index; unknown ids are reported by `get` as `unknown_skills` warnings rather than errors and rendered as unavailable. `agents_folder` profiles are unrelated to the read-only `agents_skills_folder` (`~/.agents/skills`), which holds external tools' skills.
- Registry answers (`registry::workers::list` / `info`) are cached ~60 s per unique input by default (`registry_cache_ttl_ms`) — change a parameter to refresh.

## Functions

- `directory::search_functions` — find compact installed and installable function candidates for the required capabilities (usually one to six, at most eighteen per call).
- `directory::skills::index` — token-light per-worker overview, one block per installed worker; truncates and tells you to call `list` when large.
- `directory::skills::list` — enumerate every visible skill with id/name/title/type/description/bytes/modified_at; narrow with `search`, `prefix`, `type`, or `include_description`.
- `directory::skills::get` — read one skill doc by its skill id; forgiving about short names, a trailing `.md`, an `iii://` prefix, and `SKILL.md` filenames. The response's `path` is the absolute on-disk file; its parent directory is the skill's base directory, where payload the body references by relative path (`scripts/`, `reference/`) lives.
- `directory::skills::download_from_registry` — install a published worker's skills from the registry; `worker` required, pin with `version` XOR `tag` (default `tag: latest`).
- `directory::skills::download_from_repo` — pull one skill folder from a GitHub repo; `repo` + `skill` required, `branch` defaults to `main`.
- `directory::skills::download` — flexible alias accepting either source set; prefer the two explicit forms so the source is unambiguous.
- `directory::skills::update` — overwrite one EXISTING skill with new full-file markdown (frontmatter included); never creates — author with `directory::skills::create` or materialize a bundle with a download first.
- `directory::skills::create` — create a NEW skill at `<skills_folder>/<id>.md` from full-file content; refuses an id that already resolves in the visible set, an existing target path, and ids the visibility filter (or a system-installed agents namespace) would hide.
- `directory::skills::delete` — permanently remove one EXISTING skill by id (same forgiving id forms as `get`); cleans up parent directories left empty.
- `directory::system-prompts::list` — list the system prompts the chat picker offers; the response array is named `prompts`.
- `directory::system-prompts::get` — read one system prompt's body by name; `raw: true` also returns the full on-disk file for round-tripping.
- `directory::system-prompts::create` — create a NEW system prompt at `<skills_folder>/system-prompts/<name>.md`; refuses an existing name or target path.
- `directory::system-prompts::update` — overwrite one EXISTING system prompt; the frontmatter must keep a non-empty `description` (a declared `name` renames it).
- `directory::system-prompts::delete` — permanently remove one EXISTING system prompt by name.
- `directory::agents::list` — list agent profiles (id, display name, description, emoji logo, `extends`, `skill_count` where null means every skill, `function_count` of preloaded functions; `model`/`reasoning_effort` are resolved through `extends`; `skill_count`/`function_count` count the additive union of the chain's lists). The bundled profiles `default` (the compact directory-first identity, shown as "Default"), `iii` (the harness default identity, hidden from the gallery), and `iii-minimal` (a hidden alias that extends `default`) are always listed with `builtin: true`; `composer_placeholder`, when present, is the profile's own example for the empty chat composer and never inherits; a row with `inheritance_error` has a broken `extends` chain.
- `directory::agents::get` — read one agent profile by id (`skills_index: false`, resolved through `extends`, means sessions running as it start without the skills index): its RESOLVED system prompt (ancestors' bodies root-first via `extends`, then its own; blank bodies are skipped, so a prompt-less profile serves its parent chain, or `""` when it has no parent), preloaded `skills` (skill ids whose bodies the harness pre-loads into the session prompt) + `unknown_skills`, preloaded `functions` (engine function ids whose contracts the harness pre-loads into the system prompt of every session running as this profile) + `unknown_functions` (ids the engine does not know right now — a warning), `functions_policy` (`{ allow?, deny? }`, the ENFORCED ceiling the harness clamps every session running as the profile to; through `extends` `allow` comes from the nearest profile that sets it and `deny` lists add up, omitted when none sets it), `options` (the profile's OWN composer run settings, `[{ key, label, default_help?, choices: [{ value, label, help? }] }]`: the console shows them behind a gear beside the agent picker and the harness hands the picks to the agent as a `Composer args:` line; never inherited through `extends`, omitted when none), and `model` (the profile's default model id — use it when spawning/sending with this profile; `null` = caller decides); `raw: true` returns the profile's OWN file for editing, and `sha256` is that file's sum. `inheritance_error` set = fix `extends` before running it.
- `directory::agents::create` — create a NEW agent profile at `<agents_folder>/<id>.md` from full-file content; frontmatter needs a non-empty `name`, `logo` is emoji-only, `skills:` and `functions:` (preloaded function ids, e.g. `coder::tree`) are optional lists, optional `functions_policy: { allow: [...], deny: [...] }` limits what its sessions may call (unknown keys inside it, a null value or an empty policy make the profile invalid; quote globs that start with `*`), optional `options:` declares composer run settings (at most 8, unique keys matching `[a-z][a-z0-9_]{0,31}`, labels of 1-40 characters, 1-8 choices each with a value matching `[A-Za-z0-9_.,:/@+-]{0,64}` and unique within its option, `""` allowed, `help` and `default_help` of at most 200 characters; an invalid block makes the profile invalid), and the body — the system prompt — may be empty; an `extends: <id>` that does not resolve is not a write error — `get` reports it as `inheritance_error`.
- `directory::agents::update` — overwrite one EXISTING agent profile (same scanner rules; the id stays the file stem, frontmatter `name` is display-only). Pass the `sha256` of the `get` you edited as `expected_sha256`: when somebody changed the profile since, nothing is written and the call fails with `D417`; read it again and put your change in what is there now. Updating the bundled `iii` creates the local file that shadows it.
- `directory::agents::delete` — permanently remove one EXISTING agent profile by id; running sessions are unaffected, profiles extending it stop resolving until fixed. Deleting a local `iii` falls back to the bundled copy.
- `directory::agents::functions::add` / `directory::agents::functions::remove` — `{ id, functions: ["coder::tree", …] }`: add ids to / drop ids from one EXISTING profile's OWN `functions:` list without a raw round-trip; the rest of the file stays byte-identical, ids already present (or already absent) are ignored, `unchanged: true` means nothing was written. Editing a bundled profile creates the local shadow. Ids inherited through `extends` are not touched: the resolved list is the union of the chain (root first), so an inherited id is removed on the parent that declares it.
- `directory::registry::workers::list` — page through published workers in the public registry (`pagination.next_cursor` feeds the next page's `cursor`).
- `directory::registry::workers::info` — pre-install card for one worker, including ones not installed: envelope, `api_reference` (public functions, event sources included, names and descriptions only) and `skills_tree`; `readme: true` adds the README.
- `directory::engine::functions::info` — thin proxy to the engine's `engine::functions::info`; returns request/response schema, metadata, `args_format`, `observer_count`, `private` and `observable` for one function id.
- `directory::download-kit` — `{ kit: "<author>/<kit>[@version|tag|range]" }`: plans the install of a kit (or the update of an installed one) WITHOUT writing anything and returns the plan (files, collisions with existing profiles, workers Compose would add, preloaded functions, warnings, blocks) plus its `plan_id`. Tell the user to review it in the ADE (Agents & Skills → Kits). `apply: true` applies at once only when the plan has no warnings, blocks or pending decisions. A kit's `skills/claude-code/<name>/` folders whose `SKILL.md` is valid (name and description) are also copied for the coding agents found on this machine: Claude Code (`claude_skills_folder`, `~/.claude/skills`, install paths `claude-skills/<name>/…`) and the ones that read `~/.agents/skills` (`kit_agents_skills_folder`: Codex, OpenCode, Gemini CLI, GitHub Copilot CLI, pi; install paths `agents-skills/<name>/…`). An invalid folder, or one with no such agent here, is installed as the ordinary iii skill only. A folder that is already there and not this kit's, or holds edits, needs a decision, on install, update and repair alike.
- `directory::kits::apply` — `{ plan_id, decisions?, remove_workers? }`: executes a plan. `decisions` maps install paths to `overwrite|keep|kit|mine|merged|remove` (or `{ choice: "merged", content }`); `claude-skills/<name>/` or `agents-skills/<name>/` decides a whole skill folder of the coding agents (its files must all take the same choice); files left out take the plan's default. A file with `default: null` needs a decision, or the call is refused (`D513`) and nothing is written: that is a file a person wrote or edited here with the name of one of the kit's, or a merge with conflicts. Ask the user which of its `options` they want; `overwrite` loses what they wrote. A plan made before the project changed comes back re-planned (`status: replanned`) instead of applied.
- `directory::kits::plan-update` / `directory::kits::remove` — plan an update (`version?`) or a removal of an installed kit; apply with `directory::kits::apply`.
- `directory::kits::list` / `directory::kits::get` — installed kits, their files' states (intact / edited / missing / skipped), workers and available updates; plans waiting for review.
- `directory::kits::check-updates`, `directory::kits::ignore`, `directory::kits::discard`, `directory::kits::plan`, `directory::kits::diff` — check the registry for updates, skip one version, drop a pending plan, read a plan with its file bodies, read a kit file's installed and local sides.

The base kit `iii/base` (the `default` profile and its skills) installs by itself in a project Compose runs, keeping every file that is already there. It is never updated by itself, and once removed it stays removed until someone installs it again.

A failed call returns one plain sentence carrying a `Did you mean:` suggestion and a `Next:` function to call (codes `D110`/`D112`/`D210`/`D310`/`D311`, `D410` for a missing agent profile, `D416` for an agent `functions::add`/`remove` request with no valid function ids, or a list that cannot be changed without touching something else (nothing was written: send the whole file with `update`), `D417` for an agent `update` whose `expected_sha256` is not the file's any more, `D320` when the registry is unreachable, and on the write paths `D213` for content the next scan would skip, `D214`/`D114`/`D414` for a create whose name/id or target path is already taken, `D115` for a skill id the visibility filter or an agents namespace reserves, and `D116` for a write to a read-only system-installed skill; for kits `D510` unknown kit/version, `D511` a malformed kit ref, `D512` an expired or unknown plan, `D513` a missing or invalid file decision, a merged text that would not load included, `D514` a blocked plan, `D515` a Compose failure, `D516` content that changed since the plan, `D517` the ownership marker of a coding agent's skill another apply held for 5 s (no plan was made, or nothing was written: try again in a moment) or that could not be written (nothing was written: fix the problem the message names, then try again), `D521` the kit does not run on this iii: the message says whether to run `iii update` or install another version) — follow it instead of retrying the same input. Downloads overwrite file-by-file, so hand-edited extra files survive a re-pull.

## Change functions

The worker hosts four change functions — one per file kind,
`directory::skills::on-change`,
`directory::system-prompts::on-change`, and `directory::agents::on-change`, plus
`directory::kits::on-change` for kit plans, apply progress and update checks. The worker calls each for its own kind only, on any
of: a download that wrote at least one file of that kind (`op: "download"`), that
family's `update`, `create`, or `delete` (`op: "update"` / `"create"` /
`"delete"`), or a change made to
that kind's files directly on disk, outside this worker (`op: "external"` — a
file pasted in, edited in an external editor, deleted, or renamed). Observe one when
a *different* worker must react to the on-disk set changing; the `mcp` worker uses
this to emit `notifications/*_list_changed` to its clients without re-polling.
Direct `<id>.md` profile edits under `agents_folder` call
`directory::agents::on-change`; nested files there are ignored.

The functions are private (only this worker calls them) and take no args:
select changes with filters on the event (`input.op`, `input.name`,
`input.namespace`, `input.plan_id`).

Reach for it when:

- A worker caches the skill, system-prompt, or agent-profile list and must invalidate it on change.
- You want a push the moment new bundles install, instead of polling `directory::skills::list`.

Do not observe when:

- You ran the download yourself — its return payload already lists `skills_written` / `system_prompts_written` / `agents_written`.
- Your own reaction writes `.md` files under `skills_folder` through some path OTHER than this worker's `update` / `create` (a shell or coder worker, say). Writes made through this worker are suppressed, but outside writes are not: your handler would run itself again.

### How to observe

1. Register a handler: `registerFunction('my-worker::on-skills-changed', handler)`.
2. Observe the change function with it (the handler receives the `Observed`
   envelope; the event is its `output`):

```typescript
iii.observe(
  { function_id: 'directory::skills::on-change', capture: ['output'] },
  'my-worker::on-skills-changed',
)

// only external edits
iii.observe(
  {
    function_id: 'directory::skills::on-change',
    filters: { 'input.op': { $eq: 'external' } },
    capture: ['output'],
  },
  'my-worker::on-skills-edited',
)
```

Delivery is fire-and-forget (best-effort, at-most-once): a slow or failing
observer cannot block the write path. Direct edits under `skills_folder` call
it as `op: "external"` — a filesystem watch supplies that, coalescing a burst
into one event per kind. Read calls never call it, and neither does this
worker's own writing twice (a `create` or `update` sends its precise op, not
an extra `external`). The watch is a doorbell, not a ledger: every read
re-scans disk, so a missed event costs a stale open view until the next call,
never data. For the event shape, read the function's `response_format` with
`engine::functions::info`.
