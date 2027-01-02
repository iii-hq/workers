# Changelog

## Unreleased

### Added

- **The person sees and stops what an agent left running** (chat-activity D8).
  `shell::background::list|read|stop|on-changed` (internal) give the harness a
  session's `shell::exec_bg` jobs for the Chat: the command, what it wrote from
  any byte offset while it runs, how it ended, and a stop that ends its whole
  process group (`SIGTERM`, then `SIGKILL` up to 3 s later). What a finished
  command left running in that group (`npm run dev &`) stays there to see and to
  stop, and `shell::kill` and `harness::stop` end it too; the agent hears of its
  command's end as before. `shell::exec_bg`
  takes an optional `description` ("Dev server"). A job's record and its
  `shell::on-job-finished` event say who stopped it (`stopped_by`: `user`,
  `agent`, `timeout`), and, when the person did, a `note` that it did not fail
  and is not to be started again unless they ask. Agents cannot call the four.
  A command line still never appears in `shell::list`. Whose Chat shows a job comes
  from the harness alone (1.13.0 or later, by the call's metadata). With an older
  one these four show nothing, and `harness::stop` ends the session's jobs as
  before: the two workers update in any order.

- **A worktree that has to stay gives its space back:
  `shell::worktree::free`.** Each `node_modules` goes, and each folder a build
  tool tagged as its cache, where git ignores them. Everything else stays, `.env`
  and unsaved files too. `sweep` says of a worktree it keeps when nobody uses it
  any more (`unused`), and `list` what came free last (`freed`).
- **The worker makes new repositories: `shell::repository::create`.** From a
  name and a parent folder it makes a folder with a plain form of that name
  (`-2`, `-3` … when it is taken), a git repository on the branch git is set
  to, a `README.md` and a first commit, with the person's own hooks and
  signing. Without a name and address for commits, or when the commit is
  refused or hangs for 30 seconds, the repository stays and `commit_failure`
  says why. A second call with the same `key` gives the same answer. Follows
  T3 Code's (MIT).
- **The worker clones repositories: `shell::repository::clone`.** It answers
  at once and goes on in the background, with progress
  (`shell::repository::on-changed`, `status`), `stop`, `retry` and `forget`.
  Only https and ssh addresses are followed, nothing of the repository runs,
  git never asks for anything, and a login in the address is not used. Git
  fills a folder of its own that gets its name at the end, so half a clone
  never stands where a project is expected; a crash leaves nothing behind.
  Three run at once. New settings `repositories.max_size_mb`, `max_files`,
  `stall_secs` and `max_secs`, new code `S228`. The list of clones follows T3
  Code's (MIT).
- **A private repository is cloned over ssh when https can't see it.** At
  GitHub, GitLab.com, Bitbucket and Codeberg, with the key this computer has.
  `found.over_ssh` says so, and the repository keeps that address.
- **`repositories.hosts` names the only hosts a repository is cloned from.** It
  is empty by default, which allows every host. It counts for the address that
  was given and for wherever git's own settings or the server lead from there.
- **A chat's branch is called after what it is about:
  `shell::worktree::name`.** `chat-1a2b3c4d` becomes `fix-the-login-button`, as
  long as it is on no remote and nobody named it.
- **What a worktree costs is known before.** `shell::worktree::create` works
  out what the new checkout will take and refuses with the new code `S227`
  when less than `worktrees.keep_free_mb` (default 10240, `0` turns it off)
  would stay free, before it fetches or writes anything. Its answer has
  `disk: { bytes, shared }`. `shell::worktree::list` gives the worktrees it
  made in a repository and when each was last used, `shell::worktree::usage`
  what removing one would free.
- **A worktree that was cleaned up can come back: `shell::worktree::restore`.**
  It makes the worktree again in the same place and on the branch it was on,
  also when that branch went with it: `remove` and `sweep` now leave a ref
  under `refs/iii/worktrees` at its last commit. A folder that was deleted by
  hand is filled again with what was staged. `dry_run` only says whether it
  can.
- **The worker removes worktrees it made: `shell::worktree::remove` and
  `shell::worktree::sweep`.** `shell::worktree::create` marks what it makes,
  and only a worktree with this worker's own mark is ever removed, with its
  branch. `remove` takes one and refuses with the new code `S224` when
  something would be lost: uncommitted, untracked or hidden changes, commits
  neither a remote (asked, not fetched) nor the default branch has, ignored
  files that are nowhere else (`node_modules`, tagged caches and copies of the
  main checkout's files go), a stash made on its branch, a job, terminal or
  other program (Linux, macOS) still running in it, a lock, a worktree or
  submodule inside, an unfinished rebase, merge or bisect. The folder is
  renamed and looked at once more before it is deleted, and gets its name back
  when anything came up, or at the worker's next start when it died. `sweep`
  does that for all of a repository's worktrees unused for `unused_days`,
  except those in the required list `in_use`. `dry_run` only says what would
  happen. Where the system does not tell what runs in a folder (neither Linux
  nor macOS), `remove` needs `nobody_there: true`. A git repository inside a
  `node_modules` or a tagged cache keeps the worktree too. Looking runs git
  without the programs the repository's settings name. The checks follow T3
  Code's (MIT).
- **A new worktree shares its files' disk space.** On APFS, Btrfs and XFS,
  `shell::worktree::create` clones a checkout the worker keeps for that instead
  of writing every file again; other disks get an ordinary checkout. Up to
  three are kept per repository, and those of a repository unused for 30 days
  go. `worktrees.fast_checkout: false` turns it off. Ported from T3 Code (MIT).
- **Whoever waits for a worktree can see how far it is.** `shell::worktree::create`
  takes a `setup` id. `shell::worktree::setup::get` and `::on-changed` then tell
  its steps, with the percent of the files git writes, and `::cancel` stops it
  and takes back what it made.
- **The worker makes git worktrees: `shell::worktree::create`.** The IDE page
  used to run the git commands itself, so nothing else could make the same
  worktree. The page now calls the function. A new branch without a start
  point begins at the newest commit the remote has of the default branch,
  fetched first, where it used to begin at the local branch, however old that
  was. A remote that cannot be fetched, local commits the remote does not
  have, and a failing `post-checkout` hook come back as a note.
- **A new worktree has its packages already.** When its `pnpm-lock.yaml` is
  the one the main checkout's packages were installed from, a worktree gets
  those `node_modules` folders, sharing their disk space until they change
  (APFS, Btrfs, XFS; other disks get none). No install runs.
  `shell::worktree::packages` waits for them and says why some are missing.
  With `worktrees.packages: false`, `create` does not start it.
- **A `worker-compose.yaml` an agent writes is checked on the spot
  (MOT-6272).** `coder::create-file` and `coder::update-file` ask
  `compose::validate` about a file with that name after they write it. When
  the validator refuses the file's format (code `INVALID_COMPOSE_FILE`), the
  file's result carries a `notice` with its words, for example a top-level
  `workers:` key and the keys it expects in its place. The write stands. An
  agent on the Default profile wrote that file by guess and did not validate
  it, even when its profile told it to. Any other answer says nothing: a
  file that is accepted, an engine with no Compose daemon, a check that is
  not over in 5 s, and the validator's other errors, some of which a
  correct file gets too (an `engine:` section this daemon does not own). A
  file with a `$` or a `\` in it is not checked: the validator fills
  `${VAR}` in from the Compose daemon's environment and quotes values in its
  refusal. For the same reason it reads a private copy of the text, not the
  file, and a copy that was touched while the validator had it carries no
  notice. A file over `max_read_bytes` is not checked, and on Windows no
  file is.
- **Generate names branches and stashes.** Where you stash changes, rename a
  branch or start one from your changes, a commit or a stash, Generate writes
  the text from them, with Shorter, Try again and Undo. The kinds `branch` and
  `stash` are new in the `writing` settings of `llm-router`, brought by
  `shell::scm::branch-name` and `shell::scm::stash-message`. They need an
  `llm-router` that has `router::draft`. The row names the model that wrote the text.
- **No polling in the IDE page.** Two new observable functions replace
  every timer and focus re-read: `shell::on-git-changed` (observe with args
  `{ path }`; one call per ~200 ms batch naming what moved in the
  repository — `head`, `index`, `refs`, `worktrees`, `repository` —
  including a `.git` appearing in a folder that had none) and
  `shell::turns::on-changed` (filter on `input.session_id`; called when the
  session's change history is stored).
  The branch chip no longer runs three gits on every click and focus
  change: it reads again when the worker says the repository moved, reads
  only `git status` when files change, and leaves a folder in no repository
  alone until one appears. The Git window's log follows the same feed
  instead of window focus, the Timeline reads the turn list on the
  worker's word instead of every 1.5 s, the Source Control status follows
  stages and commits made in a terminal, and "Add to stack" (and the chat
  card of a `coder::scaffold-worker` that started its worker) follows the
  `compose::on-operation-progress` calls of an operation observed before it
  starts
  instead of polling `compose::operation` and `compose::status` every
  second.
- **Branch actions in the branch menu.** The IDE header's branch chip (the
  chat's keeps its plain list, each row with its Merge and Delete) opens with
  Update Project, Push…, New Branch… and Checkout Tag or Revision…, then
  Recent, Local, Remote and Tags, each part set off by a separator.
  Resting the pointer on a branch or a tag (or its ›, or →) opens its
  actions in a menu beside the list, which stays open: Checkout (in place),
  New Branch from, Checkout and Rebase onto the current branch, Compare
  with the current branch, Show Diff with Working Tree, Rebase onto, Merge
  into, New Worktree from, Update, Push…, Tracked Branch, Rename… and
  Delete, which removes the branch's worktree when it has one (never the
  one the IDE is in). Tracked Branch opens the remote branch's own actions
  in a third menu beside, adding Pull Using Rebase/Merge and a Delete on its
  remote after a confirmation. A tag offers Checkout, New Branch from,
  Compare, Show Diff, Merge into, New Worktree from, Push to the remote and
  Delete. Compare with opens an editor tab, "Compare: X and Y", with two
  logs one over the other (the commits each has that the other lacks), each
  with its own text, user, date and path filters and the picked commit's
  files and message beside it. Show Diff with Working Tree opens a Changes
  view in the sidebar: the files that differ, as a tree under the
  repository with a count on every folder, a Swap branches that turns every
  diff the other way, and each file's diff a click away. A checkout that would overwrite local changes lists
  them and offers Smart Checkout (stashed across it and brought back) or
  Force Checkout; a remote branch whose local branch has commits of its own
  offers to drop them or rebase them onto it, and one with none is reset to
  it and tracks it. In the IDE the rows lose their merge and delete
  buttons, and the menu shows only the outcomes of what was asked from it. Clicking a branch
  row still opens its worktree. A stopped rebase or merge says how to
  continue or abort.
- **Remove several worktrees at once.** In the Git window's Worktrees tab,
  ⌘-click (Ctrl-click off a Mac) and Shift-click pick several worktrees, as
  in a file manager, and the rail's Remove (or Delete) removes them all
  after one confirmation that lists what each would lose; one that can't go
  when its turn comes stays, with why, and the outcome is one line. Neither
  the main worktree nor the one the IDE is in is removed. Remove is the
  rail's, the menu's and the Delete key's alone: the rows no longer carry
  it. Prune, on the rail, drops every worktree whose folder is gone at once.
- **Commit panel in Source control.** The view becomes a commit panel
  with Commit, Stash and History tabs. Commit lists every uncommitted change
  (HEAD → working copy) in Changes and Unversioned files groups with a tick
  per change instead of stage/unstage, rolls back several files at once from
  one dialog, and commits with Amend, recent messages, sign-off, Git hooks on
  or off, author, and Commit and push. Stash applies, pops, drops and
  branches stashes; History shows the branch's first-parent log with each
  commit's files, Revert and New branch.
- **Generate a commit message.** `shell::scm::commit-message` writes a git
  commit message for a diff with an LLM through `llm-router`
  (`router::complete`), and `shell::scm::commit-message-config` returns the
  settings behind it. New `commit_messages` config block (`model`, `thinking`,
  `instructions`), read live on every call. Console-only: denied to agents in
  `iii-permissions.yaml`.
- **Go to file (`Ctrl+P`).** A quick-open overlay inside the shell page:
  type any characters of a path in order (`ptofolder` finds
  `path/to/folder`) and the files of the pane's folder re-rank as you type,
  each row with its file-type icon, its name and its folder in quieter ink,
  the matched characters emphasised; `↑`/`↓` move, Enter opens the file
  in this pane, an empty query offers the files the pane opened last. The
  key is `Ctrl+P` on a Mac and `Alt+P` on Windows and Linux, where
  `Ctrl+P` is the browser's Print; it also works from inside the editor,
  where Monaco would otherwise take it for cursor-up. The launcher's
  "Go to file" card and the palette row open the same overlay.
- **The explorer is shaped like VS Code.** An activity bar on the sidebar's
  outer edge switches between Explorer, Search, Source control and Timeline;
  one tab strip holds files and diffs alike (a diff tab names what it
  compares: Staged, Changes, a turn, a revision), and what a click opens is
  decided by the view it comes from — Explorer opens the file, Source
  control opens its staged or unstaged diff (both can be open at once),
  Timeline opens the diff of one turn; editor tabs carry file-type icons,
  Git colours, the preview italics and a dirty dot in place of the close
  button; breadcrumbs sit above the editor and the diff;
  files, folders, the empty space and the tabs have right-click menus (new
  file/folder, rename with F2, delete with confirmation, duplicate, copy
  path, open in terminal, find in folder, compare, discard changes, close
  others/right/saved/all). Back and forward across opened files
  (`Shift+Alt+←/→`), go to line (`L`), reveal the active file (`R`).
- **Source control view** — Staged changes and Changes with the letter
  VS Code shows per status, stage / unstage / discard per file or per
  section (discard asks first), and a commit box. Rows open the file's diff
  for their side of the index.
- **Timeline view** — every Harness turn of the chat, newest first, as a
  folder-like group named after the message that started it (the harness
  `turn-started` event now carries `message_preview` and `depth`), holding
  the files the turn changed. Work done by sub-agents the turn spawned is
  recorded under that turn by the worker (from the parent link the harness
  stamps into the child's hooks and events) and tagged with the agent's
  name. Opening a file shows that turn's exact patch: its pre-image against
  the body it left behind (`shell::turns::get` now returns `after`, the
  next turn's pre-image of the same path, and `agent`). A turn or a single
  file rolls back through the new `shell::turns::revert`, which restores the
  pre-image bodies the change history kept (created files are removed, moved
  files go back, bodies that were never stored are reported, not guessed).
- **Compare with…** — the working copy of a file against any branch, tag,
  recent commit or typed revision, from the editor header, the tabs or the
  explorer menu.
- **A diff tab says why it shows nothing.** No line changes, only
  whitespace changed (with a button that shows it), an image, a binary, a
  turn that never touched the file or whose record is gone: each takes the
  same notice shape as a file that could not be opened — icon, title, path,
  one line and the way out (open the file, try again) — instead of a bare
  line of text. A caveat above a diff that still renders (compared against
  the last commit, showing the working copy, absent at the revision) is the
  console's status row, warn-tinted when the diff shows more than the
  source promises.
- **The chat composer's folder picker, in the header and the empty pane.**
  The console now shares `DirectoryPicker` (remembered projects first, a
  level-by-level browse to add one, every pick validated by this worker),
  so the explorer's root picker is the same control the chat uses instead of
  a native select over the base paths.
- **Tabs per folder, and a folder that sticks.** Switching the pane to
  another folder keeps what was open in the one being left and brings back
  what was open in the one being entered (up to sixteen folders, persisted).
  A folder picked in the pane is restored on reload even beside a chat on
  another folder; the chat's next folder change still re-roots the pane.
- **One folder for the pane and its chat, both ways.** The pane already
  followed the chat's folder; now a folder picked in the pane (header or
  empty pane) is handed to the chat beside it too, which records the change
  in the conversation as it does for its own picker. The "Browsing X. Chat
  still works in Y" banner and its "use for chat" button are gone with the
  state they described.
- **Tabs that outlive their files.** A file deleted or moved outside the
  editor — while the console was away, or live — no longer surfaces as a
  wire error in the editor: the tab is struck through in the strip, the
  editor shows a "no longer here" state with the path and a way out (try
  again, show the folder, close the tab), a buffer that was already loaded
  stays editable with a "gone from disk — save to put it back" note, and a
  file that comes back (created, or an atomic replace) reloads on its own.
  The tabs restored with a folder are probed once, so a file gone since the
  last visit reads as gone before it is opened; a persisted folder that no
  longer exists is reported in a notice once the pane has settled on
  another. A diff that cannot load gets the same shape of state.
- **Several Shell panes in one workspace tab.** The console passes a
  `paneId` to every page; the explorer keys its persisted state, its
  terminal leases and the functions its live observers call on it, so
  two panes can browse two folders with separate terminal sessions and
  neither hears the other's file changes.
- **A new empty pane.** The wordmark, the folder sentence with the picker,
  one card per surface (open a file, search, browse, source control,
  timeline, terminal) with its key and what is behind it right now (how
  many changes and how many are staged, how many turns and the last one's
  name), and the files opened last.
- **`shell::workspace::read-bytes`** — one bounded byte range of a file per
  call, so the explorer streams a large image into a Blob chunk by chunk
  instead of asking for a single base64 frame the size of the picture.
- **`coder::search`** takes `respect_gitignore` (walk with `.gitignore`
  rules) and `fuzzy_paths` (quick-open ranking of path matches, best
  first); the command palette's `#` file search uses both.

### Changed

- **What the `secrets` worker keeps is closed to file calls, whatever your own
  lists say.** `data/secrets` in the project (the values) and
  `${XDG_CONFIG_HOME:-~/.config}/iii/secrets` (their keys and the manager token)
  are denied to `shell::fs::*`, `coder::*` and a command's `cwd` as an entry of
  `fs.denylist_paths` is, without being one: the shipped globs closed them, and
  a list of your own replaced those. A `data_dir` or `key_file` set elsewhere has
  to be in the list. Any denied folder is now also passed over by a search that
  begins above it (`shell::fs::grep`, `coder::search`), and a folder that holds
  one is not moved. A command still runs as you, and reads what you can.

- **An agent's file calls leave the permission settings and the chat projects
  alone.** Only a person changes them, in the console. Every `coder::*` and
  `shell::fs::*` call that writes, and `shell::turns::revert`, refuses them for
  an agent, whatever folders its chat was granted: in `config/` the entries
  `approval-gate`, `harness` and `harness-chat` (by file name or by the `id`
  inside), and in `data/` the chat projects, the saved folders, `state/`,
  `session-manager/`, `queue/`, `shell/` and `configuration/`. A delete, move or
  chmod of `config/`, `data/` or the whole project folder is refused as well,
  and a recursive `sed` that would reach one of them changes nothing and asks for
  a narrower `path` or an `include_glob`. The answer is `C220`/`S220`, opens no
  card and tells the agent what to ask the person.
  Other settings files, reads and what a person does in the IDE page stay as
  they were.
- **Generate writes commit messages in your style.** With no
  `commit_messages.model` set, `router::draft` writes them with the router's
  small model instead of the chat's, and the style and the settings for the
  kind `commit` in the router's `writing` settings count.
  `commit_messages.instructions` still win, and a model you set still writes
  alone. `commit_messages.thinking` no longer counts where the router's small
  model writes. With an `llm-router` too old for that, the chat's model writes, as
  before, and Thinking in Generate's options says that it is for that one. After a
  message was written, the box names the model that wrote it, Shorter and Try again
  change it, and Undo steps back through the versions to what you had typed.
  `shell::scm::commit-message` takes `previous` and `change` for this.
  The `writing` settings for the checkout's chat project or for its
  repository count: the page names both, in the new field `scope`, the
  repository in small letters (`repo:ada/app`).
- **Generate only names protected files.** It leaves out the content of files
  the IDE keeps protected (`code.non_accessible_globs`), such as `.env`. The page
  reads these globs as the worker does, with `{a,b}`, `[a-z]` and a `*` that goes
  across folders, and both run the same test cases.
- **A `C211` from `coder::*` names where the protected paths are listed.**
  The text a missing path and a protected path share now ends with
  "Protected-path globs are in coder::info non_accessible_globs; if this path
  matches one, tell the person why." An agent refused an env file went looking
  for the path instead of saying the file is protected. Both cases still read
  byte-identically, and the code stays `C211`.
- **A `shell::status` or `shell::kill` `S211` says where the job went.** After
  `no such job: <id>` the message adds that job records live in this worker's
  memory: a record is forgotten `job_retention_secs` after its job ends (1 h by
  default), and every record is forgotten when the worker restarts.
- **iii observe v2 (iii-sdk 0.26.0).** The worker's event sources are
  private functions whose handler returns the event, observed with
  `iii.observe` (agents use `harness::observe`): `shell::on-changed` (args
  `{ path, include_ignored? }`), `shell::on-git-changed` (args `{ path }`),
  `shell::on-job-finished` (args `{ job_id? }`) and
  `shell::turns::on-changed` (no args; filter on `input.session_id`).
  Consumers of `shell::changed`, `shell::git-changed` and
  `shell::job-finished` pass their old config as args; consumers of
  `shell::turns::changed` filter on `input.session_id`. Each
  watch starts with its first observer and stops with its last; a call
  reaches the observers of its watch or path through the function's match
  keys, and the observers of its job through its match predicate. An
  observer of a job added after the job finished receives the retained
  completion from a call with metadata `{ for_observer: <observer id> }`,
  which the match hook gives to it alone, delivered with its `deliver`,
  filters and `on` like a live one; each observer of a job receives the
  completion once each time iii adds it, and an observer added again after
  its worker's connection dropped and came back receives a retained
  completion from a replay. The worker observes
  `configuration::on-updated`, `harness::hook::on-pre-turn`, `on-post-turn`,
  `on-pre-call` and
  `on-post-call` (its handlers are `shell::turns::on-pre-call` and
  `shell::turns::on-post-call`), and `harness::on-turn-started` /
  `on-turn-completed`, and calls every function with `iii.call`. The console
  page observes the same functions and renders `shell::*` calls through
  `host.functionCalls`.
- **Dot entries show in the explorer by default** (`.github`, `.gitignore`,
  `.cargo`…), as in other IDEs; the eye in the header still hides them, and
  git's own `.git` folder stays out. The choice is saved as `hideDotfiles`;
  a saved `showHidden: false` from before was only the old default and no
  longer hides them.

- **Renamed: `shell` → `ide`.** The worker name, binary, Cargo package and
  registry entry carry the new name and dependents pin `ide`; the `shell::*`
  function ids, the `shell` configuration entry, the `data/shell/` directory
  and the `#/ext/shell` page are unchanged.
- **The explorer's per-pane state moved out of the `configuration` store
  and into the worker's data directory.** What a developer has open in a
  console pane (browsed folder, open tabs, expanded folders, view, diff
  options, terminal layout) used to be one `shell-ui` configuration entry,
  which the engine persists into the project's `config/` folder — the one
  meant to be committed. It is developer-local runtime state, so it now
  lives as one JSON file per pane under `data/shell/ui-state/panes/`
  (gitignored, next to the `turns` store), served by two console-only
  functions, `shell::ui-state::get` and `shell::ui-state::set`. On its
  first boot the worker imports whatever the old entry still holds (a pane
  that already has a file keeps it) and blanks the entry; the worker no
  longer registers it, and `config/shell-ui.yaml` can be deleted.

- **The review scope picker is gone.** Uncommitted / unstaged / staged /
  commit / branch / turn / session scopes, the review toolbar, the inline
  diff editing with its save barrier and the browser-side pre-turn snapshot
  all went with it; the views above cover the same ground with one model,
  and a turn's patch now comes from the worker's change history instead of
  a snapshot the page took at turn start.
- **Large workspaces and large files stay fast.** The explorer lists the
  root three levels deep and fetches a folder when it is expanded; watcher
  bursts patch the tree in place instead of re-listing it. The editor asks
  for up to 8 MiB per file (the worker's 128 KiB agent budget was cutting
  ordinary source files short) and, through the console `CodeEditor`'s new
  `fill` mode, owns its viewport so only visible lines render; files past
  the budget open as a read-only window of their first 5,000 lines.
- **Search results read like an editor's.** Matches group by file with the
  hit highlighted inside a short window of its line, the list is
  virtualized and keyboard-walkable, the query runs as you type, and the
  `Aa` / whole-word / regex toggles live inside the box; include/exclude
  globs and a "skip files ignored by Git" switch sit behind the disclosure.
- **`coder::search` content scanning** runs one compiled regex over each
  file's bytes and fans files out across a small thread pool while results
  are consumed in walk order — the same input truncates at the same place
  every time — and the walk is name-sorted.

### Fixed

- **The preview of an HTML file shows what is in the file and loads nothing
  else.** Pictures, stylesheets, fonts, video and embedded pages the file links
  to, on the web or beside it, are left out, and the note above the preview says
  so. Inline styles and `data:` pictures and fonts still show; video, audio,
  frames and a stylesheet linked as `data:` in the file itself do not.
- **What is typed in a terminal goes to the page that opened it.** `shell::pty::open`, `write`,
  `attach` and `adopt` can no longer be observed (`NOT_OBSERVABLE`), and their input, answer and error
  text are not kept in the traces. An error no longer repeats what was typed, or the arguments and the
  environment given to `open`, and the log never holds the websocket library's own lines, which are
  whole messages, whatever `RUST_LOG` asks for. The page's output function takes no other observer once
  the ADE is updated too.
- **`shell::kill` reaches what a job's command left running** (`npm run dev &`).
  The job stayed `running` for up to 10 s after its command ended, while the kill
  answered `killed: true` and signalled nothing. The process group is signalled
  now, and a kill that reaches nothing says `killed: false`.
- **A git read in a folder runs git and nothing else.** The page's status,
  diff, log and file reads, the turn snapshots, the file watch's check of what
  is ignored and the templates cache no longer start the file watcher, hooks,
  filters, merge drivers, diff tools or signature programs set up in a
  repository, and no longer fetch the objects a partial clone lacks. A turn
  snapshot still records a repository inside the folder at its commit, and no
  longer runs git in there. Staging, committing, checking out, merging and
  pushing work as before. So a Git LFS file can show as changed until an
  ordinary `git status` has run in the folder; the page sees to that itself
  after its own checkouts, merges and rollbacks and in a new worktree, which
  can take a second. Changes inside a submodule do not mark it, and a partial
  clone shows git's own message for an object it does not have. A diff has a
  file with a filter as it is on disk, so Generate gives the model only its
  name, and Copy as patch and Create patch ask to leave it out. All three take
  a selected name as it is, so `[id].tsx` no longer brings in an edited
  `i.tsx`. A templates refresh makes a new shallow clone instead of fetching
  into the old one. The file watch goes on after ten seconds when git does not
  say what is ignored.
- **Removing a worktree names the files git ignores.** `git worktree remove`
  deletes an `.env` or a local database without a word, and so did the IDE page
  when nothing else was uncommitted. The page now asks first and names them.
  `node_modules` and folders tagged as a cache (`CACHEDIR.TAG`) go as before. A
  file that only has that name, without the tag's first line, is no tag.
- **A `worker:` written as a bare path, and a reserved `environment` name, get
  their notice too.** The check of a written `worker-compose.yaml` passed on
  one validator code, `INVALID_COMPOSE_FILE`. A `worker: ./workers/orders`,
  which `compose::add` accepts and the file does not, and an
  `environment: { III_NAMESPACE: ... }` came back with no notice, and the file
  started nothing. `UNSUPPORTED_WORKER_SOURCE` and `RESERVED_ENV_OVERRIDE` are
  passed on as well; their messages name the container and, for the second,
  the reserved name. A file that names an `env_file` gets no notice for a
  reserved name: the validator reads that file on the daemon's disk.
- **The terminal's 16 colours can be read on a light page again.** The terminal couldn't read how the
  console writes its page colour, `oklch()`, and took the colours for a dark page: bright white was
  invisible, the others pale.
- **A generated commit message is no longer lost** when you open another view
  while it is written, and no longer lands on a branch you switched to
  meanwhile. A failure is read out by screen readers.
- **A folder that is slow to open no longer takes the worker down.**
  `shell::workspace::roots`, `shell::workspace::validate` and
  `shell::workspace::list` read the disk on the thread that keeps the engine
  connection alive. On macOS, browsing to Downloads in the workspace picker
  held that thread until the permission prompt was answered; after 60 s the
  engine dropped the worker and every `shell::*` and `coder::*` call failed
  with `function_not_found`. Those reads now run on the blocking pool, so
  only the call that needs the folder waits.
- **Source Control commits no conflict markers and can finish a merge.** A
  file that a stash, a merge or a rebase left in conflict looked like any
  other change and was ticked, so Commit staged it with its `<<<<<<<` lines
  in it and recorded those. Files in conflict now have their own group on top
  of the list, marked `!`, and start unticked: ticking one says it is
  resolved, and Commit refuses while its markers are still there, naming the
  file. During a merge or a cherry-pick, where every commit from the panel
  failed with git's "cannot do a partial commit", it now commits the merge.
  When something that belongs to it isn't ticked, or lies outside the opened
  folder, it names that instead; a revert is no longer committed by halves
  either. A deletion or a rename made with `git rm` or `git mv` can be
  committed too,
  and a ticked `[id].ts` no longer takes `i.ts` along.
- **A refused commit leaves the staging as it was.** Commit in Source Control
  staged the ticked files first. When git then refused the commit, they
  stayed staged whole: what was staged by halves in a terminal was lost as
  such, and a conflict counted as resolved. It now stages only what git has
  to be told about, and takes that back.
- **`compose::*` calls reach the ide's own project (MOT-6288).**
  `coder::scaffold-worker` and the check of a written `worker-compose.yaml`
  called Compose in the ide's own namespace, and the scaffold did not say
  which project it meant. With a daemon in another namespace the worker was
  written but not started, and the check said nothing; with a daemon that
  holds several projects, the worker could be added to another one. These
  calls now go to the daemon and the compose file that started the ide
  (`III_COMPOSE_NAMESPACE`, `III_COMPOSE_FILE`).
- **A command no longer inherits the engine the worker was started for.**
  With `env.inherit: true` (the shipped config), a `shell::exec` or
  `shell::exec_bg` command got the `III_URL`, `III_COMPOSE_NAMESPACE`,
  `III_COMPOSE_FILE`, `III_COMPOSE_DIR` and `III_CONFIG_NAME` Compose gave
  the worker, so a project's own `iii compose --up` attached to the running
  engine and started none. A command now gets none of them, and an `iii`
  without `--engine` finds its working folder's compose file, else
  `ws://127.0.0.1:49134`. To reach an engine on purpose, pass `III_URL` in
  the call's `env`, or list the key in `env.allow`. The console terminal is
  unchanged.
- **`shell::exec` returns when the command exits, even if it left a process
  running.** A command that started something in the background (`bash -c
  "cd app && nohup node index.mjs > /tmp/w.log 2>&1 & sleep 3; cat
  /tmp/w.log"`) left that process holding its output pipe, so the call waited
  for it: `timeout_ms` had no effect, and after 300 s the engine ended the
  call with no output and no exit code. The call now returns once the output
  has been quiet for a second after the command exits, or at `timeout_ms` if
  that process keeps writing, with its output, exit code and a new
  `output_open: true`. That process keeps running; what it writes later is
  not captured. A process that must stay up belongs in `shell::exec_bg`.
- **`shell::exec` returns at its time limit even when the process can't be
  killed.** After the kill it waited for the process to end, without a limit.
  One that is stuck in the system, for example on a network drive that no
  longer answers, kept the call open for good. It now returns
  `timed_out: true` after about 5 s, and says so in `stderr` when the command
  itself is the process that still runs.
- **A scrubbed `shell::exec` environment keeps the telemetry opt-outs.** With
  `env.inherit: false`, a command got only the `env.allow` keys, so an `iii`
  it started saw neither `III_TELEMETRY_ENABLED`/`III_TELEMETRY_DEV` nor the
  CI markers (`CI`, `GITHUB_ACTIONS`, …) and reported telemetry for a user or
  CI run that had opted out. `shell::exec` and `shell::exec_bg` now forward
  those keys whenever they are set, whatever `env.allow` lists.
- **Turn snapshots no longer copy the stack's own state, or fill the disk.**
  A session without a workspace root gets the stack's launch folder (the
  harness default), and the turn history photographs that root before and
  after every turn. The folder holds the Compose project's `data/` — every
  worker's databases, the trace store, session files — which the stack
  rewrites during each turn, so every snapshot re-hashed it and stored a new
  copy: on a dev stack each turn took ~17 s before and ~27 s after the model
  (~16 s of CPU) and added hundreds of MB, until the disk reached 0 B and
  every worker's writes failed. The project's `data/` and `config/` (the two
  folders `iii project init` ignores) are now always left out when the
  project sits under the root, whatever the root's `.gitignore` says; that
  root's snapshot went from ~17 GB to 390 files and ~24 ms. Three bounds
  apply to any root:
  - files over `turns.snapshot_max_file_bytes` (16 MiB) stay out of the
    trees, committed ones included: databases, media, disk images and logs;
  - a snapshot is skipped while the turn store's disk has less than 2 GiB
    free, instead of taking it to 0 B;
  - blobs of dropped turns leave at the next `gc --auto` instead of after
    git's default two weeks.

  A path the snapshots leave out is no longer read as "did not exist" when
  a turn is shown or reverted: the revert of a turn that modified a file
  under `config/`, or one over the cap, used to delete it as if the turn had
  created it, and the Timeline called it created. Such a file now keeps the
  side the hooks recorded, or its revert is reported unavailable.

  The exclude rules used to be written only when a root's snapshot
  repository was created, so later fixes (like `.iii/compose/` below) never
  reached existing ones. They are now checked on every open; a repository
  from an older build switches to the current rules, and its session
  indexes, which still hold the paths now left out, are rebuilt once. A
  store that already grew keeps the blobs older turns pin until those turns
  are dropped; delete `repos/<id>` under the turn store to reclaim it at
  once (those turns lose their trees and fall back to the hooks'
  pre-images).
- **Stopping a session kills its background jobs.** A `sleep 300` started
  with `shell::exec_bg` kept running after `harness::stop` stopped the agent
  that started it, and nothing could tell whose job it was. Each job now
  remembers the harness session that started it (the harness stamps it on
  the call), and the new harness-internal `shell::kill-session-jobs
  { session_ids }` kills the running jobs those sessions own; `harness::stop`
  calls it for the whole stopped tree. Jobs of other sessions, and jobs
  started outside a harness session, are untouched. Models cannot call it.
- **No branch switch under a chat that is working.** Checkout, rebase, merge,
  pull, update and removing a worktree only looked at the chat beside the
  IDE, and Revert commit and Unstash to a new branch at none. Another chat at
  work in the same checkout had its files changed under it. All of these now
  leave the checkout alone while a chat works in it whose folder is recorded,
  also in a subfolder or behind a link, and name that chat. The chats of
  other agents, such as Claude Code and Codex, don't record theirs yet.
- **A fresh project no longer fails on its first restart.** On the first boot
  the worker looked for a stored value before offering its default, found the
  default the stack injects for the entry, and offered nothing, so the engine
  saved an empty value. The next start read that empty value back and the
  worker exited with a schema error, leaving the IDE and anything depending on
  it stopped. The default is now always offered; the engine applies it only
  when nothing is saved, so a stored value is never replaced. A project
  already stuck on the empty value saves the default on its first start after
  upgrading and comes up on the start after that.

- **A protected file says so instead of "no longer here".** A file on the
  worker's protected paths (`code.non_accessible_globs`: `.env`, `.env.*`,
  keys, `secrets/`) is listed but never read, by agents or by the IDE, and
  its read fails exactly like a missing file's. The editor now tells them
  apart by the globs `coder::info` reports: it shows "Protected file" with
  where the list lives (Settings › IDE) and that the terminal can still read
  it, and the tab is no longer struck through as if the file were gone.
- **Rolling back `[id].ts` no longer throws away `i.ts`.** Git read a file
  name with brackets, like a Next.js route's, as a pattern, so Rollback
  and Stash in Source Control also acted on every changed file it matched.
  They now name exactly the picked files.

- **Commit, stash and rollback no longer fail with "could not write index".**
  The page re-reads git on every file change, and its `git status` took
  `index.lock` to refresh stat data, racing the panel's own commit, stash
  and rollback. Every read now runs with `--no-optional-locks`, as the
  worker's own git already did. A lock held by another process (an agent,
  another editor, a terminal in the same repository) is waited out: the
  command runs again after 150 ms, 300 ms, 600 ms and 1.5 s, and a stash
  only when no new stash entry was stored.
- **Push sends a branch to one of its own name.** A new branch made from
  `origin/main` tracks it, and Push in the branch menu and in the Git window
  sent its commits straight into the remote's `main`. They now go to
  `origin/<branch>`, as git's own rule is, unless `push.default` is `upstream`.
  Commit and Push does the same where it failed before, and says where it
  went. `branch.<name>.pushRemote` and `remote.pushDefault` count, and with
  several remotes of which none is `origin` or set, it says how to name one
  instead of taking the first. A pull request checked out from somebody's fork
  goes back to its own branch, where Push sent it to `origin`.

- **A turn waited ~50s on the snapshot of a VM disk image.** The turn
  history photographs the session root before each turn with `git add -A`,
  and its exclude list did not cover `.iii/compose/` — the engine's own
  runtime state under a compose root. One root there held a 16 GiB sparse
  `upper.ext4` that the VM rewrote between turns, so every turn re-read and
  hashed 16 GiB before the model was called (~50s, and another ~46MB blob
  of a disk image no turn can revert to). `.iii/compose/` is now excluded
  like `node_modules/` and `target/`; the rest of `.iii/` is project
  configuration and is still photographed. A snapshot repository created
  before this already tracks the image; delete its folder under the turn
  store to stop refreshing it.
- **Changes and diffs keep up while an agent works.** The list of changes and
  the open diff were read again at each change, and a read that a newer change
  overtook was thrown away. Where reading takes longer than that, in a big
  repository or on a busy machine, nothing new was shown until the agent
  stopped. Reads now run one after another, and each one is shown.
- **The Timeline showed other chats' files.** The turn history's workspace
  watch records writes that bypass the shell and coder hooks (`sed -i`, a
  formatter, a build step), and two chats working in the same folder at
  once each had a watch on it — so every write one chat made landed in the
  other's running turn as well, and both timelines listed the same
  `discovery.rs`. A watch now takes a write as the session's own only when
  it can be: a path a hooked call of another session just touched belongs
  to that call, which records it with its pre-image, and where another
  session's watch covers the same path, only a session with a hooked call
  running or just finished (sub-agents included) records the write — an
  idle chat did not make it. A single chat in a folder is recorded as
  before.
- **`coder::search` with `fuzzy_paths` ranks against the searched folder.**
  When the worker's own configured root sat inside the folder being
  searched (its cwd under the repo a chat works in), entries under that
  root were scored without their leading folder, so `shellpage` never found
  `shell/ui/page.tsx` while the same query shape found every file outside
  it. Glob matching is unchanged.
- The launcher's "Recently opened" resolved history entries as raw tab ids,
  so a diff visit showed `diff:turn=…` as its folder and reopened nothing;
  it now lists the files behind those visits.
- **The page works with a git that speaks another language.** It reads git's
  words to tell a conflict, a blocked checkout or a branch without an upstream
  from other failures, and git said them in the machine's language. With a
  German one, a folder outside every repository showed an error, the first push
  of a new branch failed, and a conflict wasn't recognised. git now answers the
  page in English.
- **Two panes saving at once could lose each other's state.** Every pane
  used to read the whole `shell-ui` map, put its own slice in and write
  the whole map back, so two saves in flight at the same time (a split
  view, two browsers) ended with whichever landed last, missing the
  other's tabs. A save now writes only that pane's file, atomically
  (temp + rename) and serialized in the worker, so panes cannot clobber
  each other and a reader never sees a half-written document. The read
  that seeds a pane now retries on any failure — the worker still coming
  up (`function_not_found`) included — and a failed save is retried on the
  next change instead of switching persistence off for the page.
- **A diff comes back at the line you left.** Going from one diff tab to
  another and back started at the top again. Each open diff now keeps its
  place.
- **The explorer forgot everything on a worker restart.** The worker
  registered its `shell-ui` configuration entry with an `initial_value` of
  `{}` on every boot, and `configuration::register` replaces the stored
  value whenever a seed is present — so each restart of the worker (or of
  the engine, which restarts the worker) erased every pane's browsed folder,
  open tabs and expanded folders. The seed is now installed only when
  nothing is stored, the way the `shell` entry's own seed already was. On
  the page side, the read that seeds a pane is retried a few times when it
  fails for a reason other than "nothing there", so an engine still coming
  up cannot make the pane boot fresh and then save its defaults over the
  stored state; and a save that finds the entry not registered yet is
  retried on the next change instead of disabling persistence for the page.

## 0.12.0

### Added

- **A page can take back its own orphaned session** — `shell::pty::adopt`
  re-owns an UNATTACHED session without a reconnect token, for the browser
  that lost its storage while the agent kept working. It refuses a session
  someone is attached to, and refuses a console page that is not the
  session's own; credentials rotate, so the previous owner's are dead.
  `shell::pty::sessions` now reports each session's `ui` — which console page
  it belongs to, never which browser — so a page can recognise its orphan.

- **The terminal's type size is the reader's choice** — every pane carries a
  stepper (8–40 px, 14 by default; Ctrl or ⌘ + scroll does the same), and the
  size is stored per browser rather than in this worker's configuration: the
  same engine read from a laptop and from a wall display wants two different
  answers. Every terminal the console renders shares the one value, agent-CLI
  pages included, and a change refits the pane so the PTY hears the new
  geometry through the ordinary resize path.

- **A PTY session can run one named program** — `shell::pty::open` takes
  `program`, `args`, and `env`. Without them a session is still the user's
  login shell. A caller that can open a login shell can already run any
  program by typing it, so this is reach rather than privilege: it lets a
  session BE one program, with no shell around it, which is what an agent CLI
  in a console page needs. Per-session `env` follows the same deny-only rule
  as `shell::exec`'s per-call env — an exec-hijacking key (`PATH`, `LD_*`,
  `DYLD_*`, `BASH_ENV`, ...) refuses the whole call.
- **`shell::pty::sessions`** — live sessions with their program, cwd, status,
  last sequence number, replayable frames/bytes, and current output target.
  No credentials. It separates a terminal that shows nothing because nothing
  was produced from one whose frames the browser dropped.

### Fixed

- **A per-call env key now has to BE a key.** `shell::exec`, `shell::exec_bg`
  and `shell::pty::open` checked the deny-list against the string handed in,
  and an environment entry is one `key=value` string — so `PATH=/tmp/evil`
  read as an unknown (therefore allowed) name, passed the `PATH` rule, and
  still handed the child a `PATH`. A key must now be an environment variable
  name (`[A-Za-z_][A-Za-z0-9_]*`): an empty key, a key holding a NUL, and any
  key carrying `=` are refused (`S210` on the exec surface).

### Changed

- The output handler a session may deliver to is validated by SHAPE rather
  than by this worker's own page:
  `iii::<worker>-ui::pty-output::console-<browser-id>`. A worker that runs its
  own program in a session serves its own console page and therefore its own
  handler; a session still cannot be pointed at an arbitrary function.
- The `shell::pty::*` functions are tagged `trace_hidden`, so the console's
  traces page no longer opens with one span group per keystroke and redraw.
  They are one funnel click away (see `docs/sops/trace-hidden-functions.md`).

## 0.10.3

### Fixed

- **Fresh managed installs no longer crash-loop with zero functions
  registered (MOT-4252)** — managed workers run with cwd = the engine's
  project directory, so the default `--config ./config.yaml` resolved to the
  engine's own worker roster (`workers: [...]`). Serde tolerates unknown
  top-level keys, so the roster parsed as an all-defaults shell config,
  failed the fail-closed jail validation, left the stored value null, and
  the engine's read-time schema validation then turned every
  `configuration::get` into a fatal SCHEMA_INVALID — boot died before any
  function registered, forever. Boot now classifies a seed file with no
  shell keys (and no removed/renamed shell key) as *foreign* and treats it
  like a missing file, so the zero-config path seeds the bootable
  permissive default. Shell-shaped files that fail to parse still refuse to
  boot, and un-migrated configs still get the loud migration hint.
- The boot probe of the stored value uses `configuration::get { raw: true }`
  so a stored null (the state a broken install is stuck in) is readable
  instead of erroring, and the bootable default is re-seeded over it —
  installs already caught in the crash loop self-heal on upgrade.

### Changed

- A `--config` seed (and the built-in default) is registered as
  `initial_value` only when no value is stored yet. Previously every boot
  sent `initial_value`, and `configuration::register` replaces the stored
  value when it is present — so a reboot with a seed file silently clobbered
  runtime `configuration::set` changes. The stored value now takes
  precedence once it exists, matching the documented contract. If a
  deployment relied on file-wins-on-restart, apply file edits with
  `configuration::set` (or clear the stored value) instead.

## 0.10.0

### Breaking

- **`coder::*` error codes renumbered to align with the `S2xx` scheme** —
  equal digits now mean the same failure class on both surfaces:
  already-exists `C217` → `C213`; too-large `C213` → `C218`;
  outside-session `C218` → `C220`. The approval-gate's jail-scope
  allowlist (`C218` → `C220`) ships in the same release wave; a stale
  approval-gate will not prompt on coder session-escapes until upgraded.
- **`shell::fs::*` existence redaction unified with coder's** —
  permission-denied, protected-glob, and `fs.denylist_paths` rejections
  fold into `S211` with the single "not found or not accessible" wording
  (previously `S215`). `S215` is now exclusively a jail-confinement
  escape. This closes an existence-probing side channel.

### Changed

- **`coder::*` follows the deny-only policy when unjailed (MOT-4099)** —
  with `fs.allow_unjailed: true` and empty `fs.host_roots`, coder accepts
  absolute paths anywhere on the host; the cwd + `/tmp` fallback roots
  only anchor relative paths, and the harness-stamped working directory
  is trusted as the anchor under both filesystem boundaries (matching
  `shell::exec`'s cwd contract). `fs.denylist_paths` now applies to
  `coder::*` in every mode (redacted `C211`). Jailed deployments are
  unchanged; the `workspace` boundary keeps session scoping so the
  folder-approval flow still triggers.
- **Unjailed `shell::fs::*` now enforces `code.non_accessible_globs`** —
  previously the glob check silently skipped paths outside every
  configured root, leaving secrets unprotected in unjailed mode.
- `coder::info` reports the effective access `mode` (`jailed` |
  `unjailed`).

### Migration

- Update any consumer branching on `C213`/`C217`/`C218` to the new
  numbers (`C218`/`C213`/`C220` respectively).
- Update any consumer that distinguished `S215` permission/denylist
  rejections from `S211` not-found — both are now `S211` by design.

## 0.8.0

Deny-only, permissive-first policy across the board: the shell no longer
carries a command allowlist, the fs jail is opt-in rather than defaulted on,
and the per-call `env` override on `shell::exec`/`exec_bg` is gated only by
the hardcoded dangerous-key denylist. Allow/ask policy (which commands need
a human) lives in the approval-gate; the sandbox backend is the real
security boundary for untrusted exec.

### Breaking
- **`allowlist` is removed.** Any config still carrying the key — including
  the inert `allowlist: []` written by older seeds — is rejected at parse
  with a migration hint. Rewrite the stored value via `configuration::set`
  (id: `shell`) without the key. There is no replacement: to gate commands,
  add approval-gate rules.
- **The planted-binary guard is removed with it.** Command paths (including
  files inside the writable fs jail, e.g. your own build output) now
  execute. The guard existed solely to prevent allowlist bypass; with no
  allowlist, running a planted file grants nothing `sh -c` doesn't already
  grant.
- **The shipped default is unjailed.** `config.yaml`/`seed_default()` now set
  `fs.allow_unjailed: true` with empty `fs.host_roots`: `shell::fs::*` and
  `shell::exec`'s per-call `cwd` operate against the real filesystem,
  confined only by `fs.denylist_paths` — matching `shell::exec` itself,
  which has never been confinement-based. `coder::*` is unaffected: it falls
  back to its own default roots (engine workspace cwd + `/tmp`) whenever
  `fs.host_roots` is empty, regardless of `fs.allow_unjailed`. This only
  affects a fresh, zero-config install or a stored config that gets nulled —
  an existing deployment with an explicit `fs.host_roots` keeps it; the
  stored value always wins over the seed.
- **The per-call `env` override on `shell::exec`/`exec_bg` is deny-only.**
  `env.allow` no longer gates which keys a caller may set per call — a key
  is now permitted UNLESS it's an exec-hijacking key (`PATH`, `IFS`, `HOME`,
  `LD_*`/`DYLD_*`, interpreter startup keys, ...), rejected unconditionally
  regardless of any config. `env.allow` keeps its other job unchanged:
  which vars get forwarded from the worker's own environment when
  `env.inherit` is false. This is a pure widening (nothing that worked
  before now fails) — no stored config needs a rewrite. There is no
  replacement for restricting per-call env keys further; use approval-gate
  rules if you need that.

### Migration
```yaml
# Rewrite the stored `shell` config to drop `allowlist` (any value,
# including `[]`) — there is no replacement key.
```
- A stored configuration value (id `shell`) still carrying `allowlist` makes
  the worker fail closed at boot with the hint above. Rewrite it via
  `configuration::set` without the key (see
  [README's Upgrading to 0.8.0](README.md#upgrading-to-080) for a runnable
  example).
- If you want to keep the pre-0.8.0 jailed-to-`/tmp` behavior instead of the
  new unjailed default, set `fs.host_roots: [/tmp]` explicitly — a fresh
  install with no config file at all now boots unjailed.
- **Order matters** for the `allowlist` removal, same as 0.7.0: deploy the
  0.8.0 binary FIRST, then rewrite the stored value. Writing the new shape
  while an older worker is still running makes it hot-reload a config it
  doesn't understand.

## 0.7.0

Environment-variable DX overhaul: one consolidated `env` config block, a
self-documenting config schema, and a discoverable operator surface for the
binary itself.

### Breaking
- **`inherit_env` and `allowed_env` are replaced by a nested `env` block**
  (`env.inherit`, `env.allow`) — no legacy aliases. The old top-level keys are
  **rejected at parse** with a migration hint naming the new keys. This is
  deliberate fail-closed behavior: serde ignores unknown fields, so accepting
  the old shape would silently boot with `env.inherit false` and stop
  forwarding the worker's environment to children.
- **`fs.host_root` (the 0.6.x single-root alias) is removed** — use
  `fs.host_roots` (one-entry list). Like the env keys it is **rejected at
  parse** with a migration hint (`fs.host_root` -> `fs.host_roots`); serde
  would otherwise ignore the stale key and the worker would see no jail
  configured at all.
- **`code.base_path` and `code.base_paths` are removed from the schema and
  REJECTED at parse.** They were inert even before removal — the code
  resolver has always taken its roots from `fs.host_roots` (one jail
  config) — but this is a hard migration: "never had an effect" is not an
  exception. A stored value still carrying either fails closed with a hint
  naming both keys, same as every other removed key.
- **The one-shot coder→shell config migration is removed**
  (`migrate_legacy_coder`), and the hidden `migrated_from_coder` marker
  field is REJECTED at parse, not silently tolerated. 0.7.0 no longer folds
  a legacy standalone-`coder` configuration entry into the `shell` value at
  boot, and boot no longer probes `configuration::get` for a `coder` entry
  — which also removes the boot-time "configuration 'coder' not found" WARN
  retries. Two distinct upgrade scenarios:
  - An install that ALREADY has a `shell` entry (it went through the fold
    under 0.6.x, so that entry carries `migrated_from_coder: true`) now
    fails closed at 0.7.0 boot with a migration hint, instead of silently
    parsing past the marker.
  - An install with ONLY a standalone `coder` entry and NO `shell` entry at
    all has nothing to reject — `register_config` still seeds the generic
    permissive `/tmp` dev default for `shell`, silently, because there is no
    stored `shell` value to fail closed on. Boot 0.6.x once first (it
    performs the fold and writes the `shell` entry) before upgrading to
    0.7.0 to avoid this.

### Added
- `--version` prints the worker version.
- `--url` is documented in `--help`, including the `III_URL` env var binding.
- Pre-connect reachability probe: when the engine is unreachable at boot, one
  ERROR names the URL and the fix (`is the iii engine running? Set --url or
  III_URL...`) before the SDK's silent 2s-backoff retry loop takes over. The
  worker still never exits.
- Every operator-visible config field (including the nested `env`, `fs`, and
  `sandbox` blocks) now carries a schema description, so the console
  configuration UI documents each knob inline. Pinned by a unit test.
- A `## Running` README section documents the binary's full operator surface
  (`--config`, `--url`/`III_URL`, `--version`, `RUST_LOG`).

### Changed (shipped seed / defaults review)
- **Command-shaped denylist patterns are anchored to argv[0]**
  (`^(\S*/)?mkfs|dd|shutdown|reboot`): they fire when the tool IS the command,
  not when the word appears in an argument — `grep -rn shutdown src/` and
  `rg "dd if=" docs/` are no longer rejected. Argument-shaped patterns
  (`rm -rf /`, the fork bomb, `/etc/shadow`) stay unanchored. Stacks that
  rewrite their stored value by hand should adopt the anchored forms too.
- The denylist rejection message now says it is an advisory tripwire and to
  rephrase the command, so agents stop retrying verbatim.
- The seed uses the multi-root jail form (`fs.host_roots: [/tmp]`) — the
  singular `fs.host_root` was then removed outright (see Breaking).
- Seed `default_timeout_ms` raised 10s → 30s: the seed raises
  `max_timeout_ms` to 120s so real builds survive; callers omitting
  `timeout_ms` shouldn't be reaped at 10s on the same workload. The CODE
  default is unchanged (10s).
- `fs.max_read_bytes`/`fs.max_write_bytes` descriptions now explain why the
  code default is unlimited (reads/writes stream in chunks; the cap bounds
  caller cost, not worker memory), and the seed comments say
  `fs.denylist_paths` is defense in depth (unreachable anyway while jailed).
- Every `code.*` (CoderConfig) budget field now carries a schema description;
  the schema test covers all nested definitions, not just the top level.

### Fixed (pre-landing review)
- **Seed-file parse failures now fail closed.** A `--config` file that EXISTS
  but fails to parse (e.g. still carries the removed 0.6.x keys) aborts boot
  instead of warning and silently seeding the permissive built-in default in
  its place — that fallback would have handed a fresh registration an open
  allowlist and full env forwarding instead of the operator's intended
  policy. A genuinely MISSING file still falls through gracefully.
- **Hot-reload no longer retry-storms on an unparseable stored value.**
  Previously, a stored config carrying removed keys failed inside the fetch
  step and was misclassified as a *transient* error (dispatcher retries
  forever against bytes that can never parse). It is now classified as
  `Rejected` — the same treatment as an unbuildable-but-parseable config:
  keep last-good, ack (no storm), and record the rejection for
  `shell::config-status`.
- **`env.allow` half-migration is rejected.** `EnvConfig` now denies unknown
  fields, so nesting the OLD key names under the new block (e.g.
  `env: { inherit_env: true }`) fails closed instead of silently falling back
  to the wider default `allow` list.
- **Command-shaped denylist patterns tolerate a wrapper prefix**
  (`sudo`, `doas`, `nohup`, `env`, `timeout [duration]`, optionally
  path-qualified): `sudo shutdown -h now` trips the tripwire again — the
  argv[0]-anchoring in the first pass of this release had dropped that case,
  arguably the most likely accidental invocation for commands that normally
  require root.
- **The removed-key check found and fixed its own bug during consolidation**:
  merging the top-level and nested-`fs` checks into one function surfaced
  that the original used `.any()`, which short-circuits — a config carrying
  BOTH `inherit_env` and `allowed_env` only ever named the first in its error.
  Every removed key present is now named in one pass.
- **The boot-time reachability probe runs detached** so its DNS resolution
  (unbounded — system resolver) and 2s-per-address TCP connect attempts can
  never delay startup, and it logs host:port rather than the raw URL (a
  `wss://user:pass@host` URL could otherwise leak credentials to the log).
- **A half-migrated `env` block now gets the same migration hint as every
  other removed key.** Nesting the OLD field names under the NEW `env:`
  block (e.g. `env: { inherit_env: true }`) previously hit `EnvConfig`'s
  generic `deny_unknown_fields` serde error with no guidance; it now names
  the key and points at `env.inherit`/`env.allow` like the other rejections.
- **The anchored denylist wrapper tolerance is now case-insensitive and
  handles `env`'s idiomatic `KEY=VALUE...` form.** `SUDO shutdown -h now`
  and `env FOO=bar shutdown -h now` (env's actual common usage — bare
  `env cmd` was covered, `env KEY=VAL cmd` was not) now trip the tripwire;
  previously both silently bypassed it, undermining the wrapper-tolerance
  feature's own stated purpose for its most-used wrapper.
- **Fixed a flaky test**: two tests that mutate process-wide environment
  state (`std::env::set_var`) could race on separate `cargo test` threads
  within the same binary, producing an intermittent, environment-dependent
  failure. Both now serialize on a shared test-only mutex.

### Migration
```yaml
# 0.6.x                                # 0.7.0
inherit_env: true                      env:
allowed_env: [PATH, HOME, LANG]          inherit: true
                                         allow: [PATH, HOME, LANG]
```
- A stored configuration value (id `shell`) still carrying the old keys makes
  the worker fail closed at boot with the hint above. Rewrite it via
  `configuration::set` with the nested shape.
- **Order matters**: deploy the 0.7.0 binary FIRST, then rewrite the stored
  value. Writing the new shape while 0.6.x is still running makes the old
  worker hot-reload it, ignore the unknown `env` block, and silently stop
  forwarding env until restart.

## 0.6.0

The standalone `coder` worker is folded into `shell`. There is now ONE worker,
ONE config, and ONE jail for both command execution and code-file editing.

### Added
- The `coder::*` code surface (`info`, `read-file`, `search`, `list-folder`,
  `tree`, `create-file`, `update-file`, `delete-file`, `move`) is served by the
  shell worker, over the same jail as `shell::fs::*`. Function ids and `C2xx`
  error codes are unchanged.
- **Multi-root jail:** `fs.host_roots` (a list). Relative paths anchor at the
  primary (first) root; absolute paths are accepted inside any root.
- **Unified protected paths:** `code.non_accessible_globs` is honored by BOTH
  surfaces — the code functions show-but-lock (`C211`), `shell::fs::*`
  hard-rejects (`S215`) — so secrets are declared once. `fs.denylist_paths`
  (absolute-prefix) remains as a separate hard layer.
- The exec allowlist guard now rejects a command path inside ANY writable root.

### Changed
- The unbounded code read/scan handlers (`tree`, `search`, `list-folder`,
  `read-file`) run off the executor via `spawn_blocking`.
- Agent prompts route code-file work through `coder::*` **on the shell worker**
  (no separate registry install).

### Migration
- `iii worker add shell` now brings the whole surface; the standalone `coder`
  worker is retired. Configure the folded code surface directly under `shell`.
- After deploying, run `iii worker restart shell` (the source watcher does not
  always restart the VM process).
