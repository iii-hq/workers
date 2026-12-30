# Changelog

## Unreleased

### Added

- **Codex starts on its account** (harness-hub W8). `tmux::windows::create`
  and `tmux::sessions::create` take `codex {account?, over_project?}`: Codex
  on the account asked for, else on the one the project of the window's
  folder is pinned to for Codex (`harness::accounts::resolve` with
  `harness: "codex"`), else on the default account as it is now. The worker
  that holds the Codex accounts names the folder
  (`provider::openai-codex::accounts::home`), and the window runs
  `env CODEX_HOME=<folder> codex` (`runs`); the built-in account runs plain
  `codex`, or `env -u CODEX_HOME codex` when tmux's environment sets the
  variable. The pane is marked `@iii_codex_account` and `@iii_folder`. A
  chosen account whose folder can't be named opens nothing, in words (the
  `accounts_unavailable` object, `retry: true`, when the owner doesn't
  answer, for the default account too); with no worker naming the default's
  folder it is plain `codex`, as typed in a shell, marked as the built-in
  account (`default`). Windows run the `codex` the worker found, by its
  path. An owner that doesn't answer `describe` either opens nothing
  (`retry: true`). Without `codex` installed the create says so.

- **A window opens on its project's account.** `tmux::windows::create` and
  `tmux::sessions::create` with `claude` and no account chosen (`account` absent or `global`)
  ask the harness (`harness::accounts::resolve`) which account the project of the window's
  folder is pinned to, and pin the window there. A harness without that function, or none,
  leaves it as before: the global account. One that is there and doesn't answer in 2 seconds,
  then in 5 more, fails the create with `{code: "accounts_unavailable", message, retry: true}`,
  and no window is made. An account the worker doesn't have is the global one. A folder no
  project has is asked for once more by its real path (a link into a project). A pin that
  changes later moves no open window. `over_project: true` beside `account: global` takes the
  global account, whatever the project says. Without a `cwd`, the window starts in the
  session's folder as it was read for the question (tmux 3.2 on), not as it may be by then.
- `over_project: false` beside `account: global` on `tmux::panes::account` gives an open pane
  back to its folder's project. Without it, `global` follows the global account as before. A
  pane started again in another folder while the harness was asked changes nothing:
  `{code: "folder_changed", message, retry: true}`.
- The feed's `claude` object of a pinned pane says who pinned it: `pinned_by` (`window` or
  `project`) and `project_id`, and so does `tmux::panes::account`'s answer. `follow` stays
  `pinned`. tmux keeps both, and the folder the
  pane was opened for (or was started again in, by `tmux::panes::respawn` with a `cwd`), as
  `@iii_account_from` and `@iii_folder`. tmux before 3.0 keeps those per window: there a
  respawn changes the folder only of a pane alone in its window.
- `sign_in_refused` on an account whose sign-in Anthropic refused to renew. A new sign-in
  clears it; it is kept in memory, so a restarted worker says it again once the renewal is
  refused again.
- `tmux::accounts::login_code` takes the code as `secret_code`, which iii masks in its traces,
  or as `code`, as before: one of them, else `invalid_code`.
- `tmux::accounts::remove` with `only_if_signed_out: true` never removes an account that holds
  a sign-in, or may: `signed_in`, `signing_in` or `unreadable`, as one JSON object. A sign-in
  under way on `~/.claude` may be for any account, and one stored in a way this version doesn't
  know counts as one.
- An entry of `logins` that is `done` has `landed_on`, the account that has the sign-in. One
  that `failed` though someone signed in, as the worker can't tell on which account (a switch
  left half-way holds `~/.claude`, the account changed meanwhile, or the sign-in can't be read
  again after it was seen), has `unreadable: true`.

### Changed

- A pinned pane whose Claude Code ended still has its `account` in the feed; it was null.
- The worker's sentences for people say "default account" where they said "global account", as
  the apps do, and "built-in account" for `default`. Fields, ids and logs stay, and so does the
  `move_error` of a pinned pane that went along with a switch, whose words the apps look for.

### Fixed

- **A Claude account's reset time holds still.** Claude names the same reset a
  moment earlier or later in each answer. So the shown time jumped between, say,
  17:00 and 16:59, and a limit card somebody put away came back. A reset named
  within two seconds of a whole minute is now that minute.

## 0.5.0

### Fixed

- **A command left in the background no longer holds a switch.** A session outside tmux on
  the new account's folder (a Chat conversation, `claude --bg` by hand, Claude Code in a
  terminal) whose turn ended with only a background command or a monitor running kept the
  switch waiting for ever: `claude agents` lists it as `busy`, as it does one at work. The
  worker now reads the word Claude Code itself recorded for the session
  (`sessions/<pid>.json`), `shell` for this one, and a switch waits only for a turn, a
  sub-agent, or a permission or a dialog. A `busy` session with no record, one that can't be
  read, or another word in it still counts as at work. So does a `shell` one whose job
  (`jobs/<id>/state.json`) lists a running sub-agent, or that cannot tell (the file missing,
  unreadable, or with no `inFlight.kinds`): only a job that lists no sub-agent lets it move. A tmux window on that folder with
  such a command waits as before: moving it would end the command.

### Added

- **Claude Code and Codex outside tmux are `terminal.agent` activities.** Found
  by process in the slow loop (`where: "outside"`, `observed`, `inspect` and
  `stop`), left out when under a pane or started by iii; Claude Code's state
  comes from its `sessions/<pid>.json`, the project from the folder. A Claude
  Code background session also has `open`, which answers with the argv of
  `claude::terminal::describe`. The `cwd` and `where` attributes are declared by
  the kind.

### Fixed

- **An idle terminal agent is still running.** At its prompt between two turns
  it is `running` with reason `idle`, not `completed`: it stays in the
  control plane's tree and takes the next message (a message to it was dropped
  as sent to finished work).
- **Each wait is its own "needs you" item.** Its id is
  `tmux:waiting:<agent>:<opened>`; a Claude Code that asks for permission again
  after idling opens a new item (the control plane never reopens one that
  closed). `respond` still reads the old `tmux:waiting:<agent>` ids.

### Added

- **Terminal agents are controlled through tmux.** A `terminal.agent` activity is
  `managed` and declares `inspect`, `open`, `message` and `stop`. The
  `action_required` item it raises offers Approve, Deny, Answer and Open pane;
  `respond` types the option number, `y`/`n` or the text plus Enter into that
  pane, chosen from what the screen shows. `message` types text and Enter.
  `stop` sends the agent's interrupt and closes the pane if the agent keeps
  running.

### Removed

- The `adoptable: false` mark and the `observed` management of terminal agents:
  they are no longer only watched.

### Changed

- A `terminal.agent` activity is named `<label> · <pane title>` (local only), or
  `<label> · <session:window.pane>` when the pane has no title of its own.

### Added

- **Agents in panes are activities of the control plane.** The worker registers the
  `tmux` activity provider (`tmux::activities::snapshot`, `on-changed`, `inspect`):
  each Claude Code, Codex or opencode in a pane is a `terminal.agent` activity,
  `observed` and not adoptable, with the agent's process as its identity, the
  harness project whose folders hold the pane's directory, and `started_from:
  terminal`. While one waits for you there is an `action_required` item with the
  action "Open pane", which opens this page on that pane.
- **`activity_poll_interval_ms`** (default 5000): how often agents are looked at while
  the control plane observes the provider, with no tmux page open.
- **The page takes `context: { pane }`** and selects that pane.

## 0.4.0

### Added

- **An account's token for the Chat.** `tmux::accounts::credential` `{ account }` answers
  `{ account, access_token, expires_at_ms, email?, plan? }` for `provider-claude-code`, from
  where the account's sign-in lives now: `~/.claude` for the global account, its folder for
  any other, the login Keychain on macOS. It is registered internal (listed only with
  `include_internal: true`), denied to agents in both permission files, and the only
  function that returns a token. `account` is a concrete id, never `global`; while
  `~/.claude` holds a sign-in by hand to another account the worker has not taken in yet,
  the global account answers `busy`. Errors are one JSON object `{code, message}`:
  `unknown_account`, `not_signed_in`, `token_expired`, `busy` (anything held for more than
  10 seconds) or `failed` (a 400, 401 or 403 without an OAuth error in it among them).
- **Spend outside the Chat.** `tmux::usage::claude_outside` `{ account, since_ms }` counts
  the tokens Claude Code spent on an account outside the Chat (tmux windows and any other
  Claude Code on the computer) by model, from Claude Code's own transcripts: a session the
  worker saw in a pane counts for that pane's account at each reply's time, any other for
  the account global then (`attributed` counts those), each reply once by its message id
  (else its request id). Read only when asked, and only what Claude Code added since the
  last read (how far each transcript was read and the replies summed by session, model and
  minute are kept; a line over 1 MiB is parsed without being held, one over 256 MiB
  skipped), and kept five minutes. Devices may call it; agents are denied. The sessions
  seen in panes are kept in `claude-sessions.json` in the accounts folder; an unreadable
  one is moved aside (`.corrupt-<ms>`) before a new one is written.
- **Who was global when.** `accounts.json` and `tmux::accounts::list` keep
  `global_history` as `{account, at_ms}`: the account global before the oldest change kept
  (at `at_ms` 0), then the last 49 changes of the global account.
- `III_CLAUDE_OAUTH_URL` points the token renewal at a loopback endpoint, for tests.

### Changed

- **The worker renews a token, for the Chat alone.** It never refreshed one before. Now
  `tmux::accounts::credential` renews a token that expires within five minutes, as Claude
  Code 2.1.332 does, and only then: under the swap gate and `swap.lock` (it decides between
  `~/.claude` and the account's folder only once it holds them, so no switch moves the
  sign-in meanwhile), then Claude Code's three locks in that store (`.oauth_refresh.lock`,
  the legacy `realpath(dir).lock`, `.storage-write.lock`); it reads the sign-in again (a
  Claude Code may have renewed it first, and is then taken as it is), makes sure the store
  takes a write (no refresh token is sent when its answer could not be kept), asks
  `platform.claude.com`'s token endpoint, and writes the new tokens back into the same
  store, atomically and every other key kept, before it lets go. One renewal per account at
  a time. A renewal whose write fails is never dropped: it is kept in memory, answered while
  it works, and written again later. When the token still works, the caller waits 10
  seconds at most and gets it while the renewal goes on. As in Claude Code, a refresh token
  Anthropic refused is never sent again, a token without an expiry or a sign-in that is not
  a Claude.ai one is never renewed, and after any other failure the renewal is held back a
  minute. Another sign-in found in the store after the renewal is answered only when it is
  the same account's. On macOS the write goes to the Keychain, which needs the worker in the
  person's GUI session, as a switch does. Usage readings still never renew, log or return a
  token.

### Fixed

- **A switch of the global account waits for the Chat's sessions on the new account's
  folder.** A switch only looked at tmux panes on that folder, so it moved the sign-in from
  under Claude Code background sessions working there (the Chat's conversations pinned to
  that account, run by provider-claude-code with `claude --bg`), whose next request failed
  with "Not logged in · Please run /login". The worker now lists what runs there outside
  tmux with `claude agents --json --all` (`CLAUDE_CONFIG_DIR` = the folder; only on a folder
  with `jobs/`, a `daemon.lock` or a `sessions/<pid>.json`, that is signed in and holds its
  `.claude.json`, and never starting Claude Code's background service): background sessions,
  and Claude Code in a terminal outside tmux (a pane's own Claude Code is left to the panes).
  One working, or waiting on the person for a permission or a dialog (`waitingFor`), makes the
  switch wait as a pane in a turn does, and so does an idle one whose job reads `working` while
  a sub-agent of its runs (`local_agent` in its `jobs/<id>/state.json`), and a listing that
  fails; one whose reply ended with a question (its job `blocked`, idle, nothing in
  `waitingFor`) does not, nor does an idle one whose job reads `working` with only a shell or a
  monitor in the background, or nothing (woken by `claude attach`, or a job whose summing up
  failed), nor does a row whose process is gone or whose pid another program took since (not
  Claude Code, or started after the row's `startedAt`).
  `tmux::accounts::global` and `pending_global` add `waiting_for_sessions`
  (`{id, name?, cwd?, session_id?, state: working|waiting}`) and `sessions_error`; while it
  waits, the worker lists them again every 10 seconds, before it takes the lock switches and
  moves share, and finishes the switch once none is busy. The folder is listed once more,
  within 5 seconds, right before the sign-in moves: a session that started working while the
  panes stopped puts them back, and the switch waits. After 5 minutes of listings that only
  failed, the switch goes on, and `last_switch.sessions_error` (new) keeps the failure it gave
  up on, also when the last listing then answers; a pane that keeps it waiting meanwhile does
  not start that count again. Idle
  sessions don't hold it (the Chat moves each conversation to `~/.claude` at its next
  message), and the rules pick another account instead of one with a busy session (a pick
  is listed only when signed in with its `.claude.json`, within 20 seconds for all picks).

- **Claude Code missing is said, not a dead window.** On a computer without `claude` (on
  PATH or in `~/.local/bin`), `tmux::windows::create`, `tmux::sessions::create`,
  `tmux::panes::split` and `tmux::panes::respawn` refuse `claude` (and a `command` that starts
  `claude`) with how to install it, instead of opening a window that closes at once.
  `tmux::status` and the live feed carry `claude_path` (null when missing), and the console's
  New session / New window dialogs say Claude Code is not installed and block a `claude` command.

- **A switch right after another is not `busy` for nothing.** A program the worker started
  at that moment held a copy of `swap.lock` until it began running, so a switch, or the
  settling of one left half-way, could find the lock taken; it is now tried again for up to
  200 ms first.

## 0.3.0

### Fixed

- **An `iii` started in a pane sees the user's telemetry opt-out again.** Leaving the
  worker's `III_*` variables out of the tmux server also dropped `III_TELEMETRY_ENABLED` and
  `III_TELEMETRY_DEV`, so an `iii compose --up` or `iii project init` run in a pane reported
  telemetry the user had turned off. Both now reach the server and its panes; the rest of
  `III_*` stays out. A server started earlier lacks them until it restarts.
- **A tmux server the worker starts no longer hands its `III_*` variables to every pane.**
  tmux copies the environment of the command that starts its server into its global one, so
  a server started by the worker (`new-session`, or a Console terminal's `attach`) gave each
  pane the worker's `III_URL`, `III_WORKER_NAME`, `III_COMPOSE_*` and the rest. An
  `iii compose --up` run there took `III_URL` for an engine already running and started none,
  and every pane shell was listed as a `tmux` worker. Every tmux command the worker runs now
  leaves out all `III_*` variables. A server started earlier keeps them until it restarts.
- **Links in Console terminals keep their target.** A program's OSC 8 link (Claude Code's
  `owner/repo#123`) reached the terminal as text only: tmux knows neither xterm.js nor
  SwiftTerm by name, so it dropped the link and the text had nowhere to open. The worker's
  tmux client now declares the `hyperlinks` feature (`-T hyperlinks`, tmux 3.4 and later), so
  the ADE's terminal and the Apple app get the link itself. Android's emulator (Termux) keeps
  no OSC 8, so there only a URL the screen shows can be opened.
- **The running tmux server decides what a command may use.** After tmux was upgraded with
  its server still running, the worker went by the new client's version (`tmux -V`) for what
  the old server accepts; it now goes by the server's own (`#{version}`) once it has looked.
- **Names are taken as written.** tmux 2.7 and later expand formats in session and window
  names, so a `#` in a name given to `tmux::sessions::create`, `tmux::windows::create` or a
  rename came out changed, and `#(…)` ran that command on the tmux server; `#` is now doubled
  where (and only on the tmux versions where) it would be expanded.
- **A session named like an id is never taken for another.** Names shaped like an id (`$2`,
  `@3`, `%4`) are refused, and a call naming `$2` is refused in one sentence when `$2` is one
  session's id and another's name (made outside this worker) instead of picking either.
- **Refusals are one sentence.** tmux's `can't find pane: %9` (`can't find pane %9` before
  3.0) and the like read `There is no pane %9.`, and a socket path stays out of the answer. A
  missing pane is caught on tmux 3.4 and later too, where `display-message` answers for a
  target it can't find instead of failing.
- **Zooming works on tmux before 3.1**, which has no `select-pane -Z`, and a zoom another
  client changed between the worker's read and its toggle is set again.
- **Start directories are taken as written.** tmux expands formats in a start directory, so a
  `cwd` with `#` in it opened `tmux::sessions::create` or `tmux::windows::create` somewhere
  else, and one with `#(…)` ran that command on the tmux server.
- **Kill session names its windows again.** The Console's confirm dialog lost its
  `details` list in the ADE redesign (#1528), which also broke the page's type-check and
  with it the worker's build. The Kill session confirmation now names the windows that
  end in its sentence, each with its agent, `iii compose` or command, past six as `N more`
  (`0:editor (vim), 1:dev (npm) and 2:logs (tail) end with every process in them…`).
- **A worker without a UTF-8 locale lists its sessions again.** With no `LANG` (a daemon
  started by systemd or launchd, a container) tmux printed the listing separator as `_`,
  so `tmux::sessions::list` came back empty and `tmux::sessions::create` failed. Every tmux
  command now passes `-u`.

### Changed

- **The Console page follows the ADE redesign (#1528).** Interface text is set in Inter
  and code, ports and the terminal in Geist Mono, as on the ide page; the sessions pane
  sits on the canvas surface (in the light theme it showed the page's grey hairline
  colour, and a narrow pane's drawer was see-through); the session tree takes the
  sidebar's rhythm (36px rounded rows, 14px labels). A sub-agent's own messages no
  longer indent their whole step, and the Ports tables centre each row on its tmux
  location.
- **iii-sdk 0.26.0.** The worker builds against the observe v2 SDK and invokes functions
  with `call`. Console terminal calls (`tmux::terminal::*`) take their caller from the
  invocation context the engine stamps (`caller.worker_id`); the payload's
  `_caller_worker_id` is read only on an engine without observe (0.24). A call from an
  observer activation is refused.
- **tmux is also found outside `PATH`.** Plain `tmux` is looked for in `~/.local/bin`,
  `/opt/homebrew/bin`, `/usr/local/bin`, `/home/linuxbrew/.linuxbrew/bin` and
  `/opt/local/bin` after `PATH`.

### Added

- **Claude Code and Codex usage.** `tmux::usage::read` and the live feed's new `usage`
  field give each Claude Code account's 5-hour window, week and per-model weeks with their
  reset times (from the endpoint Claude Code reads its own usage from, with the account's
  sign-in, read-only: a reading never refreshes, logs or returns a token) and Codex's plan,
  windows and credits (from its newest session record). Readings stay at most 5 minutes old
  while someone watches; `refresh: true` reads again, at most once a minute per account.
  With nobody watching, it reads only when another signed-in account could take over.
- **Claude Code accounts.** `tmux::accounts::list`, `add`, `update` and `remove`
  keep several Claude Code accounts, each with a folder of its own under
  `~/.local/share/iii/claude-accounts` (`default` included) that shares settings,
  extensions, plugins and conversations with `~/.claude` through links, as chosen.
- **Signing an account in from the app.** `tmux::accounts::login_start` runs `claude auth
  login` for an account (on its folder, or on `~/.claude` for the global account) in a
  terminal of the worker's own that no tmux session shows, and answers the sign-in link;
  `tmux::accounts::login_code` types the code the page showed and answers the account
  signed in, or why not (`invalid_code` before Claude Code sees it, `rejected` with
  Claude Code's own sentence, `expired` after 10 minutes, `gone`, `failed`);
  `tmux::accounts::login_cancel` ends one. With `browser: "none"` (the default) Claude
  Code gets the worker's own `BROWSER` and never opens a browser on the worker's computer;
  with `"host"` it opens that computer's browser, whose return to Claude Code's loopback
  listener signs in with no code (`browser_url`, in `login_start`'s answer only). The
  sign-ins under way, and those that ended in the last minute, are in
  `tmux::accounts::list` and the feed as `logins`; while one runs (until its Claude Code
  is gone), the global account is not switched away from or to the accounts it involves
  (`signing_in`), none starts where a switch left half-way is being settled, and an
  account's folder is not deleted under one. A code being checked (or, with `host`, a
  return from the page as the 10 minutes run out) gets 15 seconds to finish before Claude
  Code is stopped, and `done` needs a new sign-in where it belongs, not the one that was
  there before. The code and the tokens are never logged or kept. This replaces
  `tmux::accounts::login` (0.2.6 and 0.2.7), which opened a `login` window in a tmux
  session.
- **A global account, switched like `/login`.** The global account is the one signed in to
  `~/.claude`: every Claude Code that isn't pinned uses it, plain `claude` typed anywhere
  included. `tmux::accounts::global` swaps sign-ins between `~/.claude` and the accounts'
  folders under Claude Code's own locks (an account's sign-in is only ever in one place),
  so every session on `~/.claude` uses the new account with its next message, keeping its
  conversation, with no restart (within 30 seconds on macOS, where Claude Code keeps the
  Keychain's answer that long). Windows pinned to the new account restart on `~/.claude`,
  windows pinned to the old one on its folder; while one pinned to the new account is in a
  turn, the switch waits (`pending_global`) and the worker finishes it, trying again after
  a failure that may pass and calling it off with its reason (`move_error`) when it can't
  happen. The sign-in that moves is every key Claude Code's logout removes
  (`claudeAiOauth`, `designOauth`, `cloudSessionsOauth` and four more); `mcpOAuth` stays.
  A swap stopped half-way (the worker stopped, a write failed) is settled from what the
  stores hold, at start and within 2 seconds (`swap.json`, without tokens); a sign-in by
  hand found there is left as it is. One switch, recovery, move or new Claude Code pane runs
  at a time, to its end even when its caller goes away. Signing
  in by hand on `~/.claude` (`/login`) makes that account global, adding it when it is new,
  even right after a switch (the old account's sign-in, not only its profile, tells it from a
  session writing the old profile back); the account that was global then reads signed out,
  and the panes pinned to it on `~/.claude` follow the global account.
  Every change of the global account is in `last_switch` (`auto: false` when someone made
  it). The worker never touches tmux's environment, except once: a build of this branch
  before this change kept the global account in tmux's global `CLAUDE_CONFIG_DIR`, and the
  first start after it removes that value (shells opened meanwhile keep it until closed)
  and takes the account signed in to `~/.claude` as global.
- **Claude Code on an account from create.** `tmux::windows::create` and
  `tmux::sessions::create` take `claude: { account, skip_permissions }` instead of
  `command`, build the command (`claude` for the global account, `env
  CLAUDE_CONFIG_DIR=<folder> claude` for another, `env -u CLAUDE_CONFIG_DIR claude` where
  tmux's environment sets that variable, plus `--dangerously-skip-permissions` when asked,
  never as root), mark the pane and answer the command as `runs`. Each Claude Code pane in
  `tmux::sessions::list` has a `claude` object: its account, whether it follows the global
  one, is pinned or was started by hand, a waiting move, permission prompts skipped, its
  session and whether it can move.
- **Moving a pane between accounts.** `tmux::panes::account` makes a pane follow the global
  account or pins it to one; Claude Code then stops (SIGTERM, up to 10 seconds) and starts
  again on that account with `--resume`, its conversation copied there when the accounts
  don't share conversations (never over a longer copy). It moves only when its status is
  `idle`, looked at again right before it stops, and only to a signed-in account; a working
  or waiting pane moves once its turn ends, and a move that fails says why (`move_error`).
  `tmux::accounts::move_idle` moves the idle panes using one account to another and pins
  them there: those that follow the global account (when it is that account), those pinned
  to it and those started by hand, never those pinned elsewhere. A switch of the global
  account moves the panes that follow it by itself.
- **Rules for when the global account runs low.** `tmux::accounts::rules` sets a threshold
  (week 80 %, 90 % or the limit, and optionally a full 5-hour window) and whether the worker
  suggests another account (`suggestion` in the feed, `tmux::accounts::dismiss` for "Not
  now") or switches by itself, even with the app closed (`last_switch`), never to an account
  with Claude Code working on its folder, and switches back after the reset if asked.
- **A demo kit** (`demo/`): the worker in a container with its own tmux, a fake Claude
  Code and Codex, fake accounts and a mock usage endpoint, for the apps' screenshots and
  tests. Its scripts refuse to run outside that container.
- **Pasting a file into a Console terminal.** `tmux::terminal::upload` saves any file (at
  most 12 MiB) in a new folder of its own under the user's cache folder
  (`~/.cache/iii/tmux/uploads`, `~/Library/Caches/iii/tmux/uploads`), under its name made one
  safe token, and answers its path, which the page pastes; it types nothing. A PNG, JPEG, GIF
  or WebP gets the extension its content has. Only this user can read it; folders on the way
  are never followed through a symbolic link, and a file is linked under its name only once
  written whole. Uploads are kept 7 days and 256 MiB at most. Like the other terminal
  functions it needs the terminal's key and cannot be observed.
- **Keeping a pane whose program ended.** `remain_on_exit: true` on `tmux::sessions::create`,
  `tmux::windows::create` and `tmux::panes::split` keeps the new pane, dead, once its program
  ends (even at once), for `tmux::panes::respawn` to start again.
- **Splitting, killing and restarting panes.** `tmux::panes::split` puts a new pane to the
  right of a pane or below it, in that pane's current directory unless `cwd`, running
  `command` or the default shell. `tmux::panes::kill` kills a pane and says whether its window
  and session closed with it. `tmux::panes::respawn` starts a pane's program again; one still
  running needs `kill: true`.
- **Moving a window to another session.** `tmux::windows::move` moves a window, with its id,
  panes and programs, after another session's last window, or just before or after one of its
  windows (`before` / `after`, which also reorder a window inside its own session; tmux 3.2 or
  later, an older tmux gets one sentence). The destination's current window stays as it
  was. When the window was its session's last, tmux closes that session and the answer's
  `source_session_closed` says so.
- **Installing tmux from the worker.** `tmux::install` puts the tmux program on the
  computer in the background and `tmux::install::status` says how it is going: the
  system's package manager when this user may run it without a password, otherwise tmux's
  official build (3.7c, pinned by SHA-256) in `~/.local/bin`. `tmux::status` gains
  `installable`. `--install-tmux` runs the same install with no engine.
- **tmux sessions and windows as functions.** `tmux::sessions::{list,create,rename,kill}`
  and `tmux::windows::{create,select,rename,kill}` drive the host's tmux server; sessions
  and windows are addressed by id (`$5`, `@3`) or exact name / index, never by prefix.
- **What runs in each pane.** `tmux::sessions::list` reports the agent CLI in a pane
  (Claude Code, Codex, OpenCode, Gemini CLI, or your own matchers) with a working /
  waiting / idle state, the `iii compose` daemon a pane runs, and the ports the pane's
  processes listen on.
- **Listening ports.** `tmux::ports::list` lists every TCP listener of your processes
  with its iii role (engine, worker, compose), worker name, compose namespace and tmux
  pane, plus each running `iii compose` stack with its engine WebSocket port and its
  workers' ports. Linux reads `/proc`; macOS uses `lsof`.
- **Panes.** `tmux::panes::select` makes a pane active and zooms the window on it
  (`zoom: true`), unzooms it (`zoom: false`) or keeps the window's zoom as it moves;
  `tmux::panes::capture` returns a pane's visible screen with its colour escapes, size,
  cursor and alternate-screen flag.
- **Working agents in narrow panes.** Claude Code and Codex also count as working while
  their running clock shows (`✻ Harmonizing… (16m 46s`, `Working (93s`), since a narrow
  pane cuts the `esc to interrupt` tail off the status line (for example when a phone is
  attached to the session). Stored configurations keep the patterns they were saved with.
- **Sub-agents.** Claude Code and Codex stay `working` while sub-agents run after the
  main turn ended (their screen shows no `esc to interrupt` then), and each agent lists
  the sub-agents at work in `subagents` (`id`, `description`, `kind`, `depth`,
  `since_ms`). Claude Code's state comes from its session file
  (`~/.claude/sessions/<pid>.json`, or under `CLAUDE_CONFIG_DIR`) and its sub-agents'
  meta files and transcripts; Codex's from the rollouts its process holds open. A
  sub-agent leaves the list once it finishes or is stopped. The Console page shows the
  count on the agent's badge and a row per sub-agent under its window. A prompt on
  screen still makes the agent `waiting`.
- **Sub-agent transcripts.** A sub-agent has no pane of its own, so
  `tmux::subagents::transcript` (`pane`, `subagent`) returns what it has done so far:
  the task it was given, what it wrote and reasoned, the tools it called and what they
  returned, oldest first (the latest 200, or `limit` up to 1000). It reads Claude Code's
  sub-agent transcript or the thread's Codex rollout, while the sub-agent runs and after
  it finished, and each call reads only what was added since the last. Selecting a
  sub-agent in the Console page's tree opens its transcript in a Sub-agent tab, which
  follows new steps every 2 s.
- **Agent session titles.** An agent's `title` is the pane title it set (Claude Code's
  conversation topic) without the status glyph in front, or null when the pane still
  shows tmux's default title, the host name.
- **Live feed.** `tmux::on-changed`, a private function observed with `iii.observe`,
  sends the whole overview to each new observer and is called again whenever it changes.
- **Console page.** A sessions/windows tree with agent and compose badges, a Ports view,
  dialogs to create and rename, and a terminal that is a real tmux client: keystrokes go
  straight to tmux and the screen updates as tmux draws it.
