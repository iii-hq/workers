# ide

Run Unix commands, background jobs, and structured filesystem operations from the iii engine, on the host or forwarded into a sandbox microVM.

### Native Windows host runtime

The interactive terminal uses ConPTY and the worker's `ComSpec` (normally `cmd.exe`). Pass an explicit executable and `args` to run another program. Per-call environment overrides cannot select `ComSpec` or change `Path`; Windows environment names are case-insensitive. Ctrl+C initiates worker shutdown. Host cancellation targets the owned child handle, not an arbitrary PID; it does not guarantee termination of descendants. Scoped host exec requiring Landlock returns `S222` before spawning on Windows. A working directory is not a confinement boundary.

## Notice: renamed from `shell`

This worker used to be called `shell`. Only its identity changed, so nothing that talks to it needs to be rewritten:

- worker name, binary, Cargo package and registry entry: `shell` → `ide` (`iii call compose::add worker=ide`, `npx skills add iii-hq/workers --skill ide`)
- source directory: `shell/` → `ide/`; dependents pin `ide` in their `iii.worker.yaml`
- renamed with it (2026-09-17): the console page id, the UI asset scope (`ide/page.js`, `data-iii-ui="ide"`) and the configuration entry are `ide`; a stored `shell` configuration value is carried over to `ide` once on boot
- unchanged on purpose: the `shell::*` function ids (`shell::exec`, `shell::fs::*`, `shell::pty::*`, …), `coder::*` and the `data/shell/` data directory

## Install

```sh
iii call compose::add worker=ide
```

Sandbox-targeted execution and `shell::fs::*` forwarding need the `iii-sandbox` worker; `iii call compose::add worker=ide` does not pull it in. To surface `shell::*` to LLM agents, pair with `iii-directory`:

```sh
iii call compose::add worker=iii-sandbox worker=iii-directory
```

## Skills

Install the `shell` agent skill for Claude Code, Cursor, and 30+ other agents:

```bash
npx skills add iii-hq/workers --skill ide
```

Browse or install every worker skill at once:

```bash
npx skills add iii-hq/workers --list
npx skills add iii-hq/workers --all
```

## Running

The binary needs no required environment variables — it boots against a local
engine with pure defaults. The full operator surface:

| Knob | Default | What it does |
|---|---|---|
| `--url <URL>` / `III_URL` env var | `ws://127.0.0.1:49134` | WebSocket URL of the iii engine. The CLI flag wins over the env var. |
| `--config <path>` | `./config.yaml` | Seed config sent as `initial_value` on FIRST registration only; the stored value wins afterwards (see [Configure](#configure)). |
| `--version` | — | Print the worker version (also registered with the engine as worker metadata). |
| `RUST_LOG` env var | `info` | Log filter (tracing `EnvFilter` syntax, e.g. `RUST_LOG=ide=debug,info`). |

If the engine is unreachable at boot, a pre-connect probe (run detached, so it
never delays startup) logs one ERROR ("engine unreachable at <host>:<port> —
is the iii engine running? Set --url or the III_URL env var...", logging the
resolved host/port rather than the raw URL) and the worker keeps retrying in
the background every 2s — it never exits, so supervised deployments recover
as soon as the engine is up.

A `--config` seed file that exists but fails to parse (for example, one still
carrying 0.6.x keys) aborts boot rather than silently falling back to the
permissive built-in default — see [Upgrading to 0.7.0](#upgrading-to-070). A
genuinely missing file still falls through gracefully to the stored value or
the built-in zero-config default.

## Configure

Settings are managed through the central `configuration` worker. On boot, the shell worker registers its schema (id `shell`) and fetches the live value over RPC — that live value is the authoritative config, not a local file. The optional `--config <path>` flag (default `./config.yaml`) provides the `initial_value` sent on first registration only; once registered, subsequent boots pull the stored value from the `configuration` worker. When the config changes, the worker hot-reloads the security policy and fs backend automatically (see [Hot-reload](#hot-reload)).

The worker refuses to start unless `fs.host_roots` is set, or `fs.allow_unjailed: true` is explicitly opted in, because an unset root exposes the whole host filesystem behind only the advisory denylist.

By default, `mkdir`/`chmod`/`write` reject modes carrying setuid/setgid/sticky bits (the top octal digit, e.g. `4755`) with `S210`, since they are a privilege-escalation primitive when the worker runs as root. Set `fs.allow_special_bits: true` only if your workload genuinely needs them.

```yaml
max_timeout_ms: 120000       # foreground exec hard cap; per-call timeout_ms is clamped to this
max_bg_timeout_ms: 0         # host bg job hard cap in ms; 0 = unbounded (foreground uses max_timeout_ms)
default_timeout_ms: 30000    # applied when the caller omits timeout_ms (code default 10000)
max_output_bytes: 1048576    # 1 MiB; stdout/stderr past this set *_truncated
env:
  inherit: true              # forward the worker's env to children; per-call dangerous keys still blocked
  # a command does not inherit III_URL, III_COMPOSE_NAMESPACE, III_COMPOSE_FILE, III_COMPOSE_DIR or III_CONFIG_NAME (its `iii` finds its own project's engine); pass III_URL in the call's `env` or list the key in allow to hand it one
  # with inherit: false, git over SSH needs SSH_AUTH_SOCK in allow, which gives every child command the agent's keys: add it only if that is intended
  allow: [PATH, HOME, LANG, LC_ALL, TERM]  # forwarded when inherit is false, along with the engine's telemetry opt-outs (III_TELEMETRY_ENABLED, III_TELEMETRY_DEV, CI markers); has no effect on per-call `env` (deny-only — dangerous keys never settable)

# Command policy is deny-only: allow/ask policy lives in the approval-gate.
# denylist_patterns are advisory regex over argv.join(" "), a tripwire for
# catastrophic mistakes only, NOT a security boundary. Command-shaped
# patterns are anchored to argv[0] (tolerating a sudo/doas/nohup/env/timeout
# wrapper) so `grep -rn shutdown src/` is not rejected but `sudo shutdown -h
# now` still is; argument-shaped ones (rm -rf /) stay unanchored. See the
# shipped config.yaml for the full patterns.
denylist_patterns:
  - "rm\\s+-rf\\s+/"
  - "^(\\S*/)?mkfs"
  - "^(\\S*/)?dd\\s+if="

max_concurrent_jobs: 16      # exec_bg past this is rejected
job_retention_secs: 3600     # finished jobs pruned after this

fs:
  host_roots: []             # jail roots for shell::fs::*/cwd; empty = unjailed (the shipped default); first entry = primary
  allow_unjailed: true       # explicit opt-in to running with no jail root (required whenever host_roots is empty)
  max_read_bytes: 16777216   # 0 = unlimited (reads stream; cap bounds caller cost)
  max_write_bytes: 16777216  # 0 = unlimited
  denylist_paths: [/etc/passwd, /etc/shadow]  # primary protection while unjailed; defense in depth once you set host_roots
  allow_special_bits: false  # permit setuid/setgid/sticky bits in mode (default false)
  exec_confinement: "off"    # landlock = a host exec carrying fs_scope writes only under its root, grants, git dir and exec_writable; fails closed (S222) without Landlock
  exec_writable: [/tmp, /dev, ~/.cache, ~/.cargo, ~/.local/share/pnpm, ~/.gnupg]  # extra writable paths for a confined exec; missing paths skipped

sandbox:
  enabled: true              # false -> every target: sandbox call returns S210

commit_messages:             # the Commit panel's Generate button (read live on every call)
  model: null                # router model id ("provider::model" or bare); null = the router's small model, or the chat's model with an llm-router too old for that
  thinking: low              # default|minimal|low|medium|high|xhigh; "default" sends no reasoning override; the router's `writing` settings have their own
  instructions: ""           # free text appended to the prompt, e.g. "Use Conventional Commits"

worktrees:                   # git worktrees made by shell::worktree::create (read live on every call)
  fast_checkout: true        # let a new worktree share its files' disk space with a kept checkout (APFS, Btrfs, XFS)
  keep_free_mb: 10240        # refuse a new worktree (S227) that would leave less than this free on its disk; 0 = off

repositories:                # limits for shell::repository::clone (for clones that start after a change)
  max_size_mb: 51200         # a clone that gets larger, files included, is stopped and deleted; 0 = off
  max_files: 1000000         # one with more is refused before any file is written; 0 = off
  stall_secs: 600            # stopped after so long without any sign of progress; 0 = off
  max_secs: 86400            # the longest a clone may take altogether; 0 = off
  hosts: []                  # the only hosts a clone may go to: github.com (https), ssh://git.example.com (ssh), each with :port if it is not the usual one; empty = every host

code:
  templates:                 # worker templates for coder::list-templates / coder::scaffold-worker
    dir: null                # local templates checkout (repo root or its iii/ dir), read on every call; III_TEMPLATE_DIR overrides
    url: https://github.com/iii-hq/templates.git  # shallow-cloned when dir is unset; III_TEMPLATE_URL overrides
    ref: main                # branch or tag to clone
    cache_dir: data/shell/templates  # clone cache; relative paths resolve against III_COMPOSE_DIR
    refresh_secs: 600        # clone again after this long (or on coder::list-templates refresh: true)
```

### Zero-config default

With no `--config` file and no value stored in the `configuration` worker, the worker seeds a built-in default on first registration — so it boots with nothing configured (database-style). That built-in default is the shipped [`config.yaml`](config.yaml): unjailed (`fs.allow_unjailed: true`, empty `host_roots`), env forwarded, deny-only exec with a catastrophic-only denylist (kept in sync by a unit test). Unjailed means `shell::fs::*` and `shell::exec`'s per-call `cwd` operate against the real filesystem, confined only by `fs.denylist_paths` — matching `shell::exec` itself, which has never been confinement-based. `coder::*` follows the same policy, keeping the engine workspace cwd + `/tmp` only as relative-path anchors. Set `fs.host_roots` to jail all of them. If the stored value is later nulled, the worker does not silently fall back to this seed: boot fails closed and a hot-reload keeps the last-good config. A config that is *present* but leaves `fs.host_roots` unset (without `fs.allow_unjailed: true`) also fails closed — the failure mode only disappears once you explicitly opt in, one way or another.

Host `shell::exec` is not a security boundary: any interpreter (`sh`, `node`, `python3`) can construct a denylisted token at runtime and bypass the regex. Run untrusted input with `target: { kind: "sandbox", sandbox_id }`, which forwards through the `iii-sandbox` microVM. The denylist still applies on top of either backend.

### Per-call `cwd`, `env`, and `stdin` (host target)

`shell::exec` and `shell::exec_bg` each accept optional fields so an agent can scope a single command to a directory, set specific env values, and feed it standard input without wrapping everything in `sh -lc` (which would blur what the argv actually was):

- **`cwd`** (string): the working directory for this one call. It is confined to the fs jail **exactly** like `shell::fs::*` paths — jail-relative when `fs.host_roots` is set (else absolute), canonicalized, and required to resolve inside a jail root and miss `denylist_paths`. A `cwd` that escapes the jail returns `S215`; one that doesn't exist or isn't a directory returns `S211`/`S210`. Omit it to use the configured `working_dir` (unchanged default).
- **`env`** (object of string→string): per-call environment values. Deny-only, like the exec/fs command policy: a key may be set to **any** value **except** an exec-hijacking key — `PATH`, `IFS`, `HOME`, every `LD_*`/`DYLD_*` variant, and other loader/lookup-path and interpreter startup-file keys (`GCONV_PATH`, `BASH_ENV`, `ENV`, `PYTHONSTARTUP`, `PERL5OPT`, `RUBYOPT`, `NODE_OPTIONS`, …), which are rejected unconditionally. `env.allow` plays **no role** in this gate at all — that list's only job is which vars get *forwarded* from the worker's own environment when `env.inherit` is false (see [Configure](#configure)); it has nothing to do with what a per-call override may set. Supplying a dangerous key rejects the **whole call** with `S210` (the offending key is named); the env is never silently dropped. A per-call value overrides the value that would otherwise be forwarded for that key. So an agent can do `NODE_ENV=test` freely, but can never inject `PATH`, `HOME`, or `LD_PRELOAD`.
- **`stdin`** (string): written to the program's standard input, which is then closed (EOF). Use it to feed `tee`, `patch`, `cat`, or any stdin filter instead of a shell heredoc. Omit it and stdin is `/dev/null`.

All three fields are **host-only**. The `sandbox::exec` protocol does not forward `cwd`/`env`/`stdin`, so a sandbox-targeted call that supplies any of them is rejected with `S210` rather than silently ignoring it. Omit them and behaviour is identical to prior versions.

### Git reads (host target)

A `git --no-optional-locks <subcommand>` sent through `shell::exec` that reads (`status`, `diff`, `log`, `show`, `blame`, `stash list` and the like) runs git by itself: without the file watcher, hooks, filters, merge drivers, diff tools and signature programs set up in the repository, and without fetching anything. The IDE page, the GitHub page and the console's side panel send their reads this way. Any other git runs as given, and so do `archive`, `describe`, `difftool`, `pack-redundant`, `range-diff`, `stash show` and `whatchanged`, and every git sent through `shell::exec_bg`. What to expect from such a read:

- A file that only a filter makes equal to the last commit, as with Git LFS, can show as changed until an ordinary `git status` has run in the folder, also in the question before a worktree is removed. The page sees to that itself after its own checkout, merge, rebase, pull, revert, rollback or stash, in a worktree it makes, and before it merges one without squash.
- A diff has such a file as it is on disk, not as it would be committed. So the page's Generate gives the model only its name, and Copy as patch and Create patch ask to leave it out.
- Changes inside a submodule do not mark it as changed; a new commit there does, unless its `ignore` setting is `all`. Such a submodule is left out, staged or not.
- In a partial clone, what needs an object the clone does not have fails with git's own message.
- A filter, merge driver or hook whose name has a `=` in it, or is not UTF-8, cannot be switched off, so the read fails and names it.
- The names of filters, merge drivers and hooks are looked up right before the read, so one that is added in between is not switched off.
- `reflog -p`, `status -v -v`, and an explicit `--textconv` or `--ext-diff`, still use the diff tools set up.

### Harness session scope (`fs_scope`)

The harness stamps a trusted `fs_scope { root, grants, boundary }` on every `shell::*`/`coder::*` call of a session. What `root` means depends on `boundary`, which the harness's `filesystem_boundary` config picks (`auto`, the default, is `workspace` only in a project that has approval-gate):

- `workspace`: `coder::*`, `shell::fs::*` and an exec `cwd` stay inside `root` plus `grants` (`C220`/`S220` for a path in an allowed root but outside the session, `C215`/`S215` otherwise).
- `configured_roots`: `root` only anchors relative paths and is the default exec `cwd`; `fs.host_roots` is the jail.

**What only a person changes.** An agent's calls that write files (`coder::*`, `shell::fs::*`, `shell::turns::revert`) leave iii's own files in the folder it runs in alone, whatever `root`, `grants` and `boundary` are:

- in `config/`, the permission and Chat settings: the entries `approval-gate`, `harness` and `harness-chat`, by their name alone or after `<namespace>-`. The `id` in a file counts as well as its name, as for the engine;
- in `data/`: `harness-projects.json`, `harness-folders.json`, `state/`, `session-manager/`, `queue/`, `shell/` and `configuration/`.

A delete, a move or a chmod of a folder that holds one of them is refused too. The answer is `C220`/`S220` without a folder request, so there is no card, and it tells the agent what to ask the person. A recursive `shell::fs::sed` over such a folder needs a narrower `path` or an `include_glob`. The other settings files in `config/`, reads, and what a person does in the IDE page and the console are as before.

What a host `shell::exec`/`exec_bg` process writes is a separate switch: with `fs.exec_confinement: landlock`, a scoped exec may write only under `root`, `grants`, the root's git dir and `fs.exec_writable`, in either mode. Reads stay open, and setuid binaries do not work in a confined exec. Without Landlock the exec fails closed with `S222`. Unscoped execs (the console terminal, other workers) and sandbox targets are never confined.

### The session follows a worktree it creates

When a session's host `shell::exec` runs `git worktree add`, git registers a new worktree, and that directory's name appears on the command line, the session moves there: `shell::turns::on-post-call` answers the harness with `mutations.fs_scope.root`, and the rest of the turn and later turns run in the new worktree (in the same subdirectory when the root was one and it exists there). The proof is git's worktree list before and after the call, not the exit code or argv parsing, so `-C`, `sh -c` and relative paths work; a directory named only through a shell variable or a script, or whose name has whitespace, does not move the session.

- Run the `git worktree add` as the only call of its step. Use relative paths in the new worktree only after the session-context note confirms the move; calls already written in the same step are re-anchored to it.
- Under `workspace` the old checkout leaves the session's scope and the new worktree needs no grant. With `fs.exec_confinement: landlock` the worktree must be where the exec could write (the root, a grant or `fs.exec_writable`); under `configured_roots` it must be inside `fs.host_roots`. A denylisted directory is never adopted.
- `git worktree remove` of the worktree the session is rooted in returns it to the repository's main checkout, and `git worktree move` of it takes the session along; moving any other worktree does not move the session. With `fs.exec_confinement: landlock` that way back needs the worktree's parent and the main checkout writable for the exec (a grant or `fs.exec_writable`); otherwise the exec cannot delete its own root, so git empties the worktree, drops its registration and then fails, and the session stays in that empty directory.
- With `follow_worktree: false` on the call (a boolean, default `true`), the session stays in its folder: a worktree that call adds does not move it. The session's own worktree behaves as above: moved, it takes the session along; removed, the session returns to the main checkout, even when the same call adds another worktree (unless that one is at or under the removed folder).
- For a worktree meant for a child or a side look, pass `follow_worktree: false` or use `worktree::create`; neither moves the caller.

## Quick start

```sh
npm install iii-sdk
```

```ts
import { registerWorker } from 'iii-sdk'

const iii = registerWorker(process.env.III_URL ?? 'ws://127.0.0.1:49134')

const result = await iii.call({
  function_id: 'shell::exec',
  payload: { command: 'echo', args: ['hello'] },
})

console.log(result)
```

A script like this started through `shell::exec` or `shell::exec_bg` does not see the worker's `III_URL`, so it falls back to `ws://127.0.0.1:49134`: pass `III_URL` in that call's `env` (or list it in `env.allow`) to point it at an engine.

The example runs on the host. The same payload retargets at a microVM with `target: { kind: 'sandbox', sandbox_id: '<uuid>' }`. The other entry points are `shell::exec_bg`, `shell::status`, `shell::kill`, `shell::list`, `shell::config-status`, plus the `shell::fs::*` family (`ls`, `stat`, `read`, `write`, `grep`, `sed`, `mkdir`, `rm`, `chmod`, `mv`).

## Functions

| Function | Purpose |
|---|---|
| `shell::exec` | Run a command in the foreground; returns stdout, stderr, exit code, and timing. Blocks until exit or timeout; on the host target a process the command leaves in the background is not waited for (`output_open: true`): each stream is read until a second of silence after the command exits, or until the timeout if that process keeps writing. Start one that must stay up with `shell::exec_bg`. Accepts optional host-only `cwd` (confined to `fs.host_roots` when set, else absolute), `env` (deny-only, gated by a dangerous-key denylist), and `stdin` (string piped to the program's stdin, then EOF) — see [Per-call `cwd`, `env`, and `stdin`](#per-call-cwd-env-and-stdin-host-target). `follow_worktree: false` keeps the session in its folder when the command adds a git worktree — see [The session follows a worktree it creates](#the-session-follows-a-worktree-it-creates). |
| `shell::exec_bg` | Spawn a command as a background job; returns `{ job_id, argv }` immediately. Accepts an optional caller-chosen `job_id` on host and sandbox targets so you can [observe its completion before starting the job](#background-job-completion-shellon-job-finished). Host-targeted jobs run until they exit or `shell::kill` terminates them — unbounded by default, and capped only when the operator sets a positive `max_bg_timeout_ms` (default `0` = unbounded), after which a runaway job is killed and its status becomes `killed`. Sandbox jobs honor `timeout_ms`. Same optional host-only `cwd`/`env`/`stdin` as `shell::exec`. Host commands run in their own session, without a terminal: one that needs it (a password or host-key prompt) fails, and a job that stays stopped for 30 seconds is killed with the reason in its stderr. `description` says what the job is, for the person who sees it in the Chat ("Dev server"). |
| `shell::status` | Fetch one job's full record: state, exit code, and captured stdout/stderr. A running host job shows the last 8 KiB of each stream, flagged truncated when there is more, and the first `max_output_bytes` once it ends (a stream that a grandchild holds open past the job's end keeps the last 8 KiB). A missing id — one that never existed, aged out past `job_retention_secs`, or was lost when the worker restarted (job records live only in its memory) — returns an `S211` ("no such job") error that says so. |
| `shell::list` | Enumerate current jobs as lightweight summaries; argv, stdout, and stderr are redacted. |
| `shell::kill` | Terminate a running background job by `job_id`, or what a finished job of a harness session left running in its process group (its `status` stays what it was). Sandbox jobs cannot be hard-killed: the record flips to `killed` but the in-VM process runs until its `timeout_ms` (or `sandbox::stop`). |
| `shell::kill-session-jobs` | *(harness-internal — not agent-callable)* Kill every running background job of the given `session_ids`, and what a finished one left running in its process group; returns `{ killed }`. The harness stamps the calling session on each agent's `shell::exec_bg`, and `harness::stop` calls this for the stopped session tree. A job whose call named no session never matches. |
| `shell::background::list`, `::read`, `::stop` | *(harness-internal — not agent-callable)* The background jobs of `session_ids` for the person's Chat, which reads them through the harness's `iii::background::*`: see [Background jobs in the Chat](#background-jobs-in-the-chat-shellbackground). |
| `shell::config-status` | *(operator/automation only — not agent-callable)* Report the last hot-reload outcome: `last_outcome` (`applied`/`rejected`), `last_error`, and `rejected_reloads` (count since boot). A rejected outcome or non-zero count means a stored config was refused and shell is enforcing an older policy than the central store. Takes no arguments. |
| `shell::fs::ls` | List a directory's entries with structured metadata, sorted by name and paginated: `page` (1-based, default 1), `page_size` (default 500, max 2000); the response carries `total`, `page`, `page_size`, `has_more`. |
| `shell::fs::stat` | Read one path's metadata (size, mode, symlink flag). |
| `shell::fs::mkdir` | Create a directory, optionally with missing parents. Returns `{ created, path, already_existed }`. |
| `shell::fs::rm` | Remove a file or directory, optionally recursive. Returns `{ removed, path, was_present }`. |
| `shell::fs::chmod` | Change a path's mode, and optionally its uid/gid. Returns `{ entries_changed, path, recursive }`. (**Breaking**: field renamed from `updated` to `entries_changed`.) |
| `shell::fs::mv` | Rename or move one path within the jail. Returns `{ moved, src, dst, overwrote }`. |
| `shell::fs::grep` | Recursive regex search across a tree; returns structured matches. Keys are singular `include_glob`/`exclude_glob`; the case flag is `ignore_case`. |
| `shell::fs::sed` | Regex find-and-replace across one file or many. |
| `shell::fs::write` | Write a file. Simplest form passes inline string `content` (host target only): `{ path, content: "file text" }`, with `mode` (octal, default `"0644"`) and `parents: true` to create parents. A `ContentRef` object in `content` instead streams large/staged payloads through an SDK channel (temp file + atomic rename) and is **required** for sandbox targets — an inline string on a sandbox target returns `S210`. Batch form: pass `files: [{ path, content, mode?, parents? }, ...]` (host, inline per file) to write several files in one call; the response then carries per-file `files: [{ path, bytes_written }]`. A single-file write leaves `files` empty and returns `{ bytes_written, path }`. Supplying both single `path`/`content` and `files` returns `S210`. |
| `shell::fs::read` | Stream a file's bytes out through an SDK channel. For an inline read on the web surface, use the `harness::fs::read_inline` wrapper instead. |
| `shell::scm::commit-message-config` | *(console only)* The live `commit_messages` settings: `{}` → `{ model: string \| null, thinking, instructions }`. See [Commit messages](#commit-messages-shellscm). |
| `shell::scm::commit-message` | *(console only)* Write a git commit message for a diff, through `router::draft` unless a model is set: `{ changes, recent_subjects?, scope?, fallback_model?, previous?, change? }` → `{ message, model }`. See [Commit messages](#commit-messages-shellscm). |
| `shell::scm::branch-name`, `shell::scm::stash-message` | *(console only)* Write that text through `router::draft`: `{ text, scope?, previous?, change? }` → `{ text, model }`. See [Other texts](#other-texts). |
| `shell::scm::repository` | *(console only)* The repository of a folder: `{ path }` → `{ repository: "owner/name" \| null, host: "github.com" \| null }`, from its git remote `origin`; both or neither. The remote's address stays in the worker, because it can hold a password. `GIT_FAILED` when git couldn't be asked. |
| `shell::worktree::create` | *(console only)* Make a git worktree of a repository, from the newest commit of the remote: see [Worktrees](#worktrees-shellworktree). |
| `shell::worktree::list` | *(console only)* The worktrees `create` made in a repository: `{ path }` → `{ worktrees: [{ path, branch?, last_used_at, folder_gone? }] }`. See [Disk space](#disk-space-of-worktrees). |
| `shell::worktree::free` | *(console only)* Give back the space of packages and builds in one of them: `{ path, dry_run?, at_least_bytes? }` → `{ path, folders, freed_bytes }`. See [Removing worktrees](#removing-worktrees). |
| `shell::worktree::name` | *(internal)* Call a worktree's branch after what the work is about: `{ path, title }` → `{ branch, renamed }`. |
| `shell::worktree::usage` | *(console only)* What removing one of them would free: `{ path }` → `{ frees_bytes, linked_bytes, at_most, complete }`. See [Disk space](#disk-space-of-worktrees). |
| `shell::worktree::remove` | *(console only)* Remove one worktree `create` made, with its branch, if nothing gets lost: `{ path, dry_run? }` → `{ path, branch? }`. See [Removing worktrees](#removing-worktrees). |
| `shell::worktree::sweep` | *(console only)* The same for every such worktree of a repository that nobody used for a while: `{ path, in_use, unused_days, dry_run? }` → `{ removed: [{ path, branch? }], kept: [{ path, why, unused? }] }`. See [Removing worktrees](#removing-worktrees). |
| `shell::worktree::restore` | *(console only)* Make a worktree again whose folder is gone, on its branch: `{ path, dry_run? }` → the answer of `create`. See [Bringing one back](#bringing-one-back). |
| `shell::worktree::setup::get`, `::cancel` | *(console only)* How far a `shell::worktree::create` with a `setup` id is, and stopping it: see [Worktrees](#worktrees-shellworktree). |
| `shell::repository::clone` | *(internal)* Clone a repository in the background: `{ url, path, key?, older_files_later? }` → `{ clone, created }` at once. See [Cloning](#cloning-a-repository-shellrepository). |
| `shell::repository::clone-with-account` | *(internal)* The same with the login of the `github` worker, which git does not get to know: also `{ account: "github", repository_id? }`. See [Cloning with an account](#cloning-with-an-account). |
| `shell::repository::create` | *(internal)* Make a new repository from a name: `{ name, parent, key? }` → `{ path, branch, commit?, commit_failure? }`. See [A new repository](#a-new-repository-shellrepositorycreate). |
| `shell::repository::status` | *(internal)* How clones stand: `{ id? }` → `{ clones }`, the newest first. |
| `shell::repository::stop` | *(internal)* End a clone and delete what it fetched: `{ id }` → its status. |
| `shell::repository::retry` | *(internal)* Start a clone again that failed, was stopped or interrupted: `{ id }` → its status. |
| `shell::repository::forget` | *(internal)* Take a clone that ended off the list: `{ id }` → `{ forgotten }`. |

Every `shell::fs::*` call accepts the same optional `target` as `exec`, so host and sandbox share one wire shape.

## Code surface (`coder::*`)

The shell worker also serves the **`coder::*`** code-file functions (the former
standalone `coder` worker, folded in). They are agent-ergonomic, structured
file operations that share `shell::fs::*`'s jail (`fs.host_roots`). When it's
empty (the shipped default — see [Zero-config default](#zero-config-default)),
both surfaces are unjailed and `coder::*` keeps the engine workspace cwd +
`/tmp` only as relative-path anchors.

| Function | Purpose |
|---|---|
| `coder::info` | Discover the jail: roots, caps, response budgets, exclude/non-accessible globs. Call first. |
| `coder::read-file` | Windowed reads (`line_from`/`line_to`), `stat` probe, byte-budgeted full reads, and multi-file batch reads. |
| `coder::search` | Literal/regex content + path search over a folder or one file, with context lines, bounded by match/byte budgets. `respect_gitignore: true` skips what `.gitignore` hides; `fuzzy_paths: true` ranks path matches quick-open style, best first. |
| `coder::list-folder` | Paginated single-folder listing. |
| `coder::tree` | Recursive depth- and per-folder-bounded directory snapshot. |
| `coder::create-file` / `coder::update-file` / `coder::delete-file` / `coder::move` | Batched create, line/regex edits, delete, and atomic rename/move. After create or update writes a `worker-compose.yaml`, the worker asks `compose::validate` about it, and that file's result carries a `notice` when the validator refuses the file's format (codes `INVALID_COMPOSE_FILE`, `UNSUPPORTED_WORKER_SOURCE` and `RESERVED_ENV_OVERRIDE`). The write stands. Each entry is checked after the whole call has written, so two entries that name one file are both judged on what the file holds then. A file with a `$` or a `\` in it, or over `max_read_bytes`, is not checked, and on Windows no file is; a file that mentions `env_file` gets no notice for a reserved name. |
| `coder::list-templates` | The worker templates `coder::scaffold-worker` creates from, with their language and the compose containers they need. Read from `code.templates`: a local `dir`, or a cached shallow clone of `url` at `ref` (`refresh: true` clones it again). |
| `coder::scaffold-worker` | Create a worker from a template in a missing or empty folder whose last segment is the worker name (default `workers/<name>`), all or nothing, with the template's name token replaced in paths and text, and return `compose_add`, the `compose::add` payload to send whole, adding `start_after` to its entry and missing `requires` as more entries (`{ workers: [compose] }`; the bare `worker` string form drops the scripts). Writes go through the `coder::create-file` path and show in the turn summary. |

Roots come from `fs.host_roots` (with the cwd+`/tmp` fallback noted above);
protection globs come from `code.non_accessible_globs` in the shipped
`config.yaml`'s `code:` block — the **same** list `shell::fs::*` enforces.
`coder::*` returns its own `C2xx` codes. Since 0.10.0, shared `C2xx` and
`S2xx` numbers mean the same failure class; coder-only failures are called
out explicitly below:

| Code | Meaning | fs twin |
|---|---|---|
| `C210` | Malformed input: bad payload, illegal line numbers, overlapping ops. | `S210` |
| `C211` | Path not found, permission denied, matched `non_accessible_globs`, or under `fs.denylist_paths` — deliberately ONE code and wording for all four, so a caller can't probe for a denied path's existence. The wording names `coder::info`'s `non_accessible_globs`, so an agent can check a path against them and tell the person it is protected. | `S211` |
| `C213` | `create-file`/`move` saw an existing target and `overwrite=false`. | `S213` |
| `C215` | Path escapes every allowed root, lexically or through a symlink (jailed mode only). | `S215` |
| `C216` | Underlying I/O error. | `S216` |
| `C218` | File exceeds `max_read_bytes`/`max_write_bytes`. | `S218` |
| `C220` | Path resolves inside a configured root but outside the per-call `scope_root` the session is scoped to, or an agent's write reaches [what only a person changes](#harness-session-scope-fs_scope). | `S220` |
| `C221` | Optimistic whole-file save conflict: the file no longer matches `expected_revision`; no bytes were written. | n/a |
| `C230` | Worker templates unavailable: `code.templates.dir` holds no template manifest, or the templates repo cannot be cloned and no cached copy exists. | n/a |
| `C231` | `coder::scaffold-worker` named a template that does not exist or has no `worker:` block. | n/a |
| `C232` | Worker name breaks `^[a-z][a-z0-9]*(-[a-z0-9]+)*$` (1–63 characters), or the scaffold `directory` does not end with the worker name. | n/a |
| `C233` | Scaffold target directory exists and is not empty; nothing was written. | n/a |
| `C234` | Invalid template: a bad `template.yaml` or `worker:` block, a `files:` entry that is absolute, contains `..`, is missing or leaves `worker.dir` through a symlink, a worker file that is not UTF-8 text (binary files are not supported), or no `containers.<worker.compose>` in its `worker-compose.yaml`. Nothing was written. | n/a |
| `C235` | `coder::scaffold-worker` with `start` (the default) found a container named after the worker already in the stack: adding it would repoint that container at the new folder. Checked before any write, so nothing was written; pick another name, or pass `start: false`. | n/a |

No separate install: `iii call compose::add worker=ide` brings the whole surface.

## Terminal sessions (`shell::pty::*`)

The console's terminal runs on this worker: `shell::pty::open` starts a
persistent host PTY, `write` sends base64 keystrokes, `resize` follows the
pane, `attach`/`detach` survive a reload (buffered output replays from a
sequence number, out of a 2 MiB ring buffer), and `close` terminates the
session. These are console plumbing — flagged `internal` and `trace_hidden`,
so their spans stay out of the default trace view; one span per keystroke
buries the work worth reading.

What is typed and what the terminal shows go to the page that opened it, and
nowhere else. `open`, `write`, `attach` and `adopt` carry them, or the keys to
the session: they cannot be observed (`NOT_OBSERVABLE`), their input, answer and
error text are not in the traces, and an error does not repeat what was typed.
The ADE registers the page's own output function so that nobody else observes it
either.

A session runs the user's login shell by default, or the program a caller
names:

| Field on `open` | Meaning |
|---|---|
| `program` | Program to run instead of the login shell, resolved on PATH. A caller that can open a login shell can already run any program by typing it, so this is reach, not privilege — it is what lets a session BE one program, with no shell around it. |
| `args` | argv for `program`; ignored without it. |
| `env` | Extra environment for the session. Deny-only exactly like `shell::exec`'s per-call `env`: an exec-hijacking key (`PATH`, `LD_*`, `DYLD_*`, `BASH_ENV`, ...) refuses the whole call, and so does a key that is not a variable name (`[A-Za-z_][A-Za-z0-9_]*`) — a key like `PATH=/tmp/evil` would otherwise carry its own assignment past the `PATH` rule. |

`cwd` resolves through the same jail as `shell::fs::*`, so what it can reach is
whatever that config says:

- `fs.host_roots` set: a session can only start inside a configured root.
- `fs.allow_unjailed: true` with `fs.host_roots` empty (**the shipped
  default**): there is no root to be inside, and `cwd` reaches the real
  filesystem, held back only by `fs.denylist_paths`.

Either way this bounds where a session STARTS. A login shell can then `cd`
anywhere its user can, which is the point of a terminal.

Output goes to a browser-registered console handler and nowhere else:
`iii::<worker>-ui::pty-output::console-<browser-id>`. The `<worker>-ui`
segment is not pinned to this worker's own page — a worker that runs its own
program in a session serves its own console page, and therefore its own
handler — but the shape is enforced, so a session can never be pointed at an
arbitrary function on the bus.

Each pane carries a font-size stepper (8–40 px, 14 by default; Ctrl or ⌘ +
scroll does the same). The size is a browser preference rather than a worker
setting — the same person reading the same engine from a laptop and from a
wall display wants two different answers — so it is stored per browser and
read by every terminal the console renders, this worker's panes and the
agent-CLI pages alike. A change refits the pane, which resizes the PTY
through the ordinary `shell::pty::resize` path.

### Taking a session back (`shell::pty::adopt`)

The reconnect token is what proves a caller opened a session, and a browser
that loses its storage loses the token while the program keeps running — an
agent still working in a workspace nobody can reach. `shell::pty::adopt` is
the way back, under two rules that keep it from being a way in:

- **The session must be unattached.** A terminal someone is watching is never
  taken from them; only one nobody holds.
- **The new output handler must name the same console page as the old one.**
  The browser id may differ — that is the point — but `iii::claude-ui::…`
  cannot adopt a session whose output went to `iii::pi-ui::…`.

Credentials rotate on adoption, so whatever the previous owner still held
stops working, and an in-flight retry of the old attach cannot resurrect it.
`shell::pty::sessions` is how a page finds its orphan: every session reports
`ui`, the console page it belongs to (a page, never a browser), whether or not
anyone is attached.

`shell::pty::sessions` lists live sessions with their program, cwd, status,
last sequence number, replayable frames and bytes, and current output target.
No credentials: it exists to separate a terminal that shows nothing because
no output arrived from one whose frames the browser dropped.

## Commit messages (`shell::scm::*`)

The Commit panel's **Generate** button writes a commit message for the ticked
changes. By default [`llm-router`](https://github.com/iii-hq/workers/blob/main/llm-router/README.md)
writes it with a small model, in the style you set there. The page runs git
and prepares the diff text, and this worker brings the rules for a commit
message. Both functions are console-only (`internal: true`, denied to agents in
`iii-permissions.yaml`: a call spends model budget outside the harness loop's
accounting). Every way needs a provider on `llm-router`.

Who writes:

1. The model in `commit_messages.model`, when you set one.
2. `router::draft`, with the model, thinking and style of the router's `writing`
   settings.
3. The chat's model (`fallback_model`), when `llm-router` is too old to have
   `router::draft`.

After a message was written, **Shorter** and **Try again** under the field change
it, and **Undo** steps back through the versions to what you had typed. When you
edit a written message it is yours: the versions between are gone, and **Restore
draft** swaps it with what you had typed before.

| Function | Request | Response |
|---|---|---|
| `shell::scm::commit-message-config` | `{}` | `{ "model": string \| null, "thinking": string, "instructions": string }` from the live config (`model` trimmed, blank → `null`). |
| `shell::scm::commit-message` | `{ "changes": string, "recent_subjects"?: string[], "scope"?: string[], "fallback_model"?: string \| null, "previous"?: string, "change"?: "shorter" \| "again" }` | `{ "message": string, "model": string }`, `model` being the one that wrote it. |

- **Change a message**: `previous` is the message, `change` says how: `shorter`,
  or `again` for another version. Without `previous`, `change` is ignored.
- **Settings of a project or repository**: `scope` goes to `router::draft` as it is. The
  page sends `["project:<id>", "repo:<owner>/<name>"]`: the chat project whose
  folder holds the checkout (for a worktree, the main checkout) and the
  repository of the remote `origin`, in small letters. Without a harness, a project
  or such a remote that part is left out. When it can't be read, Generate stops and
  says why: the setting it would miss can name another model. The other ways to
  write don't know a scope, so it goes on without one when `commit_messages.model`
  is set or the router has no `router::draft`.
- **Protected files**: of a file `code.non_accessible_globs` protects, the page
  sends the name and not the content.
- **Rules**: an imperative summary of at most 72 characters, an optional
  72-column body, in the style of `recent_subjects`. They are the kind `commit` of
  `router::draft`, so the router's `writing` settings for that kind count too.
  `commit_messages.instructions` win over all of these.
- **Your own model, or the chat's**: asked through `router::complete` (120 s
  timeout, at most 1024 output tokens). `provider::model` is split on the first
  `::` into the router's `provider` and `model`; a bare id sends only `model`.
  `commit_messages.thinking` is sent as `thinking_level`; `default` omits it.
- **A long diff**: 60000 characters are read, and the page sends no more: it keeps
  the start and marks the cut with `[diff truncated]`. Of a longer `changes` from
  another caller, `router::draft` keeps the start and the end, the other ways the start.

### Other texts

**Generate** also writes, with the same Shorter, Try again and Undo, where there is
something to write from:

- a stash's message, from the changes set aside;
- the name of a new branch, from the uncommitted changes it takes along, the
  commit it starts at or the stash it unpacks;
- a new name for a branch, from the subjects of its own commits.

Only `router::draft` writes these. Of a protected file (`code.non_accessible_globs`)
the page sends the name and never the content, for a commit message too.

| Function | Kind | What `text` holds | What comes back |
|---|---|---|---|
| `shell::scm::branch-name` | `branch` | What the branch is for, and recent branch names | A name git takes, at most 64 characters. It may be in use already |
| `shell::scm::stash-message` | `stash` | The changes set aside | One line |

Both take `{ "text": string, "scope"?: string[], "previous"?: string, "change"?: "shorter" \| "again" }`
and answer `{ "text": string, "model": string }`. They are console-only too.

Errors carry `{ code, message }`:

| Code | Meaning |
|---|---|
| `NO_MODEL` | Nothing can write now: `router::draft` found no model that answers, or it doesn't exist and no model was set or passed. |
| `EMPTY_CHANGES` | `changes` is empty or whitespace. |
| `EMPTY_TEXT` | `text` is empty or whitespace. |
| `NO_WRITER` | There is no `router::draft`, and only it writes this kind: start or update `llm-router`. |
| `ROUTER_FAILED` | The call failed. For `router::complete` (provider not configured, `llm-router` not installed, timeout, or a turn that ended in an error) the message names the router's reason; for `router::draft` only a code, never your text. |
| `EMPTY_MESSAGE` | The model answered with no usable text. |

## Worktrees (`shell::worktree::*`)

`shell::worktree::create` makes a git worktree of the repository a folder is in, as `<repo>.<branch>` beside its main checkout. It is a console function: an agent runs `git worktree add` itself, and [its session follows](#the-session-follows-a-worktree-it-creates).

| Field | Meaning |
|-------|---------|
| `path` | Any folder in the repository, or in one of its worktrees. |
| `branch` | An existing branch is checked out; a new name becomes a new branch. Left out: a new `chat-<id>`. |
| `base` | Where a new branch starts: a branch, tag or commit. Left out: the default branch. Refused for a branch that exists and has no worktree yet; one that has a worktree is given back as it is, and `base` is not looked at. |
| `from_remote` | Default `true`: fetch the base branch and start from the remote's newest commit. Without that branch on a remote, the local one counts. The new branch has no upstream then: it is one of its own, and a plain `git push` must not aim at the base. `false` starts from what is here. |
| `setup` | An id of the caller's choice, new for every worktree, to follow the call by: see below. |

**Fast checkout.** The worker keeps up to three checkouts per repository under `data/shell/worktree-checkouts`, and the files of a new worktree share their disk space with one of them until they change. That works on APFS (macOS), and on Btrfs or XFS with reflinks (Linux), on the same volume and with git 2.42 or newer. Any other disk, a sparse checkout, Git LFS and other filters get an ordinary checkout. `worktrees.fast_checkout: false` turns it off.

It answers `{ path, folder, branch, created, base?, commit?, note?, disk? }`. `folder` is the subfolder `path` named, inside the worktree, or the worktree itself when it has no such subfolder or that one is denied. `created: false` means the branch already had this worktree. `note` is one sentence for the person: why it does not start from the remote's newest commit (the fetch failed, the remote has no such branch, no default branch is known here), that local commits were left out, that the space a worktree takes or the disk has free is not known, or that the `post-checkout` hook failed. A refused or failed call leaves no folder and no branch behind, with two exceptions, and the error (`S216`) names the folder then: when a `post-checkout` hook fails and has made the repository's git settings unreadable, and when git ran out of time and nobody can tell that the folder is its own. The new folder, the one named by `path` and the main checkout must be inside `fs.host_roots` when those are set, and none of them in `fs.denylist_paths`. `denylist_patterns` is not asked: it is for the commands a caller writes, and here git gets fixed ones. Git and the repository's hooks run with the environment `shell::exec` gives a command (`env.inherit`, `env.allow`).

**Following it.** A fetch and a checkout can take minutes. With a `setup` id, a page shows how far the call is and can stop it. `shell::worktree::setup::get { id }` answers `{ setup }`, also after a reload; `shell::worktree::setup::on-changed` is called with the same object while it moves on, at most every ~100 ms (filter on `input.id`):

`{ id, revision, phase, started_at_ms, ended_at_ms?, branch?, base?, path?, steps, error?, answer? }`

`phase` is `running`, `done`, `failed` or `cancelled`, and `revision` goes up with every change. A `done` one has what the call answered as `answer`, for a page that was reloaded in between. Each step is `{ id, label, status, started_at_ms?, ended_at_ms?, percent?, detail? }`: `fetch` and `checkout` today. Show whatever steps there are by their `label`. `status` is `pending`, `running`, `done`, `skipped`, `warning` (done, but not as asked for, such as an unreachable remote) or `failed`. `percent` is git's own, of the files it writes, and gone while a hook runs after them.

`shell::worktree::setup::cancel { id }` stops it and answers `{ cancelled, setup }` once the folder and the branch the call made are gone (a base branch it has fetched stays fetched); the call itself fails with `S225`. When the folder can't be removed, it answers `cancelled: false`, and the setup and the call (`S226`) name what is left. A branch that existed before stays. One that had ended already stays as it is, with `cancelled: false`. An id that is still running is refused for a second worktree. Setups are kept in memory, the last 50 after their end.

### Disk space of worktrees

On most Linux disks (ext4) every worktree takes its full size. Before `create` fetches or writes anything it works out what the new one will take: the files of the checkout `path` is in, by the sizes in git's index, each rounded up to 4 KiB. When a kept checkout can share its files (see Fast checkout), that is nothing; the first worktree of a repository always takes its full size, and when a fast checkout does not work out after all, it is asked again whether there is room for an ordinary one. In a bare repository it is not known: then it is not counted, and `note` says so. If less than `worktrees.keep_free_mb` (default 10240, `0` turns this off) would be left free on the disk, `create` refuses with `S227` and says what is needed, what is free and what has to stay free. A disk that does not say what is free is no reason to refuse; then `note` says that the limit was not looked at. A checkout is only kept for the next worktree when the disk has room for it by the same rule.

`create` answers with `disk: { bytes, shared }`: what the files of the new worktree take, and whether they share their space with another copy until they change (then `bytes` counts only the files in which it differs from the kept checkout, often 0). It is left out for a worktree that was there already, and when it is not known.

`shell::worktree::name` takes a folder in a worktree and a `title`, and calls the branch after it: "Fix the login button" becomes `fix-the-login-button`, at most 40 characters, with `-2` and so on when another branch has that name, here or on a remote. That is only done to a branch `create` named itself (`chat-1a2b3c4d`), while it is checked out in the worktree it was made for and on no remote. Any other keeps its name, and so does one whose title has no letters a branch is written with; the answer `{ branch, renamed }` says which it is. The folder keeps its name, as programs and chats know it by that.

`shell::worktree::list` takes `path`, any folder in the repository, and gives the worktrees this worker's `create` made there (see the mark below): `{ worktrees: [{ path, branch?, last_used_at, folder_gone?, freed? }] }`. `last_used_at` is in milliseconds since 1970 and is what `sweep` goes by. It does not look at the worktrees' files.

`shell::worktree::usage` takes the folder of one of them and looks at every file in it, so ask for one at a time:

| Field | Meaning |
|-------|---------|
| `frees_bytes` | The disk space removing it would free. Blocks count, not lengths. |
| `linked_bytes` | The space of files that also have a name outside the worktree, as with pnpm's store. Not freed, and not in `frees_bytes`. |
| `at_most` | `true` on a disk that lets files share their space (APFS, Btrfs, XFS, ZFS, bcachefs): it does not say which do, so `frees_bytes` is a limit. Also on Windows, where files with a second name outside, as with pnpm's store, are not told apart. |
| `complete` | `false` when it took longer than 30 s or a folder could not be read; the numbers are then too low. |

It follows no links and does not leave the disk.

### Removing worktrees

`shell::worktree::create` leaves a mark, `iii-worktree.json`, in git's own folder for the worktree (`.git/worktrees/<id>`): the branch it was made for, the commit that branch started at, and whose it is, as a digest of this worker's data folder. Git deletes it with the worktree. The two functions below only touch a worktree with a mark of this very worker. One made by hand, by an older version, or by the worker of another engine on the same computer is never removed: this one cannot know who uses it.

`shell::worktree::remove` takes the worktree's own folder as `path` and removes it with its branch. It refuses with `S224` and says in one sentence what would be lost, and there is no `force`:

- uncommitted changes or untracked files, also changes git was told not to show (`assume-unchanged`, `skip-worktree`);
- ignored files that are nowhere else, such as `.env` or a local database. These go without a question, because nothing is lost with them: a folder `node_modules`, a folder with a valid [`CACHEDIR.TAG`](https://bford.info/cachedir/) in it (Cargo writes one into `target`), a symbolic link (not what it points to), and a file whose content is the same as that of the file at the same path in the main checkout. A file over 4 MiB is not compared, so it keeps the worktree;
- commits that neither a remote nor the default branch has. A squash-merged branch counts as merged once the default branch, here or as last fetched, has all its changes. Any remote's default branch counts for that, also one added since: the commits are in this repository then, on a branch that stays. It is no question to a remote. A file with a merge driver of its own is never merged for this look, and neither is a branch that shares more than one last commit with the default branch: then the commits count as only here. When the default branch does not have the commits, every remote the worktree was made with is asked once per call which branches it has now (`git ls-remote`). One that was added since, or that has another address by now, is not asked, and the answer names it. A remote branch known here, such as `origin/x`, only counts while the remote still has a branch at the very same commit: not when it was deleted there, or moved on since the last fetch. A remote that does not answer does not count, and the answer names it. Nothing is fetched or pruned, and no hook runs;
- a commit made while no branch was checked out and then left (`git switch` to a branch), if no branch and no remote has it: only the worktree's own log knows it. Amended and rebased commits do not count;
- a stash made on its branch. Stashes belong to the repository and would stay, but the branch they name would be gone. For a worktree on no branch: a stash made on a commit that no branch has;
- something that still runs in it: a background job this worker started there, or a terminal it opened there. On Linux and macOS also any other process of the same user that has its working folder in there; one that cannot be read does not count. Other systems do not tell this: there `sweep` keeps every worktree and says so, and `remove` does too, unless it is called with `nobody_there: true`;
- a lock (`git worktree lock`), or another git at work there;
- another worktree inside it, or one that has the same branch checked out (`git worktree add --force`);
- a submodule that is checked out in it, or was;
- an unfinished rebase, merge, cherry-pick, revert or bisect.

Build output in an ignored folder without a `CACHEDIR.TAG`, such as `dist`, keeps the worktree too: nobody can tell it from data.

**Right before it is deleted**, the folder gets another name beside its old one, `.iii-removing-<id>`, so that nothing new starts in it, and is looked at once more: changes, untracked and ignored files, another commit, running programs. If anything came up it gets its name back and stays. If it cannot be renamed, for example because a file in it is in use, it stays too. Meanwhile git's own lock is on the worktree, so `git worktree prune` does not forget it. The worker also notes the move in its own data folder (`data/shell/worktrees-aside`). Both take a little space, so every worktree keeps 16 KiB for that in git's own folder for it (`iii-reserve`), which a removal gives up when the disk is full. When the worker dies in between, its next start gives the folder its old name back, as does the next `sweep` or `create` in that repository or `remove` of this worktree. An empty folder that has the old name by then is replaced; anything else there is left alone, and the worktree waits until the name is free. A system lock on git's lock file tells a worker that is still at it from one that died. If it died while deleting, tracked files can be missing then: `git restore .` brings them back. No folder is ever deleted for having such a name.

An edit deep inside an ignored folder that may go (a `node_modules`, a `target` with its tag) leaves no trace that is looked at, and goes with the folder. A git repository in there keeps the worktree, as it can have commits of its own, and the answer names it.

**Looking starts nothing.** All these looks read git without the file watcher, filters, merge drivers and hooks set up in the repository, and fetch nothing. A file with a filter, as with Git LFS, that was written again since git last noted it counts as changed, also when it holds the same: an ordinary `git status` in the worktree puts that right.

The answer is `{ path, branch? }`. `branch` is the one that went too: the branch `create` made, while it is still checked out there and is not the default branch. A branch that was there before the worktree stays, and so does one that got a commit in the meantime. A worktree whose folder was deleted by hand goes as well, unless git still has staged changes of it or the repository of a submodule, or the folder was not beside the main checkout: it may be on a disk that is not connected.

`shell::worktree::free` takes the folder of one that has to stay, `{ path, dry_run?, at_least_bytes?, nobody_there? }`, and gives back the space of what a build makes again: each `node_modules`, and each folder with a valid `CACHEDIR.TAG`, where git ignores the whole folder. Nothing else goes, and it follows no link and looks into no repository inside the worktree. A `node_modules` or a cache with a repository somewhere in it stays. Each folder is first moved into git's own folder for the worktree, in one step, and deleted there, so nobody finds half of one; what a worker that died left there goes the next time. On another disk than the repository's it stays. It refuses with `S224` while something runs in the worktree, while it is locked, or while another git is at work there. The answer is `{ path, folders, freed_bytes }`. It does not count as a use of the worktree, and `list` says `freed: { at, bytes }` from then on.

`shell::worktree::sweep` does the same for every marked worktree of one repository:

| Field | Meaning |
|-------|---------|
| `path` | Any folder in the repository, or in one of its worktrees. |
| `in_use` | Required: every folder a chat still works in, as absolute paths. A worktree that is one of them, or has one inside, stays. A folder further up, such as the home folder, keeps nothing: a worktree can vanish under a chat up there that only reads in it. |
| `unused_days` | At least 1. Only a worktree last used longer ago than this goes. |

It answers `{ removed: [{ path, branch? }], kept: [{ path, why, unused? }] }`. `why` says what keeps one. `unused` is `true` when it was not used for `unused_days` and only what would be lost keeps it, so `shell::worktree::free` can still take what a build makes again; otherwise it is left out. Worktrees without the mark are in neither list. The last use is the newest time of: git's files for the worktree (`HEAD`, its log, the index, the last fetch and commit message), the mark, which `create` renews when it hands out a worktree that is there already, the worktree's folder, and the files and folders directly in it. A worktree that cannot be read, or whose times cannot be told, stays.

With `dry_run: true` both give the same answer and change nothing. A removal that broke off before is only named then, and set right by the next call without it.

### Bringing one back

`shell::worktree::restore` takes the folder of a worktree that is gone, or a folder that was inside it, and makes the worktree again in the same place, so that a chat can go on where it was. It looks for the repository beside that folder and takes the first of these:

1. **Git still lists the worktree:** only its folder was deleted, by hand. It is filled again from git's index, so what was staged is there. Edits that were not staged are gone. After an unfinished merge the files with conflicts are missing, and `note` says how to get them.
2. **`remove` or `sweep` took it.** Before they drop the branch they leave a ref, `refs/iii/worktrees/<folder>/<branch>`, at its last commit; without one the branch stays. The worktree comes back on the branch it was on, at that branch's newest commit. A branch that went too is made again at the kept commit, and belongs to the worker as before. A worktree on no branch leaves no ref.
3. **Exactly one branch fits the folder's name,** after a `git worktree remove` by hand.

The ref goes when the worktree is back and has that commit, or when `create` makes another one in the same place. There is one for each place: the next removal there takes it over. It keeps the commit from git's own clean-up, for as long as it is there. No branch list shows it, and a plain push or fetch leaves it alone, but `git push --mirror` takes it along, and `git fetch --prune` in a mirror clone deletes it. To drop all of them: `git for-each-ref --format='delete %(refname)' refs/iii/worktrees | git update-ref --stdin`.

`S223` means nothing is known of a worktree there. `S210` means it can't come back right now: its branch is checked out somewhere else, it was on no branch, it is locked, or its folder is there. Ignored files such as `node_modules` don't come back. With `dry_run: true` nothing is made.

## Cloning a repository (`shell::repository::*`)

`shell::repository::clone` brings a repository onto this computer. It answers at once, the clone goes on in the background, and `shell::repository::on-changed` tells how far it is. The functions are internal: another worker offers them to people and agents.

| Field | Meaning |
|-------|---------|
| `url` | `https://…`, `ssh://…` or `git@host:path`; the address of one of the repository's pages (a file, a branch, a pull request); or `owner/name` for GitHub. |
| `path` | The folder it gets, as an absolute path. Its parent has to be there and inside `fs.host_roots`; the folder is new or empty. Not a `.git`, by any spelling, not inside a bare repository (git would take files of the new one for its own), and not in this worker's data folder. |
| `key` | Any text. A second call with it gives the same clone, whatever became of it (`created: false`). |
| `older_files_later` | Default `false`. `true` fetches older versions of files when they are needed, which takes the network later. |

A clone's status is `{ id, url, login_removed, path, older_files_later, state, revision, stage?, percent?, received_bytes?, bytes_per_second?, heard_at, started_at, ended_at?, failure?, found?, account? }`:

- `state`: `waiting` (three run at once, the others wait in line), `running`, `done`, `failed`, `stopped`, or `interrupted` when the worker ended in the middle.
- `stage`, while it runs: `connecting`, `counting`, `receiving`, `resolving`, `checkout`, `finishing`, with `percent` of that stage. `heard_at` is when git last said something; after a while without a word a speed is none any more. Times are in milliseconds since 1970.
- `failure`: `{ reason, message }`. `message` is for a person. `reason` is `no_network`, `not_found` (or the login cannot see it), `login_refused` and `other_repository` (both only with an account), `unknown_host`, `address_refused`, `no_room`, `too_large`, `too_slow`, `target_taken`, `stopped`, `interrupted` or `failed`.
- `found`, once it is `done`: `{ branch?, empty, files, submodules, submodule_count, placeholders?, renamed_to?, over_ssh? }`. `submodules` names the folders of repositories inside it (up to 100), `placeholders` counts the files Git LFS would have to download, and `renamed_to` is the address the server led to on the same host when the repository has a new name.

**The repository is a stranger's.** Nothing of it runs: hooks, templates and filters are off for the clone, also those the person set up for all repositories. Submodules are not fetched, as the repository chooses their addresses, and Git LFS files stay placeholders. Git only follows `https` and `ssh`, after the person's own `insteadOf` rules too, and no redirect by itself: when the server leads to another address, that is looked at like one somebody typed, and asked only when it is on the same host and port, up to five times. Any other host the server names is in the `message`, for the person to clone from there. In names the repository or its server chose, control characters and those nobody sees are replaced in the answer. A repository that claims more files than `repositories.max_files` is refused before one of them is written. It never asks for a password or about an unknown ssh key, but fails. Git 2.31 or newer is needed, as an older one ignores these settings. It uses the login git has on this computer; one in `url` is taken out, not used and not stored (`login_removed`). When that login can't see a repository at GitHub, GitLab.com, Bitbucket or Codeberg over https, git tries once more over ssh, with the person's own key and only when the server's key is known here. If that works, `found.over_ssh` says so, and `remote.origin.url` is the address for ssh. `repositories.hosts` counts for that try too.

**Which hosts.** `repositories.hosts` names the only hosts a clone may go to; empty, the default, allows every one. `github.com` stands for https on the usual port, `git.example.com:8443` for https on that one, and ssh is only open for an entry such as `ssh://git.example.com`. The address somebody gives is checked at once (`S210`). Before git goes anywhere, so is the one the person's own `insteadOf` rules make of it, and each one a server leads to (`address_refused`). For ssh the name counts as it is written: `~/.ssh/config` can still lead it to another machine. An entry that names no host opens nothing. The list counts for the clone: a later `git fetch` or `git pull` in that folder goes by the person's own git, and so do older files that git gets by itself after a clone with `older_files_later`.

**The folder.** Git fills a folder `.iii-cloning-…` beside `path`, a new one for each attempt, and that gets its name at the very end, when `path` still is free. After a failure, a stop or a crash that folder is deleted, recognised by its number on the disk, not by its name. A git that outlived a killed worker is ended first, recognised by when it started. On Windows none outlives it: there git ends with the worker, and with all it started. What this worker knows of its clones is in `data/shell/clones`; one that ended is forgotten after 30 days. A clone whose note cannot be read after a restart is in no list; nothing of it is deleted, and the worker's log names the note.

**Limits.** Before it starts and once a second while it runs, `worktrees.keep_free_mb` has to stay free. `repositories.max_size_mb`, `stall_secs` and `max_secs` end one that is too large or too slow. A counter or a size that moves counts as progress. That includes the server's own counters while it packs, which can take long; for a server that makes them up, `max_secs` is the limit.

### Cloning with an account

`shell::repository::clone-with-account` clones a private repository of github.com with the login the [`github`](../github) worker has. It takes what `clone` takes, and:

| Field | Meaning |
|-------|---------|
| `account` | `"github"`, the only one so far. |
| `repository_id` | Optional: the number the repository has at GitHub, from the `account` of an earlier clone. When another repository has the name by now, nothing is cloned (`other_repository`). |

`older_files_later` is refused: git would have to ask again later, without the login.

**Git never has the login, and neither does this worker.** The github worker opens a relay for this one clone: a port on 127.0.0.1 through which git can fetch this one repository, and which adds the login on its way to GitHub. What opens the relay is a secret that this worker makes anew each time. It goes to git in its environment, not on the command line, and to the github worker only as a SHA-256, so that no trace of the call can open anything. Before git starts, the relay has to prove that it is the one that was opened for this secret, and git has to say that it would really go there, whatever the person's own `insteadOf` rules are. A proxy in the person's settings or environment gets nothing of it, and no credential helper is asked.

The relay closes as soon as git has fetched, and in every other way a clone can end: a failure, a stop, the end of this worker. Only then are the files written, by a git that knows nothing of a relay. The repository keeps its real address. Nothing about the relay is written to disk; `retry` opens a new one, also after a restart.

The status says with whom it was cloned, `account: { worker, login?, repository_id?, full_name?, address? }`:

- `login` is the name of the account, and `repository_id` the number that stays when the repository gets another name. A new name is in `found.renamed_to`. Another try only takes the repository with the same number.
- `full_name` (`owner/name`) and `address` (`https://github.com/owner/name`) are what GitHub gave with that number, while the status's `url` stays what was asked for. A program that fetches this repository later should go by these and not by the folder's `.git/config`, which anything that works in the folder can change. They are kept for as long as the clone is: until `forget`, or until the first start of this worker 30 days after the clone ended.

When the github worker has no token of its own (its `token` is empty, and gh uses the login of the computer), nothing is cloned (`login_refused`): with this account always means this account. `clone` uses the login git has on this computer.

**Who may call it.** The person, on a screen of iii: the ADE's page or one of the iii apps, by the name the engine knows the connection under and by what it hosts, as `iii-cloud` does: at least one function, and only handlers such a screen has. A call of an agent's, one through an observer and one of any other worker is refused (`S210`), and so is `retry` of such a clone. The rules of `iii-permissions.yaml` deny all of `shell::repository::*` to agents too.

**What it does not do.**

- Both workers have to run on the same computer. If they do not, the relay cannot prove itself and the clone fails before git starts.
- The github worker opens relays for the worker called `ide` in its own namespace alone. In plain iii any program that reaches the engine can take that name while this worker is away. One that takes the name of a screen and copies its handlers as well passes for a screen.
- The proof shows that the relay knows the secret's SHA-256, not the secret.
- Other programs of the same user can read git's environment while it fetches, and with the secret in it fetch the same repository until the relay closes. They can read the cloned folder as well.
- Later fetches and pushes in the cloned folder use the login git has on this computer. Submodules and Git LFS files are not fetched, as with `clone`.

## A new repository (`shell::repository::create`)

`shell::repository::create` makes a folder with a git repository, a `README.md` and a first commit, from nothing but a name. Like the clone functions it is internal. It answers when it is done, which can take a minute when the commit hangs, so call it with a longer timeout than that.

| Field | Meaning |
|-------|---------|
| `name` | Any one line of text. It becomes the title of the README. |
| `parent` | The folder the new one goes into, as an absolute path without `..`. It is made when it is missing. The same places are allowed as for a clone. |
| `key` | Any text. A second call with it gives the same answer instead of a second folder. It is remembered for 30 days (`data/shell/created`), and belongs to one name. When its note is there but cannot be read, the call refuses with `S216` and names the file. |

It answers `{ path, branch, commit?, commit_failure? }`:

- `path`: the new folder. Its name is a plain form of `name`: small letters, digits and dashes, at most 64 of them ("Größe & Büro" is `grosse-buro`), or `project` when nothing is left. When that is taken, `-2`, `-3` … up to `-100` follows.
- `branch`: what `init.defaultBranch` says on this computer, otherwise `main`.
- `commit`: the first commit, or `commit_failure`: `{ reason, message }` when there is none. The rest is there all the same, with the README staged. `message` is for a person. `reason` is `no_identity` (git has no `user.name` and `user.email`; none is made up, and git's settings are not changed), `timed_out` (given up after 30 seconds, as when a key asks for a password) or `refused` (by a hook, by the program that signs, or by git). What they said is not in the answer, as a login or a token can be in it: `git commit` in the new folder shows it.

The repository is the person's own, so their templates, hooks and signing count for that commit. Git gets the environment every command of this worker gets: a signing key in an ssh agent needs `SSH_AUTH_SOCK` in `env.allow`.

Nothing is made when git is missing (`S223`), when less than `worktrees.keep_free_mb` is free (`S227`) or when the folder may not go there. When it breaks off later, the folder this call made is deleted, unless something else is in it by then: a file, another README, a commit, a stash or a remote. Then it stays, and the error says so. A `parent` that was made stays too. A README that is there already is never written over.

At the limit git and its hooks are asked to end, and killed a second later. What has left git's process group, such as a password window, is not ended. On Windows they are killed at once, so a lock of git's can stay.

One call at a time works with a `key`, also when two workers overlap: the next one waits up to 90 seconds (`S216` after that). When a worker was killed after it had noted the folder, the same `key` goes on in it. If that does not work, or something else is in it by then, the folder stays as it is and a new one is made.

## Two surfaces, one contract

`shell::fs::*` and `coder::*` are two views of the same filesystem, served by
this one worker under ONE policy: the same jail (`fs.host_roots`), the same
unjailed opt-in (`fs.allow_unjailed`), the same protected globs
(`code.non_accessible_globs`), the same operator denylist
(`fs.denylist_paths`), and — since 0.10.0 — the same error-code semantics
(equal digits, equal meaning) and the same existence redaction (a denied path
reads exactly like a missing one on both surfaces).

They differ in ergonomics, and each operation has a twin:

| Task | `coder::*` (agent-ergonomic) | `shell::fs::*` (byte-level) |
|---|---|---|
| read | `coder::read-file` — inline text, windowed, batched | `shell::fs::read` — streams bytes via channel |
| create | `coder::create-file` — batched inline text | `shell::fs::write` — inline or streamed, modes |
| edit | `coder::update-file` — line ops + regex, post-apply echoes | `shell::fs::sed` — regex replace across files |
| delete | `coder::delete-file` — batched, per-entry errors | `shell::fs::rm` — single path |
| list | `coder::list-folder` / `coder::tree` — paginated, noise-filtered | `shell::fs::ls` — single directory, paginated |
| move | `coder::move` — batched, cross-root copy+delete | `shell::fs::mv` — single path |
| search | `coder::search` — budgeted, context lines | `shell::fs::grep` — raw matches |
| introspect | `coder::info` — mode, roots, caps, globs | `shell::fs::stat` — one path's metadata |

Conventions (hold these when adding functions to either surface):

- **Batching**: `coder::*` operations are batched with per-entry error
  isolation. `shell::fs::*` point operations are single-path (`write` and
  `sed` are the historical exceptions).
- **Naming**: `coder::*` uses verb-noun kebab (`read-file`); `shell::fs::*`
  uses the unix tool name (`read`, `ls`, `mv`). Follow the surface you are
  extending.
- **Errors**: one `{ code, message }` envelope; C/S codes with equal digits
  mean the same failure class (see [Errors](#errors)). Redaction: never let
  a denied path read differently from a missing one.
- **Discovery**: `coder::info` is the agent-facing contract report.
  `shell::config-status` (reload health), `shell::workspace::*` (console
  working-directory picker and the explorer's chunked byte reads) and
  `shell::turns::*` (per-session change history and its `revert`) are
  operator/console control plane, not functions for agents to call.
- **Sandbox**: `shell::fs::*`/`shell::exec` accept `target: sandbox`;
  `coder::*` is host-only.

## Turn history retention

The IDE reconciles its private turn snapshot repositories at startup, after
`session::on-deleted`, and every five minutes. It removes refs that no retained
turn references, and removes a repository when it has no retained snapshots or
other refs. Session records are removed only when `session::get` confirms the
session is absent. A missing workspace alone does not discard its history.
Unavailable session lookups preserve history and are retried; corrupt local
records defer reconciliation, including records that omit the `turns` field.
Lookup failures are limited to three per pass, and subsequent passes resume
after the last checked session. A failed repository is left for retry while
other repositories are processed. Foreign refs and their symbolic target chains
are preserved, including root refs such as a detached `HEAD` and `ORIG_HEAD`.
An unborn `HEAD` does not prevent orphan repository cleanup.

Pruning a turn or changing its root commits the updated record immediately;
background maintenance releases the obsolete refs without adding Git cleanup
to the session update. The worker logs the number of records, refs and
repositories removed, and reports repository failures separately.

`turns.max_blob_bytes` limits the separate pre-image blob store under `objects/`.
It is not a quota for the Git repositories under `repos/`: valid snapshots remain
available for review and revert. Objects released from a shared repository are
reclaimed by Git's normal garbage collection; an orphan repository is removed
with all of its packs and indexes.

The real-engine regression requires Git 2.45 or newer on `PATH` for its
`for-each-ref --include-root-refs` inventory. It checks this capability before
creating fixtures or starting the engine. This is a test-only requirement;
production reconciliation does not use that option.

To run the startup and session-deletion regression with a real engine and worker:

```sh
cargo build --locked --release --bin ide
III_BIN="$(command -v iii)" III_IDE_BIN="$PWD/target/release/ide" \
  cargo test --locked --test turn_retention -- --ignored --nocapture
```

The test starts an isolated engine and uses temporary repositories and a controlled
session catalog. Set `III_IDE_BIN` to the actual binary path if Cargo's target
directory is overridden.

## Observable functions

The worker hosts five event functions for observers (a sixth,
`shell::background::on-changed`, is [the harness's](#background-jobs-in-the-chat-shellbackground)). Each is private (only this worker
calls it) and its handler returns the event it is called with, so its
observers observe the event. iii delivers each call to the observers that
want it.

| Function | Called when | Args | Event |
|---|---|---|---|
| `shell::on-job-finished` | A background job finishes, is killed, or fails. An observer with a `job_id` added after its job finished receives the retained completion once it is accepted, from a call only that observer receives. | `{ job_id? }` | `{ job_id, argv, status, exit_code, started_at_ms, finished_at_ms, duration_ms }` |
| `shell::on-changed` | A file or directory under the observed directory changes. | `{ path, include_ignored? }` | `{ path, kind, root, dir, ignored }` |
| `shell::on-git-changed` | The repository `args.path` sits in changes state: HEAD, the index, refs, another worktree, or the repository itself appearing or going (a path in no repository is watched for a `.git`). One call per ~200 ms batch. `.git` is what `shell::on-changed` leaves out. | `{ path }` | `{ path, worktree?, git_dir?, common_dir?, changes: ["head" \| "index" \| "refs" \| "worktrees" \| "repository"] }` |
| `shell::repository::on-changed` | A clone moves on (at most twice a second) or its state changes (at once). An observer with an `id` also gets how that clone stands right away. | `{ id? }` | the clone's status, see [Cloning](#cloning-a-repository-shellrepository) |
| `shell::turns::on-changed` | A session's change history (`shell::turns::list`) is stored again: a turn opened or closed, a change recorded. At most one call per session per ~200 ms. | none; filter on `input.session_id` | `{ session_id }` |

An observer of `shell::on-changed` or `shell::on-git-changed` whose `path`
the path policy refuses, or that is not a directory, is rejected with
`INVALID_PATH`; one whose watcher does not start is rejected with
`WATCH_FAILED`.

One observer per consumer pattern:

```ts
// each target receives the Observed envelope; the event is its `output`

// observe one background job, once
iii.observe(
  { function_id: 'shell::on-job-finished', args: { job_id }, capture: ['output'] },
  'builds::on-job-finished',
  { max_fires: 1 },
)

// follow a directory
iii.observe(
  { function_id: 'shell::on-changed', args: { path: '/some/dir' }, capture: ['output'] },
  'indexer::on-file-changed',
)

// follow one session's change history
iii.observe(
  {
    function_id: 'shell::turns::on-changed',
    filters: { 'input.session_id': { $eq: sessionId } },
    capture: ['output'],
  },
  'review::on-turns-changed',
)
```

### Background job completion (`shell::on-job-finished`)

Choose a job ID, observe its completion, then start the job with
`shell::exec_bg` using that same ID. The observer tells you when the job
ends without polling `shell::status`.

`shell::exec_bg` accepts an optional `job_id` on both host and sandbox targets.
It must be a string containing at least one non-whitespace character. Omitting
it or passing `null` generates a `job-<UUID>` ID. A supplied ID is reserved
atomically before the command starts or the sandbox execution request is
sent. If that ID already belongs to a running job or a retained finished job,
the request is rejected without executing the command or changing the
original job.

IDs belong to one worker process. Generate a fresh, globally unique ID for
every execution, even after an older record has been pruned. This field is
not an idempotency key: resubmitting an ID does not resume or return its
original job.

The function's args accept one field:

| Field | Type | Default | Meaning |
|---|---|---|---|
| `job_id` | Optional string | Every job | Receive the named job's completion. Omit it to receive future completions of all background jobs in this worker process. |

An observer with a `job_id` also receives the result if its job has already
completed, including a job that finished before `shell::exec_bg` returned.
Once iii accepts the observer, the worker calls the function again with the
retained event and `{ "for_observer": "<observer id>" }` as the call's
metadata, and the function's match hook gives that call to that observer
alone. iii delivers it as it delivers a live completion: as the `Observed`
envelope with the fields the observer's `capture` asks for, through its
filters and firing. Each observer of a job receives its completion once
each time iii adds it, from the live call or from the replay. An observer
without a `job_id` receives future completions only; it does not replay
existing records.

iii removes an observer from this worker when the observing worker's
connection drops, and adds it again when that worker comes back (it
reattaches, or observes again under the same observer id). An observer
added again after its job finished receives the retained completion from a
replay: for the first time when the job ended while its worker was away,
and a second time when it received the completion before the connection
dropped. An observer with `max_fires: 1` ends with its first delivery, so it
receives the completion once.

For a harness agent, generate a new ID, such as `job-` followed by a UUID.
Call `harness::observe` with that ID and wait for it to return before starting
the job. Save its returned `observer_id` for cleanup if execution cannot
start. Omitting `target` notifies the calling session; sibling workers observe
with their own function as the target, as above:

```json
{
  "function_id": "shell::on-job-finished",
  "args": { "job_id": "<new-unique-job-id>" },
  "once": true,
  "lifecycle": { "expires_in_ms": 3600000 }
}
```

Then call `shell::exec_bg` with the same ID and await its response:

```json
{
  "job_id": "<new-unique-job-id>",
  "command": "pnpm",
  "args": ["build"],
  "cwd": "/path/to/project"
}
```

If `shell::exec_bg` fails before starting a job, the function is never called
for that attempted job. Remove the observer by calling `harness::unobserve`
with the saved observer ID:

```json
{ "id": "<returned-observer-id>" }
```

Set `expires_in_ms` to how long the job should take (one hour in this example):
a one-shot observer without it expires after ten minutes. An expiry notification
reports that the observer ended; it is not a job completion event, and the job may
still be running. Observe again to keep waiting: a job that ended in the gap is
replayed while its record remains in memory.

The job can also start first: call `shell::exec_bg` without `job_id`:

```json
{ "command": "pnpm", "args": ["build"], "cwd": "/path/to/project" }
```

Then call `harness::observe` with the generated `job_id` from the response. A
job that already completed is replayed while its record remains in memory:

```json
{
  "function_id": "shell::on-job-finished",
  "args": { "job_id": "<returned-job-id>" },
  "once": true,
  "lifecycle": { "expires_in_ms": 3600000 }
}
```

The completion event contains:

| Field | Type | Meaning |
|---|---|---|
| `job_id` | String | The ID returned by `shell::exec_bg`. |
| `argv` | Array of strings | The command and arguments as spawned. |
| `status` | String | `finished`, `killed`, or `failed`; never `running`. |
| `exit_code` | Integer or `null` | The process exit code, when available. |
| `started_at_ms` | Non-negative integer | Job start time in milliseconds since the Unix epoch. |
| `finished_at_ms` | Non-negative integer | Completion time in milliseconds since the Unix epoch. |
| `duration_ms` | Non-negative integer | Elapsed milliseconds, clamped to zero if the clock moved backwards. |
| `stopped_by` | String, optional | Who ended a `killed` job: `user` (the person, from the Chat or by stopping the session), `agent` (`shell::kill`) or `timeout`. Absent when nobody asked for it. |
| `note` | String, optional | Only when the person stopped it: that it did not fail, and not to start it again unless they ask. `shell::status` carries both fields too. |

The event excludes stdout and stderr. Read captured output with
`shell::status` using `{ "job_id": "<returned-job-id>" }`.

Replay and output retrieval depend on the job record remaining in this
worker's memory. Finished records are pruned after `job_retention_secs`
(default `3600`, one hour after completion), and a worker restart loses them.
Observe and retrieve output within that window; a pruned record cannot be
replayed and `shell::status` returns `S211`. Delivery is best effort, without
retries or a durable event history.

### Background jobs in the Chat (`shell::background::*`)

The harness shows the person what a conversation's agents left running
(`iii::background::*`, tech-specs/2026-12-chat-harnesses H26). It asks this
worker, which knows the jobs and their output, by the sessions it stamped on
each `shell::exec_bg`. A `session_id` in the payload counts here only when the
call's metadata names the same session (`__harness_session`, which the harness has
stamped since 1.13.0). Without it the job is not listed, read, stopped or told of
here; it still ends with that session (`shell::kill-session-jobs`), so an older
harness loses nothing. A caller can only say that of the job it starts, never end
another's. The mark is no credential.
An agent can't write it in a call or an observer of its own, nor through `fp` or a
`code-runner` guest, but whatever has its own connection to the engine can: any
worker, a `sandbox-code-runner` guest, a script a command starts.

All four are internal and refused to agents whatever a policy says: `shell::list`
leaves argv out because a command line can hold a secret, and these carry it.

| Function | Answers |
|---|---|
| `shell::background::list { session_ids }` | `{ jobs, now_ms }`: every job of those sessions still kept, running or not. |
| `shell::background::read { session_ids, id, after?, limit? }` | `{ id, state, exit_code?, stopped_by?, rev, from, next, text, more, truncated }`: stdout and stderr as they came, from the byte offset `after` (default: the newest 64 KiB). The last 256 KiB are kept. With `after`, `truncated` says that some of what was asked for is gone; without it, that there is output before `from`, which another read may still have. A sandbox job's output comes when it ends, all of its stdout and then its stderr. |
| `shell::background::stop { session_ids, id }` | `{ id, state: "stopping", via }` at once. `SIGTERM` goes to the job's process group, and `SIGKILL` once nothing runs in it or 3 s later. `via` is `pending` for a stop already on its way, for a sandbox job, which gets no signal (it stays `stopping`, and runs on in its microVM until it ends, its `timeout_ms` or `sandbox::stop`), and for a job whose command ended and left only a process outside its group: no signal reaches that one, and the job ends as `exited`. |
| `shell::background::on-changed` | Observed only: a job, with `change` (`added`, `output`, `state`) and `now_ms`, at most 4 times a second while it only writes. |

A job is `{ id, session_id, tool_call_id?, command, description?, state,
exit_code?, stopped_by?, started_at_ms, ended_at_ms?, stop_requested_at_ms?,
last_line?, bytes, rev }`. `state` is `running`, `stopping`, `exited` (with
`exit_code`, 128 + the signal for one a signal ended) or `stopped` (with
`stopped_by`). `rev` goes up with every change. `description` is what the
caller of `shell::exec_bg` said the job is, for the person ("Dev server"). A
job another session owns is `S211`, as one that never was. Jobs live in this
worker's memory: the harness marks as lost those a restart took.

For the agent a job is its command. When the command ends, the job does, at most
10 s later if something it started still holds the output: `shell::status` says
so, `shell::on-job-finished` is called, its slot is free and the host cap is over.
For the person it is what runs. While anything runs in the job's process group
(`npm run dev &`, with its output here or in a file), the job here is `running`,
its output goes on, and Stop, `shell::kill` and the stop of the conversation end
it. If the person did, `shell::status` tells the agent. A worker that stops leaves
it running, and no longer knows it. How many jobs may leave something running has
no limit.

### Live change feed (`shell::on-changed`)

`shell::on-changed` is backed by a system-level directory watch (FSEvents on
macOS, inotify on Linux, via the `notify` crate). An observer names the
directory in its args:

```ts
iii.observe(
  { function_id: 'shell::on-changed', args: { path: '/some/dir' }, capture: ['output'] },
  'my-worker::on-changed',
)
```

Paths the root ignores — git-ignored inside a repository; `data/`,
`config/`, `.iii/`, `node_modules/` and the root `.gitignore` outside one —
are **not delivered** unless the observer also sets `include_ignored: true`.
A watch on a project root would otherwise fire on the engine's own
`data/observability` and `data/session-manager` writes, i.e. on the
observer's own transcript. The workspace UI opts in to count them.

The worker calls the function once per change, and iii delivers the call to
the observers of the watch that saw it. The engine hands each target its
observer's `metadata`; the harness matches a notification to its `__binding` that
way.

Observers of one directory (and `include_ignored` setting) share one
watch: the first starts it, and the watch stops when its last observer is
removed (the console disposes a closed tab's observer). The watch puts one
OS watch on each directory, `.git` and symlinks left out, and gitignored
trees too unless the observer sets `include_ignored: true`. It takes at most
32768 directories (a sixteenth of the host's `fs.inotify.max_user_watches`
when that is less), breadth-first from the root: on a bigger tree, changes
deeper down go unreported and the worker logs a warning once; the observer
is never refused for it. On macOS one recursive FSEvents watch covers the
whole tree instead. `args.path` goes through the same path policy as every
`coder::*` call — jail containment (`fs.host_roots`), the operator denylist,
canonicalization — and must be a directory: watching a tree is a read of
every filename under it, so a path you can't read is a path you can't watch.

The payload is lean — `{ path, kind, root, dir, ignored }` with `kind` ∈
`created | modified | deleted`, `path` relative to the watched `root`,
`dir` true when the path is a directory (an observer that opens files must
skip those; deleted paths can't be probed and report false), and `ignored`
true when git ignores the path (always false outside a repository). An
observer that wants content asks `coder::read-file`; one that wants the
diff asks git.

Semantics:

- **Catches every writer** — an agent calling `coder::*`, a
  `shell::exec` command's side effects, or an editor outside the engine
  entirely. Nothing is coupled to the harness and no other worker is
  involved.
- **Coalesced**: raw OS events storm, so each watcher batches per path
  in a 200 ms window; kinds merge toward the visible outcome (a create
  plus the write that fills it is `created`, a deletion supersedes what
  came before, a create-after-delete is `created`). `.git` internals
  are filtered — the visible outcome arrives as worktree events of its
  own.
- **Best-effort fan-out**: the worker calls the function without waiting
  for a reply; a slow or absent observer never delays anything.

The console explorer page observes this on its browsed root: the tree and
git panels refresh live, a clean active buffer follows the disk (a dirty
one keeps the user's edits), and the last written file follows the
writer into view as a diff — git baseline in a repo, empty baseline for
created files, the page's last-seen content otherwise. Hidden segments,
noise directories (`target`, `node_modules`, `dist`, `build`, …) at any
depth, and build/temp artifact extensions never steal the view.

## Hot-reload

When the `configuration` worker pushes an updated config, the shell worker swaps in the new security policy and fs backend atomically. A few things to know:

- Each call executes against one consistent runtime snapshot; there is no mid-call config change.
- Already-running background jobs are **not** retroactively re-checked when the policy tightens — they continue under the policy that was active when they were spawned.
- A reload that widens the jail (for example, clearing `host_roots`) succeeds but is logged as a privilege change.
- If the incoming config is invalid or unsafe, the worker keeps the last-good runtime and logs an error. The rejection is also surfaced through `shell::config-status` (a `rejected` outcome with a non-zero `rejected_reloads` count), so the divergence between the central store and the policy shell is actually enforcing is detectable instead of silent. Rejections are kept last-good and not retried (re-fetching returns the same bad value), so they will not retry-storm.
- At boot the reconcile against the configuration worker is **fail-closed**: the worker refuses to start (and exposes no functions) if it cannot confirm the authoritative config, so it never serves a possibly stale security policy.

## Errors

Returned error bodies carry a stable `code` field. Denylist rejections come back as a plain message (`command matches denylist: <pattern>`) rather than an S-code.

| Code | Meaning |
|---|---|
| `S200` | In-VM execution failure on a sandbox target. |
| `S210` | Invalid request: non-absolute path, empty command or pattern, bad octal mode, malformed payload, `sandbox.enabled: false` on a sandbox-targeted call, a `cwd` that is not a directory, an `env` key in the dangerous-key denylist, `cwd`/`env`/`stdin` supplied on a sandbox target (host-only), an inline string `content` on a sandbox-targeted `shell::fs::write`, or both single `path`/`content` and `files` on `shell::fs::write`. |
| `S211` | Path not found, permission denied, matched the protected globs, or under `fs.denylist_paths` — ONE code and wording for all four (redaction: a denied path reads exactly like a missing one). Includes a `cwd` that does not exist. |
| `S212` | Wrong file type for the operation (for example, a file where a directory was expected). |
| `S213` | Path already exists. |
| `S214` | Directory not empty (non-recursive `rm`). |
| `S215` | Path (or a per-call `cwd`) escapes the `fs.host_roots` jail — exclusively a confinement escape; denylist and permission-denied fold into `S211`. |
| `S216` | Generic shell-internal failure: host spawn error, channel error, or a bad engine response. |
| `S217` | Invalid regex passed to `grep`/`sed`. |
| `S218` | `fs.max_read_bytes` / `fs.max_write_bytes` cap exceeded. |
| `S220` | Path (or a per-call `cwd`) is inside an allowed root but outside the session's `fs_scope.root` and grants (`workspace` boundary), or an agent's write reaches [what only a person changes](#harness-session-scope-fs_scope). |
| `S222` | A scoped host exec under `fs.exec_confinement: landlock` could not be confined (no Landlock: kernel, seccomp, non-Linux); it did not run. Set `fs.exec_confinement: off` to run unconfined. |
| `S223` | `shell::worktree::*` cannot work on this folder: no git repository, no commit yet, a submodule, or a git that is missing or older than 2.36. `shell::repository::create`: git is missing, or older than 2.28. |
| `S224` | `shell::worktree::remove` would lose something; the message says what. Nothing was changed. |
| `S225` | A `shell::worktree::create` was stopped with `shell::worktree::setup::cancel`; nothing it made is left. |
| `S226` | A `shell::worktree::create` failed or was stopped, and its folder is still there: it could not be removed, or git could not be asked about it. The message names it. |
| `S227` | `shell::worktree::create`, `shell::repository::clone` or `shell::repository::create` would leave less free on the disk than `worktrees.keep_free_mb`. Nothing of it is left. |
| `S228` | `shell::repository::clone`: the folder is a clone of this very repository already. |
| `S300` | Sandbox VM boot failed (needs a virtualization host: Apple Silicon or `/dev/kvm`). |

Sandbox-forwarded `fs::*`/`exec` errors can also surface engine codes verbatim instead of collapsing to `S216`: `S001`–`S004` (sandbox lifecycle), `S100`–`S102` (image/VM/resource), `S300`, `S400`, and the sandbox router's `S301` (adapter not connected; retryable), `S302` (adapter on another contract major), `S303` (no adapter bound) and `S304` (adapter lacks the operation). Branch on the specific code where relevant; only an unrecognized engine code falls back to `S216`.

## Upgrading to 0.10.0

- **BREAKING: three `coder::*` error codes renumbered** to align with the
  `S2xx` scheme (equal digits now mean the same failure class on both
  surfaces): already-exists `C217` → `C213`; too-large `C213` → `C218`;
  outside-session `C218` → `C220`. Consumers branching on the old numbers
  must update; the approval-gate's jail-scope allowlist ships the matching
  change in the same release wave.
- **BREAKING: `shell::fs::*` existence redaction.** Permission-denied,
  protected-glob (`code.non_accessible_globs`), and `fs.denylist_paths`
  rejections now return `S211` with the same "not found or not accessible"
  wording as a missing path, instead of `S215`. `S215` is now exclusively a
  jail-confinement escape. Callers must not distinguish "missing" from
  "denied" — that distinction was an existence-probing side channel.
- **`coder::*` is permissive when unjailed.** With the explicit opt-in
  (`fs.allow_unjailed: true`, empty `fs.host_roots`) the coder surface now
  follows the same deny-only policy as `shell::fs::*`: absolute paths
  anywhere on the host, the cwd + `/tmp` fallback roots demoted to
  relative-path anchors, and the harness-selected working directory trusted
  as the anchor. `fs.denylist_paths` now applies to `coder::*` in every
  mode. Jailed deployments (explicit `fs.host_roots`) are unchanged.
  `coder::info` reports the effective `mode`.

## Upgrading to 0.8.0

- **BREAKING: `allowlist` removed.** The command allowlist is gone — the
  shell is deny-only now (see [Configure](#configure)); allow/ask policy
  lives entirely in the approval-gate. Any stored config still carrying the
  key, including the inert `allowlist: []` written by older seeds, fails
  closed at boot with a migration hint. Rewrite the stored value to drop it:

  ```ts
  import { registerWorker } from 'iii-sdk'
  const iii = registerWorker(process.env.III_URL ?? 'ws://127.0.0.1:49134')
  const { value } = await iii.call({ function_id: 'configuration::get', payload: { id: 'shell' } })
  delete value.allowlist
  await iii.call({ function_id: 'configuration::set', payload: { id: 'shell', value } })
  ```

  If you seed from a `--config` file instead, just delete the `allowlist: []` line.

- **BREAKING (fresh installs only): the fs jail is unjailed by default.** The
  shipped `config.yaml` now sets `fs.allow_unjailed: true` with empty
  `fs.host_roots` — `shell::fs::*` and `shell::exec`'s per-call `cwd` operate
  against the real filesystem by default (see
  [Zero-config default](#zero-config-default)). This only affects a
  genuinely fresh install or a config that gets nulled — an existing
  deployment with an explicit `fs.host_roots` already in its stored config is
  unaffected; the stored value always wins over the seed. To keep the old
  jailed-to-`/tmp` behavior, set it explicitly:

  ```yaml
  fs:
    host_roots: [/tmp]
  ```

- **The per-call `env` override is deny-only.** `env.allow` no longer gates
  which keys `shell::exec`/`exec_bg`'s per-call `env` may set — only the
  hardcoded dangerous-key list does (see [Per-call `cwd`, `env`, and
  `stdin`](#per-call-cwd-env-and-stdin-host-target)). This is a pure
  widening: nothing that worked before now fails, and no stored config needs
  a rewrite. `env.allow` keeps its other job (forwarding when `env.inherit`
  is false) unchanged.

## Upgrading to 0.7.0

- **BREAKING: env config keys renamed and nested.** The top-level `inherit_env`
  and `allowed_env` keys are replaced by one `env` block — no legacy aliases:

  ```yaml
  # 0.6.x                                # 0.7.0
  inherit_env: true                      env:
  allowed_env: [PATH, HOME, LANG]          inherit: true
                                           allow: [PATH, HOME, LANG]
  ```

  The old keys are **rejected at parse** with a migration hint ("config keys
  removed in 0.7.0: `inherit_env` -> `env.inherit` ..."), because serde would
  otherwise ignore them silently and boot with env forwarding OFF. A stored
  configuration value still carrying the old keys makes the worker fail closed
  at boot; rewrite it via `configuration::set` (id `shell`) with the nested
  shape. **Sequencing matters**: update the binary FIRST, then the stored
  value — writing the new shape while 0.6.x is still running makes the old
  worker hot-reload it, ignore the unknown `env` block, and silently stop
  forwarding env until restart. A **half-migration** (nesting the OLD key
  names under the new block, e.g. `env: { inherit_env: true }`) is also
  rejected — `env` denies unknown fields — rather than silently falling back
  to the wider default `allow` list.
  A `--config` seed file carrying any of these removed keys now **aborts
  boot** rather than warning and falling back to the permissive built-in
  seed; only a genuinely missing seed file falls through gracefully.
- **BREAKING: `fs.host_root` (single-root alias) removed.** The 0.6.x
  one-entry alias for the jail root is **rejected at parse** with a migration
  hint ("config key removed in 0.7.0: `fs.host_root` -> `fs.host_roots`
  (one-entry list)"). Replace it with the list form:

  ```yaml
  # 0.6.x                                # 0.7.0
  fs:                                    fs:
    host_root: /srv/app                    host_roots: [/srv/app]
  ```

  Same fail-closed rationale as the env keys: serde would otherwise ignore
  the stale key and the worker would see no jail configured at all.
- **BREAKING: `code.base_path`/`code.base_paths` removed from the schema and
  REJECTED at parse.** They were inert even before removal — the code
  resolver has taken its roots from `fs.host_roots` since the coder merge —
  but this is a hard migration: "never had an effect" is not an exception. A
  stored value still carrying either fails closed with a hint naming both
  keys, same as every other removed key. Set the jail once via
  `fs.host_roots`.
- **The one-shot coder→shell config migration is removed.** 0.7.0 no longer
  folds a legacy standalone-`coder` configuration entry into the `shell`
  value at boot, and the hidden `migrated_from_coder` marker field is
  REJECTED at parse rather than silently tolerated. Boot also no longer
  probes `configuration::get` for the `coder` entry, so the
  "configuration 'coder' not found" WARN retries at startup are gone.
  **Two distinct upgrade scenarios**:
  - An install that ALREADY has a `shell` entry (it went through the fold
    under 0.6.x, so the entry carries `migrated_from_coder: true`) now fails
    closed at 0.7.0 boot with a migration hint, instead of silently parsing
    past the marker.
  - An install with ONLY a standalone `coder` entry and NO `shell` entry at
    all has nothing to reject — it still boots 0.7.0 with the generic
    permissive `/tmp` dev seed for `shell`, silently, because there is no
    stored `shell` value to fail closed on. The old `coder` roots and
    protected globs are NOT carried over. Boot 0.6.x once first (it performs
    the migration and writes the `shell` entry) before upgrading to 0.7.0 to
    avoid this.
- **`--version` added**, and `--url`/`III_URL` and `RUST_LOG` are now
  documented (see [Running](#running)).
- **Unreachable-engine boot is loud**: one ERROR naming the host/port and the
  fix hint, instead of only the SDK's silent retry WARNs. The probe runs
  detached so it never delays boot.
- **Every config field now carries a schema description**, so the console
  configuration UI documents each knob inline.
- **Command-shaped denylist patterns tolerate a wrapper prefix**
  (`sudo`/`doas`/`nohup`/`env`/`timeout [duration]`, optionally
  path-qualified): `sudo shutdown -h now` trips the tripwire again.

## Upgrading to 0.4.0

0.4.0 is a breaking release. Migrating from 0.3.x:

- **`shell::fs::chmod` response field renamed** `updated` → `entries_changed`; read `entries_changed`. Inbound legacy `{ updated }` from an older engine still deserializes (serde alias), but new consumers should read `entries_changed`.
- **`mkdir`/`rm`/`mv` gained structured fields** (`path`/`already_existed`, `path`/`was_present`, `src`/`dst`/`overwrote`) alongside the original boolean. Additive: existing readers of `created`/`removed`/`moved` keep working.
- **Configuration moved to the central `configuration` worker** (database-style) with hot-reload. `--config` is now a first-boot seed only; the live value from the configuration worker wins once an entry exists. `--manifest` was removed (the interface is collected live).
- **New read-only `shell::config-status`** reports the last hot-reload outcome. Operator/automation only; it is denied to agents.
- **Error envelope: the S-code is now the top-level wire `code`.** Every S-coded failure returns `{ "code": "S211", "message": "no such job: ..." }` with the S-code as the top-level `code`. Previously the code was buried — handlers returned the `{code,message}` JSON stringified into `message` under the generic `invocation_failed` code. Consumers that branched on `code == "invocation_failed"` or parsed the embedded JSON out of the message must update to read `error.code` directly.
- **Host background jobs are unbounded by default.** A host-targeted `shell::exec_bg` job runs until it exits or `shell::kill` terminates it — long installs, builds, dev-servers, and tails are not killed. To force-kill a runaway host bg job, set a positive `max_bg_timeout_ms` (new operator config field, default `0` = unbounded; separate from `max_timeout_ms`, which bounds foreground `shell::exec`); a job that exceeds it is killed and its status becomes `killed`. Sandbox jobs still honor `timeout_ms`.
- **Per-call `env` denylist broadened.** The always-rejected key set now includes `HOME` and loader/lookup-path keys (`LD_*`, `DYLD_*`, `GCONV_PATH`, …) **and** interpreter/shell startup-file keys (`BASH_ENV`, `ENV`, `PYTHONSTARTUP`, `PERL5OPT`, `RUBYOPT`, `NODE_OPTIONS`). These are rejected even if listed in `allowed_env`. `LD_*`/`DYLD_*` are matched by family prefix, so a loader variable not in the explicit list is still rejected. Note that `HOME` is in the default `allowed_env` for the worker's own forwarded env but is **not** settable per-call.
- **Sandbox-forwarded fs/exec errors can now surface engine S-codes** that 0.3.7 collapsed to `S216` — e.g. `S001`–`S004` (lifecycle), `S100`–`S102` (image/VM), `S300`, and `S400`. Branch on the specific code where relevant.

## Troubleshooting

- **`fs.host_roots is empty ... refusing to start unjailed`**: set `fs.host_roots` to at least one directory, or set `fs.allow_unjailed: true`.
- **`S215 path escapes the fs jail roots` on a path inside the jail**: a symlink in the path resolves outside the jail. Resolve it yourself, or move the target inside a jail root.
- **`S300` on a sandbox target**: the host cannot boot microVMs. Sandbox execution requires Apple Silicon or `/dev/kvm`.
- **Worker never connects**: the engine is not running or not bound on the configured `--url`. Start the engine first; the default WebSocket port is 49134.
- **`config keys removed in 0.7.0: ...` at boot or on reload**: the seed file or the stored configuration value still uses the 0.6.x `inherit_env`/`allowed_env` keys (nest them under `env:` as `inherit`/`allow`) or the single-root `fs.host_root` alias (use `fs.host_roots: [<path>]`) — see [Upgrading to 0.7.0](#upgrading-to-070).
- **`` `allowlist` (removed in 0.8.0, no replacement) `` at boot or on reload**: the seed file or the stored configuration value still carries the removed `allowlist` key (even an empty `allowlist: []` trips this) — see [Upgrading to 0.8.0](#upgrading-to-080) for the fix.
- **A relative path (including `~`) passed to `shell::fs::*`/`cwd` behaves unexpectedly**: paths are never shell-expanded. `~` is not resolved to your home directory — when jailed, a relative path (including one starting with `~`) resolves against the primary `fs.host_roots` entry, so `~/foo` is interpreted as a path literally named `~` under that root, not your home directory; when unjailed, only absolute paths are accepted at all, so a relative path (including `~/foo`) is rejected outright. Pass an absolute, already-expanded path instead.

For the threat model, streaming wire shapes, and contributor build steps, see [ARCHITECTURE.md](ARCHITECTURE.md).

## License

Apache 2.0 — see [LICENSE](https://github.com/iii-hq/workers/blob/main/LICENSE).
