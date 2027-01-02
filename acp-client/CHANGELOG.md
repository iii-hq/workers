# Changelog

## Unreleased

acp-client no longer runs Claude Code. Claude Code is now the `claude-code`
Chat harness of the [provider-claude-code](https://github.com/iii-hq/workers/tree/main/provider-claude-code) worker.

### Added

- **Agents are told how to write to another conversation's agent**
  (`harness::tell`, `harness::peers`). Needs a harness that has them.

### Changed

- **A question waits for the person, and an "always" is never chosen for them.**
  With `"auto_allow": true`, and in a chat on Full, three kinds
  of request now show a card: one whose only way to allow is `allow_always`,
  a question an agent sends as a permission request, and what an MCP server
  asks through Codex, a form with no fields (a yes or no) or a link. Every
  other approval is still allowed at once, with the first `allow_once` option.
  - **A chat nobody watches can now wait at a card where it went on before.**
    If you set `"auto_allow": true` for such chats, look in on them, or stop
    the turn. Between turns, when no card can open, these requests are
    cancelled with a notice.
  - **In every chat, a question with 5 to 12 choices gets a card with all of
    them.** Before, only the first of each kind was kept, and with one kind the
    question was declined. With more than 12 it is declined with a notice.
  - The card of such a form or link shows the server's whole message and the
    whole address. **In every chat, one that can't be shown whole is now declined
    with a notice:** a message or an address longer than 2,048 characters, an
    address with a space or characters outside plain ASCII, or a link with none.
  - The cards of these questions, forms and links have no "Something else" row:
    what was typed there never reached the agent.
- **Agents ask by default: a permission request follows the chat's permission
  mode.** With no `auto_allow` in the entry, an agent's permission request
  was allowed with no card in every chat. It is now allowed only in a chat on
  Full, and shows a card on Manual and Auto, or when approval-gate is not
  installed or does not answer.
  - **If you relied on the old default,** set `"auto_allow": true` (Settings,
    ACP agents, Permission requests: "Allow every request"), or put the chat
    on Full. Without that, a chat nobody watches, such as a delegated one,
    waits at its first permission request until someone answers the card.
  - `true`, `"edits"` and `false` count as before, except for the requests in
    the entry above, and win over the chat's mode. A mode picked in the agent's
    own list still makes that chat ask.
  - The new value `"chat"` is the default written out. An acp-client from
    before it doesn't take it: remove it before you go back.
  - The options view's `auto_allow_level` can be `"chat"`.
  - An ADE from before this change shows a missing `auto_allow` as "Allow
    every request" in the form, though it no longer does that.
- **The chat's permission mode sets Codex's own mode.** Codex starts in Auto
  review, where a second model decides and no card shows. With no
  `auto_allow` in the entry, a chat on Manual now runs it in Workspace access,
  where it asks before it writes outside the chat's folder or uses the
  network, a chat on Auto in Auto review, and a chat on Full in the mode it
  started in. So a Codex chat nobody watches, such as a delegated one, waits
  for a card at its first use of the network, `iii call` included. A mode
  picked in Codex's Mode list, a `mode` in its entry and an `auto_allow`
  written out leave its mode alone, and so does an engine without
  approval-gate. If approval-gate goes away, a chat whose mode it had set
  counts as Manual. Other agents
  keep their own mode. The options view has a new `mode_follows`, and
  `harness::describe` a capability of that name for new chats.
- **OpenCode asks in a chat on Manual or Auto.** It allowed nearly everything
  unless its own settings said otherwise. With no `auto_allow` in the entry,
  such a chat now starts it with rules that ask before a file change, a
  command, a web address and a tool of an MCP server. What your settings
  refuse stays refused, and nothing is written to them. The worker checks that
  OpenCode goes by these rules: if it doesn't, the message fails and says why.
  A chat nobody watches, such as a delegated one, waits at the first card. In
  such a chat the sub-agents of OpenCode 1, and commands like `/review`,
  change no file and run no command, since their questions reach nobody.
  OpenCode before 1.15 needs an update, or a chat on Full. A chat on Full, an `auto_allow` written out and an
  `OPENCODE_CONFIG_CONTENT` in the entry's `env` leave its rules alone. The
  options view has a new `rules_follow`.
- **pi asks before its tools run, with nothing to set up.** pi has no approval
  mode, and the README had an extension to save by hand. The worker now starts
  pi with one of its own wherever a permission request would show as a card:
  by default in a chat on Manual or Auto, and with `"auto_allow"` `false` or
  `"edits"` in every chat. A chat nobody watches, such as a delegated one,
  waits at the first card. If you saved `iii-approval.ts`, delete it, or each
  call asks twice.
- **The chat's permission mode sets Kiro's Autopilot and fx's mode too,** by the same rules. Where Kiro has Autopilot, on its version 3
  engine, it is off on Manual and Auto, where Kiro should
  ask more often; on Full it is as it started. Not checked with the real Kiro:
  its documentation says so, and the tests use a scripted agent. fx asks on Manual, and on Auto keeps
  `ask` or `code` (its automatic review), whichever it started in. **If nobody
  watches such a Kiro chat, it can wait at a card.** An agent of any other
  name with a switch like Autopilot follows the chat with it as well. fx from
  0.0.14 on starts in the mode the chat needs, `ask` on Manual, and keeps its own
  on Auto unless that is `full-access`. Nothing of it is saved in fx.
- **A permission request that needs a card while one is open waits for its
  own.** It was declined with a notice before, so an agent that asks for
  several tools at once lost all but the first.

### Added

- **Kiro's sub-agents have their own sessions and cards.** On its version 3
  engine, what a sub-agent says and does goes to a session of its own under
  the conversation, and the conversation shows a card with its reply, as for
  Codex, OpenCode and Antigravity. Text that names no sub-agent the worker
  knows stays in the conversation.
- **`/compact` compacts a Kiro session.** On its version 3 engine the message
  runs Kiro's own call, and a line in the chat says it was done or why it
  failed. `/compact` with more text goes to Kiro as a message, as before.
- **A permission card says what the agent wants to do.** Some agents ask with
  the bare name of a tool, such as Kiro's "Write File" and "bash" from an
  OpenCode before 1.17. The card now adds the command, the files or the
  address from the agent's own tool call, and a folder that isn't the chat's:
  "bash: npm test (folder: /tmp)". Line breaks and hidden characters show.
- **Each model says which options it has.** A row of
  `acp-<agent>::harness::models` has `option_descriptors`: the effort with
  every level the agent lists, `max` included, the agent's other options, and
  its modes. A fast mode is `fastMode` there, as in the other harnesses, and
  its row in the chat's options says so (`model_option`); `options::get`, `set`
  and `reset` take the `model` whose options are meant. They are the options of that model, as far as a session was in it;
  Codex's probe looks at each of its models once.
- **The list of models shows the context window of each model a chat ran on.**
  It was known only for the model the agent starts with. A model nobody used
  yet still shows none.
- **A turn takes `model_options`** (`[{id, value}]`), which win over
  `thinking_level` and go to the same record as `options::set`: the newer pick
  wins, a queued message counting when it starts. A value the model does not have fails the turn with the choices, and an
  option it does not have is ignored with a notice. A mode is not taken this
  way and fails the turn: `options::set` alone sets it. An older client's exact
  effort comes as `reasoning_effort`; other turns without `model_options` run as
  before.
- **Every effort level an agent lists.** `reasoning_efforts` and the default
  level of `acp-<agent>::harness::models` have each level with the agent's own
  words and in its order, such as Codex's `max`, `ultra` and `persistent`; only
  those `thinking_level` has a word for were there. A chat that moves to a
  model without its level runs at that model's default, with a notice, and no
  longer fails. The levels `thinking_level` has no word for need a harness that
  hands on `model_options` or `reasoning_effort`. At `persistent` Codex goes on
  by itself for hours and may sleep up to 12 of them without a word, so a turn
  there is not stopped for its silence before that.
- **The agents of the public ACP registry can be looked through.**
  `acp-client::registry::list` searches the list, and
  `acp-client::registry::show` tells what installing one agent would bring
  onto this computer: address, size, checksum, folder, command and variables,
  with a fingerprint of all of it. Neither installs anything.
- **An agent of the registry can be installed, updated, taken back and
  removed.** `acp-client::registry::install` brings exactly what the person
  said yes to: another checksum or address ends it. It is started once, on a
  Mac only after a second yes when nobody signed it, and chats can use it
  once the person has seen it. Updates are off by default. Before each start
  its files are compared with what was installed.
  How an install goes on is told through `acp-client::registry::on-changed`,
  and each version keeps from which connection the yes to it came.
- **Update by itself** lets one installed agent take a newer release while
  idle, after three days with the same checksum. Going back or a failed
  first start turns it off. This works for downloads and npm packages.
- **Agents of the registry that come from npm can be installed too.** The
  page is made of npm's own list of all packages and their checksums, and
  that list is what gets installed, but for optional packages for other
  systems. npm runs none of their scripts, sees none
  of the person's settings, and reaches only its public registry.
- **iii keeps the key of an agent of its own that needs one.** Sign in shows
  the maker's link, and the key it gives goes to the `secrets` worker, for
  acp-client alone. Without that worker the sign-in says to add it. Sign out
  deletes the key, and its answer has a `note` for the person.
- **Values and headers stay out of the logs.** With `RUST_LOG` at `debug` or
  `trace` the libraries for the engine's and the registry's connections print
  whole messages. They stay at `info` now, whatever it says.
- **iii can have agents of its own whose maker has a library instead of a
  program.** The library comes from npm once the person said yes to its page,
  like any agent from npm, and is no part of iii. A program that comes with
  the worker loads it. With no Node or an older one than it needs, the page
  says so and nothing is downloaded. The first is
  Grok Build (Cursor), through Cursor's `@cursor/sdk`: it runs on the person's
  own Cursor account, which it says before the first message, only in chats on
  Full, offers the models and options of that account, and takes pictures.
  It tells a spent allowance from a temporary rate limit and shows the reset
  time when Cursor supplies one. The program for it is in `cursor/`.
  Grok Build loads Cursor settings for the user, team and organization.
  It leaves out project settings and loads no plugins. The agent cannot
  switch itself into or out of Plan mode. When model options conflict, the one
  just picked stays and the others move to the nearest available values.
  Pictures Grok Build generates appear on the tool card for PNG, JPEG,
  WebP and GIF files up to 11 MiB in Cursor's project assets folder.
- **What to know before the first message.** An agent the worker knows can
  describe a `notice`, such as whose account pays for it, and `full_only`,
  for one that can't ask before a step. The console shows both before
  anything is sent. Grok Build (Cursor) has both.
- **fx takes no message where it would ask less than the chat shows,** should it
  be in such a mode in spite of the one it was started in.
- **fx is found when it is installed,** as `fx acp`. Its chats show its models,
  and the service they come from as an option of its own.
- **Ten more agents can be turned on when they are installed:** Amp, Bob, Cortex
  Code, fast-agent, GitLab Duo, Minion Code, Muse Code, Poolside, siGit Code and
  VT Code, each with the command its entry in the ACP registry names (siGit with
  the `--acp` its documentation asks for). They stay off by themselves, because
  nobody has seen yet that they ask before they act. `acp-client::agents::list`
  names the ones it found under `off`, and
  `"agents": {"<key>": {"disabled": false}}` turns one on.
- **A chat says when its agent wasn't checked for asking first.** On Manual and
  Auto it gets one line, once, for each known agent whose real program we haven't
  seen ask, for each one installed from the public list that isn't known by its
  program, and for omp, which asks before only some of what it does. The
  README's table of agents says it for each.
- **pi installed from the public list asks like the pi found on the computer.** Its
  adapter comes from npm and starts through a script, so the worker goes by the
  package the installer wrote down.
- **An `iii call` from an agent's shell says whose conversation it is for.** Some
  functions take the caller's own conversation and say so in their metadata
  (`caller_session_field`), such as `kanban`'s writes: the agent no longer has
  to remember to give it. The worker puts it in `III_CALL_DEFAULTS`, which `iii
  call` reads since iii 0.27, with the defaults in the entry's own `env`. A
  call that says another conversation still says that one. An entry with
  `"III_CALL_DEFAULTS": ""` in its `env` gets none.
- **Codex holds a conversation to its limits** (chat-harnesses Part 9). Where the
  harness says a conversation asks the person first (`limited`), the built-in
  `codex` runs in `workspace-write` or `read-only`, where a command has no network;
  a request to run one that calls iii goes to the harness, which allows it, refuses
  it or has the person asked, `auto_allow` allows nothing, and no card has an "always"
  of the agent's own. A yes holds for one command, so a request for access for a whole
  turn is refused. A turn whose commands would not know their engine, or whose message
  is a command no person wrote, fails and says why. The description of that built-in
  declares `limits`; no other agent's does. While a rule of the
  person's own (`~/.codex/rules`, the project's, the machine's) lets `iii`, or a
  program that runs anything, out of the sandbox with no request, it doesn't:
  `limits_detail` names the rule and its file, and a turn fails with the same words
  unless the person knows (`unheld`).
- **The agents' descriptions say that a file's name in the sentence is read**
  (`capabilities.attachment_mentions`), so an app can write
  `@attachment(id="…")` where the person put the file.
- **What a client says of a conversation** (`instructions` of a turn) ends the note
  on iii. The description declares `instructions` where the agent gets that note.
- **What was said aloud in a conversation** (`said` of a turn and of a steer) is a
  block of its own after the person's message, for every agent. The description
  declares `said`.
- **Files in a reply open on a click.** The note on iii asks for each file a
  reply names as a link to its absolute path, with the line, as
  `[retry.ts:47](/abs/path/retry.ts:47)`. The console opens that without
  asking which folder it is in.
- **Agents link the chats they name.** The note on iii says to write
  `@session(id="…")` for another chat, which the console draws as its title and
  opens on a click.
- **The conversation takes the name the agent gives it.** The title of a
  `session_info_update` goes to the harness (`harness::agent-named`),
  during a turn, between turns and on a resume. An agent that advertises
  `sessionCapabilities.systemPrompt`, as Codex does, gets the note on iii
  there and no longer in front of the first message, which Codex names the
  session after.
- **pi without its adapter installed.** With `pi` and `npx` on the agent PATH
  and no `pi-acp`, the worker runs the adapter through `npx`, as it does for
  Codex: `npx --prefix=<prefix> -y pi-acp@0.0.36`. npm downloads that
  community package at the first start, with no question asked. With `pi`
  and neither `pi-acp` nor `npx`, pi shows as `soon`, with a `detail` that
  says to install the adapter. pi did not show without `pi-acp` before.
  Through `npx` the adapter is told which `pi` to run: the file the worker
  found. An entry that runs a fork of the adapter under a scope, such as
  `@you/pi-acp@1.0.0`, hides the built-in as `pi-acp` does. To
  avoid the download, install `pi-acp`, set
  `"agents": {"pi": {"disabled": true}}`, or set `"auto_detect": false`.
- **Codex runs on its accounts** (harness-hub W8). The built-in `codex`
  describes `account_family: "codex"`; a turn's `account` (as the harness
  resolved it: the conversation's choice, its project's pin, else the
  default) is placed in the folder provider-openai-codex names
  (`provider::openai-codex::accounts::home`), and `codex-acp` starts with
  that `CODEX_HOME`. Another account is another process; a conversation that
  moves account starts a new agent session there with the earlier messages
  as text, as Codex finds no session of another folder. The account in use
  goes to `metadata.account_in_use`: on Codex's own folder, the built-in
  account (`default`), never `global`. A chosen account that can't be placed
  fails the turn in words, never runs on `~/.codex`; one that isn't signed in
  says so by name and leaves Codex's state alone. The default account runs
  on Codex's own folder, with a notice, when the harness found no owner
  (`source: "fallback"`) or provider-openai-codex names no folders; an owner
  that doesn't answer fails the turn as retryable
  (`failure {code: "harness.accounts_unavailable", retryable: true}`). A
  turn that ran on another account than its own says which in its reports
  (`account {id, why}`). A turn on an added account leaves Codex's own
  sign-in state alone; `account_in_use` writes land in order, and your own
  `codex` entry in the built-in's place clears it. Turns with no `account`
  run as before.
- **A question card for a form with a text, a number, a yes or no, or a long list.** An
  agent's form (an ACP form elicitation) of up to four fields now shows as a question card
  when its fields are choices of 2 to 12 options (it was 4), yes or no boxes, texts and
  numbers; before, any field but a choice of 2 to 4 options left the question unanswered, and
  an agent such as omp ended its turn there. The person types the answer to a text or a
  number. What a field does not take (not a number, outside its bounds, a text outside its
  length limits) opens the card again with a line that says so, and the agent's question
  waits on. A text or number field and a list of more than four options need a harness
  worker that takes them; an older one refuses the card and the question is answered
  `cancel` with its notice, as before.

- **A level between allowing everything and asking for everything.**
  `"auto_allow": "edits"` allows an agent's reads, and its file changes
  inside the chat's folder, with no card, and shows a card for each command
  and for everything else. The worker decides from the request: the tool
  call's kind, and the paths it names, with those the agent named for the
  same call before, resolved on disk so that `..` and symbolic links count. A change of the folder itself, with a path
  outside it, with no path, or inside `.git` or a repository's own folder
  under another name gets a card, and so does a change of a file with a
  second name (a hard link, on Linux and macOS), of a link outside the
  folder that leads into it, and a request that offers no `allow_once`
  option. The folder is the one the agent's process started in: while it is
  renamed away or another folder has its path (seen on Linux and macOS;
  elsewhere only a missing folder is), each file change gets a card. At this
  level a turn starts the agent again when the chat's folder leads elsewhere
  than where its process started. A chat where a mode was picked still asks for every request.
  `true` and `false` keep their meaning, and any other value still reads as
  `false`. The options view has a new `auto_allow_level`: `true`, `"edits"`
  or `false`. Its `auto_allow` stays a boolean, true for `"edits"` too, so
  an older ADE never shows that level as asking for every request.
- **omp (oh-my-pi) is a built-in agent.** With `omp` on the agent PATH the
  worker makes the Chat harness `acp-omp`, which runs `omp acp`. After this
  update a computer that has `omp` there gets the new harness, and omp is
  started once for its probe. See the README's omp section for sign-in,
  approvals and what its questions can show.
- **A message sent while Kiro, fx or Antigravity works can join the running
  turn.** This takes Kiro's engine 3, fx with steering or
  Antigravity 1.5.0 or newer. A message with files or a slash command still
  waits for the next turn. A message that reaches fx too late starts the
  next prompt once.
- **Antigravity's used-up usage limit shows as one.** The turn fails with
  "Antigravity's usage limit is reached." and the time it resets, when
  Antigravity recorded that, and the harness gets both as `llm.usage_limit` with
  `resets_at_ms`. For the time the worker reads Antigravity's own database of the
  conversation, read-only; without it the sentence names no time. An error there
  that is another one fails the turn with the server's sentence instead.
- **Antigravity's steps show as one checklist.** Each `update_steps` call
  updates the plan in the chat. An unfamiliar input stays a tool card.
- **A name for a delegated task.** `acp-<agent>::task` takes `display`
  (`name`, `icon`, `color`), as `harness::spawn` does. Without a name, the
  child session is named by the start of its task; it had no title before.
- **The sub-agents of agents without the capability.** An agent that shows a
  sub-agent only as a tool call, OpenCode's `task` or Antigravity's
  `invoke_subagent`, gets the same session and `agent::subagent` card as one
  that reports its sub-agents, with the sub-agent's name and task. It was an
  ordinary tool call before, and no sub-agent showed in the sidebar or the
  context pane. OpenCode sends the reply too, and nothing of what the
  sub-agent does meanwhile. Antigravity sends no reply, and some of the
  sub-agent's own calls, which go to its transcript when no other sub-agent
  could have made them.
- **Sign in to an agent, and out of it, from the app.** The rows of
  `acp-client::agents::list` carry `can_sign_in` and `can_sign_out`, and the
  internal functions `acp-client::sign_in::start`, `::choose`, `::status`,
  `::input`, `::cancel` and `acp-client::sign_out` run the agent's own
  sign-in, through a link with its code, the agent's browser page, or on
  Linux and macOS the agent's own sign-in command in a terminal that the app
  shows, and its sign-out. Both end in a probe. A chat's kept agent process
  from before a sign-in or sign-out is replaced at the next message. What a
  signed-out agent's row and chat say points to that harness's settings when the
  sign-in can run there. See "Signing in and out from the app" in the README.
- **ACP version 2 for the built-in Codex.** The worker offers version 2 to
  the `codex` built-in and speaks version 1 with every other agent and with
  your own entries. An adapter that refuses version 2 is started again on
  version 1, and the refusal is remembered until the agent answers version 2.
  The new setting `protocol_v2` (default `true`) turns it off. Codex's
  notices (a config warning, a model reroute, a hook that blocked the
  prompt) show as notice lines in the transcript.
- **Messages that join a running Codex turn.** The harness function
  `acp-<key>::harness::steer` hands a plain-text message to the running
  turn, and `describe` says `"steer": true` for such an agent. A message
  with files or a slash command, or one sent while the turn runs a slash
  command, waits for the turn, as before. A message sent into a running
  Codex turn is written to the transcript before Codex gets it, so Codex's
  reply no longer shows above it.
- On version 2, a Codex turn ends when Codex reports it idle, command output
  shows in the tool card, permission cards ask Codex's own question and say
  why, and continuing a session with its earlier messages replays them
  through `session/resume`. A Codex whose latest notice, after the probe
  asked, says it is signed out is shown as needing sign-in.
- **`/compact` for agents that have it.** `describe` says `"compact": true`
  when the agent lists a command named `compact`. The message goes to the
  agent as it is, and the earlier messages a new agent session is owed wait
  for the next message, as for any slash command.
- **Compaction notices.** When the agent compacts the conversation, the
  transcript gets one notice line as the compaction ends, saying it was
  done or why it failed, also in a sub-agent's transcript. A `/compact`
  that the agent runs without a word no longer gets the empty-turn line.
- **Notices from version 1 agents.** Version 1 agents are told the worker
  takes notices and compaction updates, so their notices now show as lines
  in the transcript, cut to 300 characters. One sent while a session loads
  or resumes on version 1 is not written, as it may be replayed history. A
  turn in which the agent sent only a notice no longer also gets the
  empty-turn line.
- **Why a turn ended early.** A turn the agent ended because it refused the
  request, hit the token limit or hit its limit of model requests ends with a
  notice line that says which. Before, it looked like any other end.
- **The probe deletes its session.** After it closes the empty session it
  opened to learn the agent's options, the probe deletes it when the agent
  can delete sessions, so it no longer stays in the agent's history. A
  failed or slow delete does not change the probe's result.
- **A mode and options per chat.** Each agent registers the internal
  functions `acp-<key>::harness::options::get`, `::set`, `::reset` and
  `::on-changed`, which keep the agent's mode and its other options for one
  chat, in state scope `acp_client_options`. A turn sets the chat's values,
  else the entry's `mode`. A mode picked in a chat wins over `auto_allow`
  there: its permission requests show as cards, and between turns they are
  answered `cancelled` with a notice line. `harness::release` empties the
  chat's options and tells the windows, and a message sent into a running
  Codex turn after a change of them waits for the next turn. See "Options in
  a chat" in the README.
- **pi as a built-in agent.** With `pi-acp`, the community ACP adapter for
  the pi coding agent, on the agent PATH, the worker adds the agent `pi`
  (harness `acp-pi`) with no entry. It needs `pi` on the agent PATH too, and
  it signs in from Settings ›
  Harnesses through pi's own `/login`. pi has no approvals of its own; the
  worker makes it ask (see "pi asks before its tools run" above). An entry
  with the key `pi` replaces it. An entry under another key whose command is
  `pi-acp` hides it. A run through `npx` is not recognized.

### Removed

- **The `claude` built-in** (`acp-claude`), with its `npx` fallback that
  downloaded `@agentclientprotocol/claude-agent-acp`. The other built-ins are
  unchanged; Codex keeps its own `npx` fallback.
- **Background shells and monitors.** The functions
  `acp-client::background::list`, `read`, `stop` and `on-changed` are gone,
  with the state scopes `acp-client::background` and
  `acp-client::background-epoch`. They followed what only Claude Code's
  adapter sends (`_meta.claudeCode`, its tasks folder, `_session/steering`).
  Rows already in those scopes stay where they are and are no longer read.
- **The idle hold for background items.** An agent process now stops after
  `idle_timeout_s` with none of its sub-agents working; a shell the agent left
  running no longer keeps it up.

### Changed

- **The agent reads a file's name where the message has it.** The sentence had
  the file's path in that place. Now it has the name, as the person sees it
  (`compare report.pdf with login.png`), and the list below says which path each
  name is. With more than one picture, each comes behind its name, for agents
  that take pictures. The prompt of a message without such a file is the same as
  before.
- **Antigravity no longer updates itself when the worker starts it.** Kiro's
  updater stays off for probes and session lists, which can interrupt an
  install. An entry's `env` can override both defaults.
- **Attached files of up to 200 MiB.** A file comes from session-manager in
  pieces of 8 MiB, straight to the disk, and is checked against its size and
  SHA-256; it was asked for whole, which one message carries up to 47 MiB. A
  piece that fails is asked for twice more, and a session-manager that does not
  answer holds a message up for a minute in all. When the disk is full, the list
  of files says so and no part of the file stays. The uploads folder now keeps
  1 GiB (it was 256 MiB) before the oldest go, room for five of the largest.
- **A mode the agent left by itself stays left.** When an agent changes its
  mode on its own, the next message no longer sets the entry's `mode` again.
  One chat's mode no longer becomes the mode every other chat of the agent
  shows. A permission request between turns that is answered `cancelled`
  gets a notice line in the chat. The notice of a declined request in a turn
  no longer points to the acp-client settings for the mode.
- **Effort from a `thinking` option.** An agent with no option of category
  `thought_level` gets its effort from a select of category `thinking`, as
  Mistral Vibe sends it, when that select offers an effort level other than
  `off`. A `thinking` switch (`on`/`off`, `auto`, `enabled`/`disabled`) is
  not an effort, and a turn's effort is left alone for it.
- **A permission option too long for its label is marked.** The label ends
  with "…" and the rest of its text shows under it, so an "always allow"
  rule no longer reads broader than it is. A long choice of a form the agent
  asks gets the same, unless it has a description of its own.
- **Claude Code's ACP adapter is refused.** An entry that runs
  `claude-agent-acp`, `@agentclientprotocol/claude-agent-acp`,
  `claude-code-acp` or `@zed-industries/claude-code-acp` (as its command, in
  its `args`, with or without a version or a path, through `npx` or
  `npm exec`), or that sets `CLAUDE_CODE_EXECUTABLE` in its `env`, is skipped
  under any key. The worker logs a warning for it, and
  `acp-client::agents::list` shows it in `issues`. There is no setting that
  turns it back on. The key `claude` stays usable for another agent, and
  `"claude": {"disabled": true}` still loads.
- A conversation that ran on `acp-claude` is refused by the harness
  (`harness_unavailable`) unless `claude` names another agent. Start a new
  conversation on the `claude-code` harness.
- On version 2 the Codex probe no longer waits 2 s for a context window that
  Codex sends only during a turn. Codex tells its sign-in state before it
  answers `session/new`, so the probe still finds a signed-out Codex.

### Fixed

- **A turn the agent ends at your no isn't shown as stopped.** OpenCode 2 ends
  its turn when a request is declined. The chat said "The agent stopped the turn
  itself." as a warning; it now says that the request was declined, and the turn
  counts as completed.
- **fx 0.0.13 runs in the mode its chat shows, and Antigravity on the model its
  chat shows, from the first message.** Each is written once for every session
  the worker opens.
- **An agent with several providers runs the picked model.** Goose and others list
  other models with each provider. The provider picked in the chat is now set
  before the model, so the new provider's own default no longer answers.
- **A Kiro chat runs on the model picked for it.** The worker sets it also
  before Kiro lists its models, and after one of Kiro's agents, which brings its
  own. It waits up to 2 s for Kiro to confirm it; if Kiro names another, or
  has listed no model at all, the turn fails and says so. When Kiro refuses
  a message because of its model, the chat shows Kiro's own sentence.
- **Stop pressed right after sending reaches Kiro.** Kiro gets the cancel once it
  began the message, after 2 s at the latest, since it takes none before.
- **An Antigravity turn ends when its answer is whole, and fails when its request
  did.** The worker looks into Antigravity's own database of the conversation,
  read-only. When Antigravity leaves a message open after its answer, the turn
  ends about 10 s later, but only if the last step there is that finished answer
  and nothing of the conversation is still at work; else it goes on. When
  Antigravity ends a message whose last step is an error, the turn fails with the
  server's sentence. When the database can't be read, the log says why.
- **After a stop, Antigravity answers the next message, not the one before.**
  It goes on in a new process, in the same session where it can open that again.
- **Stop reaches the sub-agents of fx.** After fx answers the cancelled
  prompt, the worker closes the session where supported and stops the
  process. The next message reopens the same session when fx can.
- **A command of Codex that does several things shows without its shell.** Its row and card read
  `cat a.txt && rg todo`, not `/bin/zsh -lc 'cat a.txt && rg todo'`. A command that is more than a
  shell and its script stays whole.
- **A Codex chat follows your trust in its folder.** Codex uses a folder's own
  settings (`.codex`) once you trust the folder there. A chat now looks that
  answer up and gives it to the adapter: in a folder you have not trusted, Codex
  works without those settings and without the folder's `AGENTS.md`, and the chat
  says so once when you have not decided yet. The probe, the sign-in, the session
  list and the copy of a session's earlier messages do the same. Trusted folders,
  and folders without a `.codex`, are as before. Through `npx` the adapter is now
  `@agentclientprotocol/codex-acp@2.18.0` (it was 2.13.0), so a conversation on it
  starts a new agent session with its next message, which gets the earlier
  messages as text. With an older adapter installed, no session opens in a folder
  that has a `.codex` and that you have not trusted, and the chat says how to
  update it.
- **A picture's file is the one that was attached.** The app also sends an image
  to show, which may be a smaller copy, and that one was saved under the
  picture's name. The agent's file is now the original. The image's own bytes are
  saved when the original can't be fetched, or is a picture that agents don't
  open, such as a phone's HEIC that the app converted: `IMG_1.HEIC` is then
  `IMG_1.jpg` on the disk.
- **A warning an agent gives twice in a row shows once.** Codex gives some for each
  session it opens, as a `/review` does.
- **An engine URL with a path or a fragment is no longer passed to agents.** It
  may hold a secret, and `iii call` refuses it. As with a user name, a password
  or a query string, agents get no `III_URL` and no note: their `iii` tool then
  uses the entry's own `env.III_URL` if it has one, else the project's compose
  file or the local default engine.
- **Text typed for a choice with no free text is no longer dropped.** A choice the agent
  gave no free-text field to (a dropdown, say) showed the card's "Something else" row, and
  what the person typed there never reached the agent. Such a question now takes only its
  options (`free_text: false` on the card), and the row is gone, with a harness worker that
  knows the field. A text field that is not one choice's own free text (required, extending
  no choice, or one of several that extend the same choice) is a question of its own; before,
  the whole form was not shown.
- **A permission card takes only the agent's options.** It showed the "Something else" row,
  and what the person typed there never reached the agent: it declined the request. The
  card says `free_text: false`, and the row is gone, with a harness worker that knows the
  field.
- **A turn the agent stops itself no longer says "stopped by user."** An agent that ends its
  prompt as cancelled with no stop sent to it (omp after a declined or unanswered question)
  left the chat's "stopped by user." line. The chat now says "The agent stopped the turn
  itself."; the turn still ends as cancelled.
- **A command's output is shown once.** An agent that sends a tool call's result text and
  the same text again as the next content item (omp, for its shell tool) had the output
  twice in the call's card. A text that only repeats the item before it, give or take the
  space around it, is left out.
- **omp's "Fill in the form" is no longer a card's question or its reason.** omp sends that
  message for a form with no text of its own; a lone dropdown showed it in place of the
  question.
- **An agent's error that is only a text reads as that text.** A failed turn showed an
  agent's JSON-RPC error whose `data` is a text, or `{"details": "..."}` as ACP's SDK sends
  it, as raw JSON with `\n` for its line breaks (a signed-out omp's "No model selected").
  It now reads `<message>: <text>`, with the lines the agent wrote. Other data stays as JSON.
- **A Kilo turn no longer hangs when its model wants to ask something.** Kilo
  offered the model a tool whose question reached no client, so the turn waited
  until `turn_idle_timeout_s`. It is now started with `KILO_CLIENT=acp`, unless
  its entry sets that itself, and asks in its reply.
- **A whole number is checked and sent as typed.** In a question card's number field, digits
  past 2^53 were compared with the field's bounds, and could be sent, as a rounded float. A
  whole-number field now takes only what can be sent as an integer, and a bound is the
  number the agent's schema wrote, not its nearest float. A number written with a point or
  an exponent (`3.0`, `1e3`) is read from its digits too, so a fraction a float rounds away
  no longer passes for a whole number.
- **Commands quoted in the earlier conversation don't start anything in
  Antigravity.** Antigravity runs a command it knows wherever it stands in a
  prompt, so a `/goal` or `/plan` from the earlier messages could start when a
  chat went on there. It is only a word now, and longer paths and addresses stay
  as they are.
- **Nor does one quoted in a message no person wrote, or said aloud.** What another
  chat, a notification or a schedule sends to Antigravity starts a command only
  when it begins with one.
- **A choice's own free text is held to its length.** The text typed in a choice's "Other"
  row went to the agent whatever `minLength` and `maxLength` the agent's schema gave that
  text. It now opens the card again with the reason, as a text field of its own does.
- A sign-in or a sign-out of an agent found without its adapter (Codex or
  pi with neither the adapter nor `npx`) starts nothing and says what to
  install. It tried to start the adapter by its name before.
- A question whose free text is named `<key>__other`, as omp's are, has its
  question in the title: the card shows the title in full as the question
  and the description, when there is one, as the header. The title was the
  header before, cut at 80 characters, over the question "Fill in the form".
  A title that is only the field's name is not taken as the question.
  An answer typed for such a question now counts when the question is
  required: it was sent as a decline, which stopped omp's run.
- A sign-in command that stays open after it signed the agent in, as pi's
  terminal does after `/login`, no longer keeps the sign-in waiting until
  the person quits it or 15 minutes pass. While the command runs, the worker
  probes the agent after each change of its screen, and stops the command
  once the agent is ready.
- **A tool call's late details are kept.** The kind and the files an agent
  gives only in a `tool_call_update` reach the call's card, also once its
  message is closed. They were dropped, so an edit announced bare stayed an
  `agent::other` with no file.
- A sub-agent whose session could not be created at first keeps its name and
  its task when a later update creates it. It was named "Sub-agent" and its
  transcript had no task.
- **A sub-agent the agent starts on iii has a name.** The note the agent gets
  now tells it to give `harness::spawn` a `display` name.
- Thinking levels that an agent sends as its older `modes`, as pi does
  through pi-acp, are no longer offered as a Mode: the effort picker sets
  them. A chat that had picked one as its Mode keeps working instead of
  failing every message with "has no mode".
- A command run by an ACP version 1 agent that reports its output only in
  `_meta.terminal_output`, as pi-acp does, shows that output in its card and
  its result, also in a session's earlier messages, instead of "(no output)".
- A finished tool call whose result was its raw output or "(no output)" now
  shows the text a later update brings. A session pi-acp loads showed pi's
  raw message as JSON in every read, edit and write card.
- A chat that moves to another folder runs its agent there: the next message
  opens a new agent session in the new folder, which gets the earlier
  messages as text, and the transcript says so. The worker used to resume the
  old session with the new folder, which pi and Antigravity kept running in
  the first folder. The built-in Codex moves its session and keeps it.
- The README says that listing an agent's sessions records whether the
  built-in Codex refused ACP version 2.
- A turn no longer fails as `agent_exited` when the agent exits right after
  its final answer or idle state.
