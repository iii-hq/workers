# Agent profile storage

## Decision

Agent profiles live in a dedicated root as one Markdown file per profile:

```text
agents/
  code-reviewer.md
```

`iii-directory` exposes the profile as the flat id `code-reviewer`; the file
stem is the canonical id.

This matches the established custom-agent shape used by
[Claude Code](https://code.claude.com/docs/en/sub-agents) and
[GitHub Copilot](https://docs.github.com/en/copilot/reference/custom-agents-configuration):
a dedicated agents directory containing frontmatter-backed Markdown files.
The exact vendor roots and filename suffixes differ, so iii keeps its root
configurable and retains the existing `<id>.md` filename.

The draft [`.agents` protocol](https://dotagentsprotocol.com/) instead gives
each agent a directory containing `agent.md` and optional sidecars. Harness
does not consume agent sidecars or per-agent resources, so that extra nesting
is not adopted.

## Configuration

`iii-directory` has a restart-required `agents_folder` setting whose default
is `agents`. It supports the same absolute, `~`-prefixed, and
compose-relative path forms as `skills_folder`.

The existing `agents_skills_folder` setting remains `.agents/skills`. It is a
read-only source of skills installed by agent tooling and is unrelated to the
read-write agent profile root.

A second catalog root exists: `global_agents_folder` (default
`~/.iii/agents`), the user-global side shared by every project on the
machine. It uses the same direct `<id>.md` scan; an id present under
`agents_folder` shadows the same id there, and a missing directory is
treated as empty (the worker never creates the directory itself). Unlike the
skills roots — external tooling's territory, kept read-only — this is iii's
own directory: profiles resolved here are updated and deleted in place.
Automatic vendor-directory discovery stays out of scope.

## Discovery and identity

The scanner reads only direct `<agents_folder>/<id>.md` files. Nested files
are ignored. Agent profile ids keep the current lowercase ASCII, digit, hyphen, and
underscore validation.

The current required frontmatter validation stays in place; the body — the
system prompt — may be empty. Unknown frontmatter keys remain harmless, so fields that iii does not
consume do not prevent a profile from loading. The keys iii consumes are
`name`, `description`, `logo`, `skills`, `functions`, `model`,
`reasoning_effort`, `icon`, `color`, `extends`, `hidden`,
`composer_placeholder`, `skills_index` and `options`.

## Origins and kits

Profiles reach `agents_folder` from three places, and `directory::agents::list`
/ `get` report which one in `source`:

- **kit** — an installed kit owns the path (`kits.lock`, next to the compose
  file). Kit profiles take precedence over worker ones: a worker's registry
  download skips an id a kit owns and reports it in `agents_skipped`.
- **worker** — a worker's registry download wrote it; the worker's completion
  marker (`<skills_folder>/<worker>/.iii-skill-complete`, schema 2 and later)
  records every profile it wrote with its sha256. A later download replaces
  the file only while it still has that sha256: a profile edited or made in
  the project, or written by another worker, is kept and reported in
  `agents_skipped`.
- **local** — anything else: written by hand or by a template.

`global` and `builtin` mark the user-global root and the bundled profiles.
`modified` says whether a kit's or worker's file differs from what it wrote.
A kit install or update never replaces an existing profile without saying so:
each collision is a warning in the plan with a replace / keep choice, a
profile written or edited in the project is never replaced without that
choice, and a kept file is recorded as `skipped` in `kits.lock` (see the
iii-directory README, Kits).

## Composer placeholder

`composer_placeholder:` is an optional example request the chat shows in an
empty composer while the profile is selected. It is presentation metadata:
the directory serves it on `list` and `get` and never appends it to the
resolved `system_prompt`. It is profile-local — it does not inherit through
`extends`, so a specialized child without its own example gets the chat's
generic hint instead of an unrelated parent's. Whitespace runs collapse to one
space, blank means absent (the key is omitted from responses), and a value
longer than 200 characters fails the frontmatter gate, so a write is rejected
and a hand-edited file is skipped at scan time, like an invalid `icon`.

## Preloaded functions

`functions:` is a list of engine function ids (`coder::tree`,
`coder::search`, …) the profile uses routinely — its *preloaded* functions.
The harness resolves their contracts once, when the session starts as this
profile, and freezes them into the system prompt as a `<preloaded_functions>`
block (id, one-line description, compacted request schema), so the model
calls them on the first step instead of spending a
`directory::search_functions` and an `engine::functions::info` round-trip
per session. Every other function still goes through normal discovery.

The directory stores the ids verbatim; the only validation at write time is
that each entry is a non-empty id without whitespace (duplicates collapse,
first occurrence wins, order is preserved — it is the order the block is
rendered in). Whether an id is *registered* is checked where it is used:
`get` reports the ids the engine does not currently know in
`unknown_functions` (a warning, like `unknown_skills`; empty when the engine
could not be asked), and the harness renders such ids as unavailable
instead of failing the session. `list` carries `function_count`.

Besides the full-file `create`/`update`, two targeted verbs edit only this
field: `directory::agents::functions::add { id, functions }` appends ids the
profile's own list lacks, `directory::agents::functions::remove { id,
functions }` drops the ones present. Both edit just the items of the
`functions:` list, in the style the author wrote it in, leave every other
byte of the file alone, write atomically, copy-on-write a bundled profile's
shadow like `update`, and fan out `directory::agents::on-change` as an
`update` — a request that changes nothing writes nothing. The result is read
back before it is written: when anything but the list would change, the call
is refused with `D416`. They edit the profile's OWN list: ids
inherited through `extends` stay in the resolved union and are removed on
the parent that declares them.

## Inheritance

`extends: <id>` names one parent profile; chains are allowed up to eight
hops. The directory resolves the chain on every read — `list` and `get`
serve resolved values, the harness never composes:

- `system_prompt` = each ancestor's body root-first, then the profile's own
  body, joined by a blank line. A blank body contributes nothing, so a
  profile with no prompt of its own serves its parent chain unchanged (and
  the empty string when it has no parent). A profile with a non-blank body and
  no `extends` serves that body byte-for-byte.
- `model` and `reasoning_effort` fall back to the nearest ancestor that
  sets them when the profile omits them.
- `skills` and `functions` inherit ADDITIVELY: the resolved list is the
  union of every list along the chain, root first, first occurrence kept —
  a child extends what its parents allow / preload instead of replacing it.
  An empty list means "adds nothing here", never "no skills" / "no
  functions"; a chain whose lists are all empty resolves to empty. To drop
  something a parent declares, edit the parent or stop extending it.
  `skills` are PRELOADED skills, the skill-shaped twin of `functions`: the
  harness freezes each id's body into the session prompt (see
  [Compatibility with harness](#compatibility-with-harness)). They never
  narrow what the session's skills index shows.
- `name`, `description`, `logo`, `icon` and `color` are always the
  profile's own.

A chain that does not resolve — unknown parent, loop, too deep — is
reported fail-soft, mirroring `unknown_skills`: writes are not gated, and
`list`/`get` serve the profile from its own file with `inheritance_error`
(the `D415 invalid_input` text) set, so the editor can open and fix it; the
harness refuses to run it until the chain resolves. A local `iii.md` that
extends `iii` is a self-loop (the bundled copy it shadows is not in the
catalog to extend).

## Bundled profiles `default`, `iii`, and `iii-minimal`

The worker binary embeds three agent profiles. `default` (display name
"Default") is the minimal directory-first identity plus how it runs sub-agents
in other harnesses. Its text is `kits/base/agents/default.md`, the `iii/base`
kit's profile and the only copy of it; it opens with the bundled `iii-minimal`
system prompt's body, which a unit test pins. iii-directory installs that kit
by itself in a project Compose runs, and the installed file shadows the
embedded one, which serves before that, without a registry, and once the kit
is removed. `iii` is the harness default identity verbatim (also pinned by a
test) and carries `hidden: true`: it is out of the new-session gallery but
remains a valid parent and runs by id. `iii-minimal` is the previous id of
`default`, kept as a hidden alias with `extends: default` and no body of its
own, so chains, saved sessions, and explicit invocations that name it resolve
to the same identity as before.

All three follow the bundled system-prompt contract: always present in
`list`/`get` with `builtin: true` and an empty `modified_at`, shadowed by a
local `<agents_folder>/<id>.md`, `update` copy-on-writes that local file,
`create` of the id writes the same shadow, `delete` of the local file falls
back to the bundled copy, and nothing is ever written to disk from the binary. `extends:
default` builds on the compact identity; `extends: iii` on the full iii
doctrine.

The profile id `default` is unrelated to the harness's stored default prompt
(`system-prompts/default.md`, a *system prompt* entry that overrides the
embedded identity for sessions sent without an agent). The ADE selects the
`default` profile for new sessions, so the card marked in the gallery is the
profile the first send runs.

`model` and `reasoning_effort` are optional, verbatim catalog selections. A
catalog key may include its provider (`provider::model`); the harness splits
that key when routing. Directory deliberately does not reject a retired model
or effort: resolution against the live catalog happens when the profile is
used, so the profile remains editable and the send returns the authoritative
resolution error instead of silently choosing another model.

Agent-profile list/get/update/delete operations resolve against the merged project +
user-global scan; only create is anchored to the project root:

- create writes `<agents_folder>/<id>.md`, and refuses an id already served
  by either root (a global collision names the global file);
- update replaces the resolved file atomically, in whichever root it lives;
- delete removes the resolved file, in whichever root it lives;
- list and get do not fall back to profiles under a skills root.

There is no automatic migration or compatibility read for the old
`<skills_folder>/**/agents/*.md` layout. Existing profiles must be moved to
the canonical layout.

## Skills boundary

`agents` remains a reserved path segment for skill ids and downloaded bundle
classification. A request to create a skill whose id contains that segment
returns a normal validation error and directs the caller to
`directory::agents::create`; it must never panic.

Skill and system-prompt scans do not inspect `agents_folder`. Agent-profile scans do
not inspect `skills_folder`, `local_skills_folder`, or
`agents_skills_folder`.

## Downloads

Registry bundle entries shaped as `agents/<id>.md` are written to
`<agents_folder>/<id>.md` and reported in `agents_written`. They are not
materialized below the worker's skills namespace. Entries that do not match
that exact shape are not treated as agent profiles.

The registry's existing skills snapshot transport may carry those entries;
that wire name does not determine their destination. Repository skill
downloads continue to copy only the requested skill and do not install an
unrelated top-level agent-profile catalog.

Installing a bundle may atomically replace a profile with the same id, just
as reinstalling a bundle may replace its skills. Agent profile ids are therefore a
shared catalog namespace.

The download response and console renderer show all three result families:
`skills_written`, `system_prompts_written`, and `agents_written`.

## Change notifications

The filesystem watcher treats each root according to its role rather than
inferring every role from path segments:

- Markdown changes under skills roots use the skill/system-prompt classifier;
- a direct `<id>.md` change under `agents_folder` emits
  `directory::agents::on-change`;
- changes under the read-only `agents_skills_folder` emit
  `directory::skills::on-change`.

Worker-mediated writes keep their precise create/update/delete/download
events and suppress the corresponding external-write event.

## Compatibility with harness

Harness remains storage-agnostic. `harness::send` and `harness::spawn` pass a
flat agent profile id to `directory::agents::get` and freeze its resolved
prompt, skills, preloaded functions, model, reasoning effort, display name,
icon, and color. The resolved prompt IS the session identity — the harness
puts no built-in prompt underneath it and adds no prefix; only the per-send
`mode` paragraph goes in front, then the usual per-step runtime context.
When the profile declares (or inherits) `functions`, the harness appends the
`<preloaded_functions>` block — each id's current description and compacted
request schema, taken from its cached registry snapshot with one
`engine::functions::info` batch for ids the snapshot cannot vouch for — to
that frozen prompt; ids the engine does not know are named as unavailable.
The declared ids also travel in `SessionMeta.metadata.agent_profile.functions`.
The harness also freezes each preloaded contract's digest on the turn: a
later registry change to one of those ids reaches the model as a per-id
notice on every step, never as a rewrite of the frozen block — that block
(with the skills index) is the stable prompt prefix that sessions on the same
profile share through provider prompt caching.
When the profile declares (or inherits) `skills`, the harness appends a
`<preloaded_skills>` block after it — one `<skill id="…">` section per id
with the body `directory::skills::get` serves, fetched once at resolution;
ids the directory cannot serve are named as unavailable — and the ids travel
in `SessionMeta.metadata.agent_profile.skills`. A profile served with
`inheritance_error` is refused as an invalid request. When a profile declares
(or inherits) a model, that model and its effort are authoritative for the
session.
The harness also writes the frozen display/configuration snapshot to
`SessionMeta.metadata.agent_profile`, allowing the Console sidebar and panel
header to identify the session without re-reading the mutable Directory
catalog. Existing sessions are therefore unaffected by later profile edits.

Tests must cover the default/configured root, exact scanner shape, CRUD
destinations, lack of legacy fallback, bundle routing, root-aware watch
events, the reserved skill-id error, and all download result lists in the
console.
