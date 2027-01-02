# Changelog

## Unreleased

### Added

- **Claude Code knows when and how to use a canvas.** The note sessions get about
  iii says that screens are shown on a canvas of the `canvas` worker before they
  are built, where the guide to pulling what one has and saving to it is
  (`directory::skills::get id=canvas`, then `id=canvas/craft`), and to give the
  session id in every `canvas::` call: without it the call counts as the
  person's, and their notes don't reach the conversation. A conversation that
  already has the note keeps the old one until it is compacted or you start a new
  one.
- **Claude Code is told how to write to another conversation's agent**
  (`harness::tell`, `harness::peers`), whatever account or harness that one runs
  in. In the modes that ask you about commands it does so without a permission
  card: the harness has its own rule for who may write to whom, and asks you
  itself. Only that one call, alone in its command, in the conversation's own name
  and to this engine; your own `deny` and `ask` rules still win. Needs a harness
  that has them.

- **A Claude Code session from a terminal goes on in the Chat.** The new
  `claude-code::harness::adopt` (internal, called by the ADE's import) opens a
  conversation with the session's earlier messages, drawn as the Chat's own, and
  its next message resumes the session with the Chat's settings. One that is
  still open in a terminal is followed as it goes: `/bg` there hands the same
  session over, and a message from the Chat before that goes on in a copy. One
  session continues in one conversation. Needs the ADE that offers it.
- **The ADE can ask about a Claude Code session as it starts in a terminal.**
  `claude-code::terminals::list` (internal, with `::set` and `::on-changed`)
  finds the sessions open in a terminal that no conversation continues, and keeps
  what the person answered about each. Claude Code's records are looked at only
  while an ADE is open.
- **The model picker has Claude Code's own models, with `max`.** The harness
  asks Claude Code for its models and their efforts instead of listing six
  fixed ones with four efforts each; a gateway's models are listed when Claude
  Code finds them (`CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY`). Those of the
  six it does not report, such as Opus 5.5, stay listed after them, unless
  `availableModels` is set. The six are also the list when Claude Code does not
  answer.
- **`harness.models`** in `config.yaml`: models of your own (`id`,
  `display_name?`, `efforts?`). One with the id of a reported model wins.
- **Each model has its options in the picker**: `option_descriptors` on a row
  of `claude-code::harness::models`, with the effort, Ultracode, fast mode,
  thinking and the context window, where the model has them. Claude Code itself
  says which it has and what each is at for you, with your `settings.json`.
- **What you pick reaches Claude Code.** A turn may carry `model_options`
  (`[{ id, value }]`), read before `thinking_level`, which has no word for
  `max`; it needs a harness that sends them. From an older client the exact
  effort comes as `reasoning_effort`. The effort goes to
  `claude --effort`, the window into the model's name, and the switches into the
  conversation's own settings file, never into yours. A pick stays until it
  changes, also through a restart of the worker and a move to another account.
  Another switch restarts the session once, under the same Claude session id. An
  option the model does not have is ignored and an effort it does not have is
  lowered, and the conversation says so; any other wrong value fails the turn.
  An agent's sub-agent cannot turn on Ultracode or fast mode this way.
- **The conversation says when fast mode does not run, and why.** Claude Code
  answers at normal speed without a word when there are no usage credits, the
  organization does not allow it, or it pauses after a rate limit. The worker
  asks it for the reason, without a request to a model.
- **A picked effort wins over `CLAUDE_CODE_EFFORT_LEVEL`** in the `env` of your
  settings, for that conversation. Before, Claude Code ran at the variable's.
- **An `iii call` from Claude Code says whose conversation it is for.** Some functions take
  the caller's own conversation and say so in their metadata (`caller_session_field`), such
  as `kanban`'s writes: Claude Code no longer has to remember to give it. The worker puts it
  in `III_CALL_DEFAULTS`, which `iii call` reads since iii 0.27, with the defaults you set
  yourself. A call that says another conversation still says that one. A sub-agent's
  conversation and one with limits get it without your defaults.
- **Claude Code installs from the apps.** `provider::claude-code::install` runs
  Anthropic's own installer (`https://claude.ai/install.sh`) in the background, with
  no terminal, no Node.js and no `sudo`, and `provider::claude-code::install::status`
  says how it is going. `provider::claude-code::install::on-changed` is called with that
  status each time it changes: observe it to follow an install. A `claude` that is already
  on `PATH` or in the usual folders, where the tmux worker looks too, is the answer, and
  nothing is downloaded. Stopping the worker stops an install that runs. The functions take
  no input, and the harness and `code-runner` refuse an agent's call to any of them.
- **Claude Code sees a photo it can't open.** A HEIC photo, a TIFF or another picture
  that Claude Code doesn't open is saved as the picture the app made of it, when the
  message has one, with that picture's extension.
- **A conversation with limits** (chat-harnesses Part 9). Where the harness says
  a conversation asks the person first (`limited`), Claude Code runs in the mode
  `default`, and the gate asks the harness about every `Bash` and `Monitor`
  command: an `iii call` runs, waits for a card, or is refused, whatever the
  person's own allow rules say. Its card offers "Always allow this here" in place
  of Claude Code's own. A message no person wrote is never a command of Claude
  Code's there, nor the answer to a card, and a Claude Code that nothing would hold
  (hooks off, an unknown version, no engine address) doesn't start. The description declares `limits`, while the hooks are on.
- **`claude-code::harness::describe` says that a file's name in the sentence is
  read** (`capabilities.attachment_mentions`), so an app can write
  `@attachment(id="…")` where the person put the file.
- **What a client says of a conversation** (`instructions` of a turn) follows the
  note sessions get about iii. The description declares `instructions`.
- **What was said aloud in a conversation** (`said` of a turn and of a steer) reaches
  Claude Code through its prompt hook, beside the message, which is typed as the person
  wrote it. The description declares `said`, while the hooks are on.
- **What a conversation may do, for its side chat** (chat-harnesses H38).
  `claude-code::permissions::check { session_id, tool, input, allow? }`,
  internal and read-only, says `allow`, `deny` or `ask` of a call nobody made
  yet, in Claude Code's order: deny, ask, allow, mode. It allows only what the
  rules, the mode and the command's own words prove, and a file that may not be
  read is refused to every command that would show it. `runs` in the answer is
  the command with what a file could make it run turned off: that one runs. The
  harness's description declares `side_chats`.
- **Claude Code compacts where iii says** (`auto_compact` of a turn): at the size
  chosen in iii, at the model's limit, or at 400,000 tokens when nobody chose one and
  the person's Claude Code settings name none. It goes into the settings file each
  conversation has; the person's files stay as they are, and the meter shows the size.
- **Files in a reply open on a click.** The note sessions get about iii asks
  for each file a reply names as a link to its absolute path, with the line,
  as `[retry.ts:47](/abs/path/retry.ts:47)`. The console opens that without
  asking which folder it is in. A conversation that already has the note keeps
  the old one until it is compacted or you start a new one.
- **Claude Code links the chats it names.** The note on iii says to write
  `@session(id="…")` for another chat, which the console draws as its title and
  opens on a click. A conversation that already runs keeps the note it began
  with.
- **Messages from other Claude Code sessions** (held-messages). A message
  Claude Code holds ("Held message from another session") is a `cc_msg_` card
  with `held_message`: the sender, the text, and Deliver, Always deliver in
  this conversation or in every conversation, Decline. Before, it was a
  terminal card with the dialog's words. Every message Claude reads from
  another session is in the conversation, with `origin.peer_message`; before,
  Claude went on with no word of why. "In this conversation" is a rule of kind
  `peer_messages` in `claude-code::permissions::list`; "in every conversation"
  is Claude Code's `crossSessionInbound`, read and written by
  `claude-code::inbox::get` and `::set` (internal). The sessions the worker
  starts wait 24 hours for the answer instead of 5 minutes, unless Claude
  Code's settings choose a deadline. Characters nobody sees are marked in the
  text and counted (`hidden_chars`). The cards need the harness with
  `held_message`; an older one shows them with their generic question.
- **The conversation takes Claude Code's own name.** The title Claude Code
  writes in its transcript (`ai-title`) goes to the harness
  (`harness::agent-named`) when it changes. The harness takes the first one,
  and only while nobody has named the conversation.
  Needs a harness with that function; with an older one nothing changes.

- **The conversation takes Claude Code's own name and summary.** The title
  Claude Code writes in its transcript (`ai-title`) and the one-line summary
  it keeps of the work (`detail` in the background session's job record) go
  to the harness (`harness::agent-named`) when they change, and the summary
  also after a turn ends. A name the person typed stays. Needs a harness
  with that function; with an older one nothing changes.
- **A session knows its conversation**: Claude Code's shell has `III_SESSION_ID`
  (the iii session id) and `III_HARNESS_ID` (`claude-code`), as acp-client's
  agents do, so `iii call harness::observe session_id=$III_SESSION_ID …` names
  the conversation it runs in. Each conversation starts on a settings file of
  its own in the state folder, `claude-settings/<session id>.json` (named by a
  hash of the id when it is empty, over 100 characters, or has anything but
  lowercase letters, digits, `_` and `-`), so the ids stay right through a
  restart, a copy for another model, and a move to another account. The file
  goes with its conversation, once Claude Code lists no session that starts on
  it. A conversation from before gets the ids the next time Claude Code starts
  for it, under the same Claude session id. Until then it has none, or may have
  those of the conversation whose shell started Claude Code's daemon: one whose
  session still runs, until that session ends and starts again (a restart after
  a sign-in error, which has only so long to start, leaves it for the next), and
  one in a git worktree of its own, until its next change of model, effort or
  account. The note sessions get about iii has a line on them.

- **The account a conversation runs on** (harness-hub D390): the
  conversation's metadata gets `account_in_use` (an account id, or `global`
  for `~/.claude`), written with `session::patch-meta` (`touch: false`) each
  time Claude Code starts, moves or starts again, and for a conversation
  from before this field when Claude Code is seen running. A failed write
  (an older session-manager) is tried again, later and later, across
  restarts. The Chat's header can name the account Claude Code really runs
  on, not the one chosen for it while the move waits. tmux that cannot name
  a folder's account keeps the last value, and a lookup that ends after a
  later start of Claude Code (or a move) writes nothing.

- **"Switch now"** (harness-hub D393, D394): `claude-code::accounts::switch-now
  {session_id, account?}` and `claude-code::accounts::stop-holders {account,
  conversations}`, internal (denied to agents with the rest of
  `claude-code::*`), for the harness's account menu and `set_default {now}`.
  Switch-now checks the target first (`unknown_target`, `not_signed_in`,
  `busy`), and again right before it stops anything, with whether Claude
  Code's daemon answers and lists the session; then it stops the answer as
  the Stop does, the sub-agents with Claude Code's own stop of background
  agents, and Claude Code, and starts it on the account, idle. It answers
  `moved` only when Claude Code runs on the account then (`busy`, retry,
  while it is still at work where it was), and checks the account again
  after an earlier switch of the same conversation. A stop that fails says
  what it stopped before; an account signed out before the start leaves the
  conversation on the account it ran on (`not_signed_in`). While it runs,
  only what the stop causes opens no Chat turn (the end of what it stopped,
  for up to 30 s, and Claude Code's output once the stop typed into it); the
  other wakes open one turn, with every reason, once it is done.
  Stop-holders stops only the conversations it is given (the ones the person
  was shown), and answers only what said it stopped. The account chosen is
  saved before anything stops (a failed write stops nothing); a sub-agent
  that does not stop stops nothing more (`failed`, retry); `unchanged` only
  while Claude Code runs on the account (stopped there, it starts there), or
  for a conversation the worker never ran (nothing starts; its first message
  starts Claude Code on the account); a
  message that starts Claude Code during the switch is `moved` once it runs
  there, else `busy`. A start that fails after the stop leaves the
  conversation on the account, for the next message or "Switch now" again.
  Errors are one JSON object `{code, message, retry?}`. Each row of
  `claude-code::sessions::list` counts the `sub_agents` and the background
  `commands` that run in it (D395), for the harness's "Switch now"
  confirmation.

- **Opus 5.6 and Sonnet 5.6 in the Claude Code harness's model picker.** The
  `opus` and `sonnet` aliases name them, as in Claude Code 2.1.354, and
  Opus 5.6 is the default when the settings name no model. Opus 5.5 and
  Sonnet 5.5 stay in the list.

- **`provider::claude-code::auth::status`** says who the Claude Code sign-in
  belongs to: `{signed_in, email?, organization?, plan?}`, read from the
  `oauthAccount` block in Claude Code's own config
  (`${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json`), the way its `/status` shows
  it. The ADE's model details popover shows the email, organization and
  plan. No token is read or returned.

- **Claude Code sessions know how to call iii functions.** Each session gets
  the engine's address as `III_URL`, which replaces an `III_URL` from your
  shell or your Claude Code settings, and a short note in its system prompt on
  using `iii call` when the `iii` tool is on the PATH. The note is added to
  your own `--append-system-prompt` text in `claude_args`, if there is one.
  An engine URL with a user name, a password, a path, a query string or a
  fragment is never passed on: the session's `iii` tool then uses an
  `III_URL` of your own if there is one (your shell profile, your Claude Code
  settings), else the project's compose file or the local default engine.
  `harness.iii_cli: false` turns both off.

- **A question only Claude Code's terminal showed is answered from the Chat.**
  Claude Code asks some things outside its hooks: whether to resume an old,
  large session from a summary, a sub-agent's command it wants confirmed.
  The conversation got a card that sent the person to the terminal. When the
  dialog is a plain list of up to six options, the card now has those
  options, in every app and with no app update, and the worker chooses the
  person's in the terminal. A message of the Chat's behind such a dialog
  waits for the answer, however long it takes and across a restart of the
  worker, instead of failing after 45 s; so does one sent while the card is
  open, unless it names an option (the card then opens again below it).

- **A record of what sent the person to the terminal.** Each time Claude Code
  waits outside its hooks, `terminal-needs.jsonl` in the worker's folder gets
  what it showed, its version and how it ended.
  `claude-code::terminal::needs {answer_in: "terminal"}` lists the ones the
  Chat could not answer.

### Fixed

- **The Enter of a message never chooses in a dialog of Claude Code's.** It comes a
  moment after the text. When a dialog, such as a permission's, has the keys by then,
  the Enter now waits until the person answered it, and what they write in the prompt
  meanwhile is not sent. A message that waited for a dialog before it was typed is not
  typed behind their words, nor are those after it while the words stand there, and the
  Chat says why. A message that Claude Code took while its Enter waited is not said to be
  lost, and a permission's dialog is not closed as the screen of a command. Words in the
  prompt that read like a dialog's ("Do you want …") no longer keep a turn from ending.
- **A Monitor's permission card says what it runs.** It showed only the description
  Claude wrote. A Monitor that runs a command now has the card the same command has in
  `Bash`: the command, its marks and its Always choices. One that opens a WebSocket shows
  the address and says that it reaches the internet. A `Bash` rule or "accept edits" that
  you removed in the Chat has Claude Code ask again for a Monitor's command too.
- **A worker that runs for long doesn't end up asking about every call.** What a
  conversation runs reaches the internet through the worker's proxy. When a program
  was gone and the server it had talked to never closed its side, the proxy kept both
  sockets for good. At 1024 open files, the usual limit on Linux, the worker could no
  longer read its permission rules, and Claude Code asked the person about every
  call, in every conversation, even with Skip permission prompts on. Such a
  connection now ends after a minute without a byte.
- **The worker raises its own limit of open files** at startup, to 65,536 (10,240 on
  macOS), or to the system's own maximum where that is lower, as the ide worker does.
- **The first message on a new computer gets its reply.** Where Claude Code was
  signed in from the app and nobody had opened it yet, the yes on the folder card
  led nowhere: Claude Code, opened to trust the folder, showed its first screens (a
  theme, its security notes) in place of the question, and after 40 s the turn
  failed. It is now opened with `IS_DEMO=1`, which Claude Code documents as
  skipping those screens. The person still sees them the first time they open it in
  a terminal: nothing is chosen for them.
- **A turn that fails for a reason of the worker's own says so in the Chat.** A
  folder Claude Code does not trust, a session that did not start or that exited:
  the turn stopped with no word in the conversation. The reason is now an error row
  of the turn, and the report carries it as `result_error` too. For a folder, it
  quotes what Claude Code said and what its terminal showed, which the log has as
  well.
- **What a `!` command printed is in the Chat.** Only Claude's reply was, so the
  person read about an output they had not seen. It now stands before the reply,
  in a block of code: what the command printed, errors too, or "The command
  printed nothing." A very long output is its start and the path of the whole.
  It is not a tool call: the person ran the command, not Claude. A command run in
  the terminal's shell mode is named above its output.
- **The message after a stopped one is read alone.** Claude Code puts a message
  that was stopped before Claude answered back in its prompt, and a `!` command
  that was not over, still for the shell. The next message was typed behind it:
  Claude read the two as one, or the shell ran them. The worker now erases what
  was put back, when nothing of the person's stands beside it, and such a Stop
  ends the turn at once, not after 8 s.
- **A stopped `/command` with a long text leaves nothing behind.** Stopped before it was
  sent, only its text was erased from Claude Code's prompt. Its name stayed there, and
  the next message ran as that command.
- **A `/command` with a long text runs.** One of four lines or more, or of more
  than some 800 characters, reached Claude Code as text: it read the command's
  name as a word of the message, and the command did not run.
- **A `!` command sent with a file.** The shell runs every line of such a message,
  and the list of its files was among them: the command ended with an error that
  was not its own, and the shell read the names of the files that could not be
  delivered. The message now has the paths of its files, and how many are missing,
  in a comment. The notice in the Chat still names those.
- **A `/command` sent with a file runs.** The list of its files made the message
  one that Claude Code reads as text, so the command did not run. The files are
  now the command's last arguments, as paths (`/review src /tmp/…/a.png`).
- **The conversation follows when Claude Code moves to another model by
  itself:** a model's safeguards refuse a message and another one takes over,
  or the organization doesn't allow the one picked. The picker kept the old
  model while another one answered. A line now says what happened, and the
  picker shows the model that runs, unless you picked another one meanwhile.
  Claude Code goes on as it runs, with its background commands, unless the
  model it moved to lacks an effort or an option you had picked.
- **Thinking off no longer fails on Opus 5.6 and Sonnet 5.6.** They always
  think and refuse `{type: "disabled"}`, but were taken for Opus 5 and
  Sonnet 5, which accept it. The provider now runs them at the lowest effort
  with a warning, as it does Opus 5.5, and their model rows say
  `supports_thinking_off: false`.
- **An answer on a card given right after a restart is no longer lost without a
  word.** In the first seconds the card is still open and its hook not back yet:
  the answer waits for it, up to 5 s. When none comes (Claude Code went away with
  its question), the chat says that the answer did not arrive, with the
  answer to a question in it to send again.
- **A message to a continued conversation is no longer left unsent.** When
  Claude Code had to be continued (after a restart of the computer, say), the
  message could be typed before Claude Code read its input: it stood in the
  input line, never sent, and the turn ran until the person stopped it. The
  worker waited for the prompt on the screen, which a continued session draws
  from its last screen first. It now also waits until Claude Code turns
  bracketed paste on, at most 10 s.
- **Every dialog Claude Code shows gets its card, also while another card
  waits.** Sub-agents ask for several calls at once, and Claude Code shows
  their dialogs one at a time. The first card ends its Chat turn, so the second
  call found no turn to open its card in, and its dialog waited in the terminal
  alone until the first card was answered. The card now opens in the turn the
  waiting one is in (it needs the harness with the same fix; with an older one
  it opens once no other card waits). So does the card of a held message. A
  dialog whose hook failed also gets its card while the others wait, when it is
  surely about none of them.
- **A file in a linked folder gets one card.** Claude Code writes where such a
  file really is under its path, inside or outside its working folder, or that it
  can't tell, and the worker read both lines as one path: the
  dialog counted as another call's, and a second card could open for it.
- **An answer Claude Code took is not said refused.** "Claude Code didn't take
  your answer" came when another call's dialog was on the screen right after
  the answer. The dialogs of Claude Code's own tools (a command, a file, a
  fetch) are known by what they show now, so another call's is told from the
  card's. An answer with no dialog known for it (as after a restart of the
  worker) says what the terminal shows (`closed_in_terminal`), and a dialog
  still there gets a card of its own.
- **The answers an earlier worker left as not taken are closed.** They were
  kept in memory only, so after a restart the conversation stayed in "Needs
  you" for good and Try again answered `not_found`. The worker closes them when
  it starts (`closed_in_terminal`), and on Try again.
- **A permission card goes when Claude Code ends the call by itself.** Claude
  Code's own safety check asks also with permissions skipped, refuses the call
  after two minutes with no answer, and leaves the hook running. The card
  stayed open then, "Needs you" with it, and the conversation read as done
  while Claude Code went on. The worker now follows the card's call in
  the transcript (a sub-agent's in the sub-agent's own). Once it has its
  result, the card is withdrawn (`hook_gone`, or `answered_in_terminal` for a
  call that ran or that the person refused there), the hook is let go, and a
  Chat turn shows Claude Code at work. A hook does not name its call: with two
  equal ones the card stays until both have ended.
- **An answer from the Chat reaches the permission dialog of an MCP tool
  that has a title.** Claude Code 2.1.356 writes the title there, not the
  tool's name, so a tool that asks the person each time was said to be
  allowed while its dialog waited, and a second card sent the person to the
  terminal. The dialog is known by its call too now: its server and all of
  its arguments, whole.
- **Several calls asked for at once each get their own answer.** Claude Code
  shows their dialogs one by one, and one drawn after its answer got a
  terminal card. The worker keeps what the person answered until Claude Code
  asks for nothing more, and gives it to the dialog of that call. A dialog
  that may be about two calls the person answered differently, or about one
  still waiting, gets no answer: it opens the terminal card, as before.
- **A finished turn no longer says that a question is still open.** The worker
  withdraws the cards a turn leaves open before it reports the turn's end, and
  waits up to 3 s for it, so `harness::on-turn-completed` does not count a
  card that is being withdrawn. Neither a withdrawal the harness refuses
  (logged, not sent again) nor one still unanswered after 3 s (it goes on
  after the end) holds the end: the event can then still count that card. A
  card that was still opening when its turn ended is withdrawn once it is
  open.
- **A pasted message can't end its own paste.** The marker that ends a paste
  was taken out of the text once, so one inside another was put together
  again, and Claude Code read the rest as keys: a line that starts with `!`
  runs in the shell without a permission question. Every control character
  but a newline and a tab is left out now, in the one place that types. An
  agent's message to its sub-agent was refused already when it had one.

- **A character nobody sees no longer leaves a turn waiting.** Claude Code
  takes such characters out at the Enter and then may wait for a second one
  ("review your prompt"): any of them in 2.1.277 to 2.1.315, the marks around
  a phone number copied on a phone in 2.1.355. The worker takes them out
  before it types. An emoji made of several, a flag, and the joiners of
  Persian, Hindi and other scripts are typed as they are. Each of Unicode's
  ends of a line is a new line, the one Word puts inside a paragraph too. A
  `/` behind such a character is the command it shows, and a `!` stays text:
  what runs in the shell without a permission question is only what was
  written with a `!` first. An agent's message to its sub-agent is refused
  with either.

- **The Enter sends the message, whatever it ends in.** After a last `\` it
  made a new line, and after an unfinished `:tada` or `@./src` it picked an
  emoji or a file: the turn never began, and the next message was added to
  this one. A `/name` alone that is no command ran the one most like it
  (`/ex` closed Claude Code, `/cl` cleared the conversation); Claude Code
  says now that it doesn't know it. A `/` with no name after it is sent as
  text, and so is a `!` alone: nothing was sent for it, and the next message
  ran in the shell.

- **A message that is only `exit`, `quit`, `:q` or `:wq` no longer closes
  Claude Code.** It is typed with a full stop, and the model answers it.

- **A message sent while Claude Code works is known in the form Claude Code
  writes it.** One of four lines or more, or some 800 characters, comes back
  between two `<pasted_content>` tags (2.1.355), an accent typed apart as one
  letter with it, and a `<pasted_content>` of the person's own with a `\`.
  The worker took such a message, or the tags left of it, for one typed in
  the terminal, and a second turn ran for it; or the Chat said that it did not
  reach Claude Code, which had answered it.

- **A message that starts with `/` always runs as a turn of its own.** One
  with no name after it, or whose name begins with a digit or a letter
  outside a–z (`/ x`, `/9x`), was typed into the turn Claude Code was in:
  Claude Code answered it itself, the model never read it, and the Chat said
  that it was lost. Claude Code's words on how a command is written show as
  its answer, not as something typed in the terminal.

- **So does one that starts with `!`.** Sent while Claude Code worked, its
  command ran, and the Chat then said that it did not reach Claude Code and
  to send it again: the command ran twice.

- **Attachments with some names open.** Claude Code writes a prompt, and the
  path in it, with a letter and its marks as one character, and Read didn't
  find a file named with them apart, as a Mac names one in Korean. A name of
  80 letters in Korean or Japanese was too long for the disk, and the file
  wasn't saved. A name cut at its 80th letter lost its extension, and Read
  showed a PDF as its raw source. A name keeps up to 200 bytes now, its
  extension among them.

- **An answer in a continued conversation is not missed.** While Claude Code
  starts a session again, `claude agents` can name another session id for it,
  for a second or so. The worker followed that one's transcript, which never
  came: Claude Code answered, the Chat showed nothing, and the turn ran until
  the person stopped it. The worker asks again until the session has started.
- **A background command alone no longer holds a move** (harness-hub D392,
  D397). Claude Code 2.1.353 lists a session with only background commands
  or monitors left as `busy`, which held a move to another account for as
  long as they ran. The worker reads the status the session's process
  records (`sessions/<pid>.json`, `shell`); a turn, a sub-agent (also one
  beside a background command: the job lists a `local_agent`), a permission
  or a dialog still hold it, and so does a record it cannot read, or a job
  that cannot tell (missing, unreadable, no `inFlight.kinds`).

- **A move's words say where it is** (D391): "Still on Work: it moves to
  Personal when 1 sub-agent finishes.", "Stays on Work." for a choice back,
  and "Now on Personal. Ended with the move: 1 background command (Wait for
  the review)." once done. Other held restarts keep their sentence.

- **A wake after the account became the global one goes on in `~/.claude`**
  (D396): Claude Code's "Not logged in" in a turn it started by itself ends
  that turn at once (it writes no end of its own) and runs it again where the
  sign-in is, instead of after 30 seconds, with a notice that Claude Code
  was asked to continue (the Chat does not show that `continue`). Only the
  wake's turn takes that error; one that gets it again after it ran again
  ends then. The notes Claude Code writes as it resumes ("… before the
  previous session ended", after the task's quoted description) open no
  turn. A restart for a
  sign-in names the background commands that ended with it, as one for
  another setting does.

- **The Chat's list has the commands of the person's plugins.** They were left
  out: the worker looked for their descriptions in the person's own commands
  folder, and a command without one isn't listed. They are read in the
  plugin's folder now, the ones of its skills too, and a command that has no
  description says which plugin it is from. The person's own commands in a
  subfolder (`git:push`) are listed as well.
- **A message sent as the worker starts is no longer lost.** Sent within
  about a second of a restart, it failed after 10 s with "Claude Code did not
  start the turn: invocation timed out". The start took its turn for one the
  last run had left, and reported it ended; the harness took no report while
  it handed the message over, and the hand-over waited for the start. The end
  of a turn left behind is now reported 3 s after the start, and only if the
  harness has not handed the turn over by then. One handed over later still is
  refused, so the harness knows the message was not delivered.

### Changed

- **No 1M context window for a model nobody described.** Models Claude Code
  has a smaller window for (Opus 4.6, Sonnet 4.6, the 4.5 ones) get 200k, and
  a gateway's model none, unless Claude Code's settings size it; the context
  meter then shows no limit in a conversation that starts on one, and the last
  model's in one that moves there. `[1m]` stays on a model that needs it to
  have that window.

- **Attachments of up to 200 MiB.** An attachment comes from session-manager in
  pieces of 8 MiB, straight to its file, and is checked against its size and
  SHA-256; it was asked for whole, which one message carries up to 47 MiB. A
  piece that fails is asked for twice more, and one file mentioned twice in a
  message is fetched once. When the disk is full, the notice in the Chat says so
  and no part of the file stays. An empty file is delivered too.
- **Claude Code reads a file's name where the message has it.** The app shows
  an attachment as its name in the sentence, and Claude Code got the token
  behind it (`@attachment(id="…")`). Now it reads `compare report.pdf with
  login.png`, in the terminal too, and the list below says which path each name
  is. A picture sent with its file is saved and listed once, and a file from
  earlier in the conversation is fetched when a message names it. The prompt of
  a message without such a file is the same as before.
- **Old copies of attachments are removed.** They stayed for good, in `/tmp`
  or in the state folder. A message with attachments now has those of more than
  7 days removed, and the oldest past 1 GiB in all, never one of the last 24
  hours, one that was changed, or one of a conversation that works or waits for
  the person. The originals stay in session-manager, and copies saved by an
  earlier version stay where they are.
- **A Stop ends the download of a message's attachments.** It went on through
  every file, and could still say in the Chat to send them again. A message sent
  into a running turn whose files were still coming is dropped, and the Chat says
  so. A session-manager that does not answer holds a message up for a minute in
  all, not for every file.
- **A command alone in a message takes its whole name.** The Enter picked the
  one most like it from Claude Code's list, so these ran and don't any more:
  the short name of a plugin's command (`/greet` for `/demo:greet`) or of one
  in a subfolder (`/review-it` for `/team:review-it`), an MCP prompt written
  `/server:prompt` (its name is `/mcp__server__prompt`), and a name in other
  capitals (`/Cost`). The Chat shows Claude Code's answer now, "Unknown
  command: /greet", as it did for one with arguments. A skill's short name
  works as before. One whose name begins with a digit or with a letter
  outside a–z (`/1on1`, `/über`) is sent as text in Claude Code 2.1.300, and
  runs in 2.1.348.

- **The provider's display name is "Claude Code" again** (was "Claude
  (subscription)"). The model picker names the provider on every model row,
  and "Claude Code" is the name people know the subscription by.

- **The Chat's `/compact` reaches Claude Code by default.** `harness.compact`
  is now on unless `config.yaml` says `compact: false`, so the description
  declares `capabilities.compact` and the harness (1.18.0 and later) passes
  `/compact` on as the turn's message. The worker types it in Claude Code as a
  turn of its own. Before, the default was off: it dates from harness 1.17.0,
  which refused `/compact` for every external harness, and since 1.18.0 it made
  the harness refuse `/compact` in every Claude Code conversation with
  "Claude Code does not support /compact." (`unsupported_by_harness`).
  `/claude-compact` still works either way.

### Added

- **Skip permission prompts** (claude-code-skip-permissions §4): a turn
  whose payload says `skip_permissions: {on: true}` runs the conversation's
  Claude Code with `--dangerously-skip-permissions`, after `--settings` and
  `harness.claude_args` (never twice; a flag in `claude_args` applies
  whatever the turn says). Every start the worker builds with flags takes
  the bypass flag only from what is configured now (the turn's explicit
  `on: true`, or `claude_args`), never from an earlier start's record or a
  transcript; a plain resume, where the daemon still holds the session,
  keeps the options the daemon saved, as in 0.9.1. Consent comes only from
  the Chat's setting: the warning is accepted only for `on: true`. A turn
  without the key (an older harness, or a prompt typed in Claude Code's
  terminal that runs again after a sign-in error, which no longer takes
  the recorded flag for an `on: true`) asks nothing: one whose session the
  daemon no longer lists (or forgot) starts without bypass unless
  `claude_args` hold the flag, and records it so, so the next turn that
  says `on: true` restarts Claude Code once, at an idle moment.
  An agent's sub-agent never gets it. The session saves what it started with
  (`launch.skip_permissions` in `sessions.json`, absent in older files); a
  turn that types into Claude Code and wants the other value restarts it at
  an idle moment, under the same Claude session id (the folder's daemon
  forgets the background session first, so `--bg --resume` with the new
  flags continues it instead of starting a copy); a busy session takes the
  message as it is, and a turn that only follows what runs starts nothing.
  A session `claude rm` must not forget (below) continues as a copy instead.
  Claude Code 2.1.347 refuses `--bg` with the flag until its Bypass
  Permissions warning was accepted, which it records as
  `skipDangerousModePermissionPrompt: true` in its folder's `settings.json`
  (a `--settings` file does not count for `--bg`): the worker sets that one
  key there (through a link to its target, so possibly in a dotfiles
  repository; a new key as the first line, another value replaced in place,
  every other byte as it was) before such a start, and answers the warning
  "Yes, I accept" should a session's terminal show it, at most twice. As
  root (without `IS_SANDBOX=1`, now passed on to `claude`), or under a
  settings file with `permissions.disableBypassPermissionsMode: "disable"`
  (managed, the folder's, or the conversation's folder's own project
  settings), the turn fails with `harness.skip_permissions_refused` before
  anything of the running session stops; when Claude Code refuses the flag
  as it starts, with the same code, and the next turn starts it again. A
  refusal of a flag only `harness.claude_args` add fails the start as before;
  for a warning never accepted it says to turn Skip permission prompts on
  (which accepts it for the person: the worker never does for
  `claude_args` alone) or to remove the flag from `claude_args`, and no
  longer to run `claude` in a terminal with `CLAUDE_CONFIG_DIR`; a warning
  that stays after "Yes, I accept" was chosen twice says to send the
  message again or turn the setting off, no longer to accept it in the
  terminal with `claude attach`. The payload's
  `source` is free text (the harness sends `unresolved` when it cannot read
  the project's setting): only `on` decides. The rules screen reports
  `mode: "bypassPermissions"` for a conversation started with the flag, and
  for one started before the setting only when the last mode its
  transcript names (the mode it runs in now) says so: read once, off the
  async runtime, and saved as `launch.skip_seen`. A restart held while
  Claude Code is busy is said once in the Chat ("Claude Code is still
  working in the background; the new settings apply when it finishes.").
- **A sub-agent's conversation** (chat-harnesses H32): a turn whose payload
  carries `parent_session_id` (an iii agent's `harness::spawn` with
  `harness: "claude-code"`) marks the conversation delegated, saved in
  `sessions.json`. It never runs with more permission than the person's own
  conversations: the skip-permissions flags and a `bypassPermissions` mode
  (in `claude_args` or the settings' `defaultMode`) become
  `--permission-mode default`; it starts on its own settings file
  (`claude-settings-delegated.json`, the hooks plus
  `permissions.disableBypassPermissionsMode`); the rules screen never shows
  bypass for it. A turn for it is refused while a permission card waits (only
  the person answers cards), and a delegated turn for a conversation the
  person already started is refused, before anything of the conversation
  changes. The person's `--settings` and `--setting-sources` in `claude_args`
  never reach it. Nothing typed into it starts with a character Claude Code
  reads as a command (`!` shell mode, `/`, `&`, `#`) or holds a control
  character: the turn is refused, or fails at the terminal, instead. It
  starts only in a folder that still resolves to itself (the harness passes
  it with its links resolved). The description declares
  `capabilities.delegation: true`: the harness starts a sub-agent only in a
  harness that declares it.
- **Permission cards v2** (permission-requests, chat-harnesses H27–H29): a
  `PermissionRequest` opens a card whose request carries a `permission` object
  (kind, plain line, details, risk marks and level, choices) built from the
  hook's input; Always choices echo Claude Code's `permission_suggestions`
  (`session` for "This conversation", all of them; `localSettings` for "This
  project", the rules). The answer maps to the hook's decision (allow once,
  allow with `updatedPermissions`, deny with the note and `interrupt: false`,
  Stop → deny with an interrupt), v1 labels still taken. The relay reports
  `applying` then `applied` or `failed` (with the attach command) through
  `harness::ask::relay`; `claude-code::permissions::retry-relay` tries again.
  Cards are withdrawn with a reason (`answered_in_terminal` when the person
  answered Claude Code's own dialog, `turn_stopped`, `hook_gone`); a dialog
  with no card opens a `cc_term_` terminal card; notices carry
  `data.question_id`; the transcript card carries the object.
- **Permission rules** (permission-requests D13–D15):
  `claude-code::permissions::list` and `::remove`, `capabilities.permissions`.
  A ledger keeps the conversation rules the Chat allowed and arms them again
  after a restart, a resume or a copy; a removed one is undone with the next
  allow and a restart at idle. Project rules are removed from
  `.claude/settings.local.json` atomically, failing with `rule_changed` when
  the rule the id names is no longer in its place there. `harness.permissions.others_content_patterns`
  configures which MCP tools read other people's words.
- **Trust card v2**: the folder's `found` (hooks, MCP servers, CLAUDE.md;
  server names clipped and sanitized, "and N more" past about 600
  characters), `fresh_clone` (its remote sanitized) and `outside_projects`
  (harness folders and Chat projects, compared as resolved folders);
  "Trust folder" (v1 "Trust" still taken).

### Fixed

- **A usage limit names the account the request went out as.** After the
  person moved a conversation to another account (its project's pin, or the
  global account), Claude Code kept running in the old account's folder
  until a turn could restart it; when that account then hit its limit, the
  turn failed naming the turn's account ("The Claude Code account personal
  reached its usage limit") although the request went out as the folder's
  (team), so the Chat's limit card offered to leave the one account that was
  fine. The failure now names the pinned account the proxy signed the
  request for, else the account the folder Claude Code ran in holds (the
  global one for the slot, else the account whose own folder it is), read
  from a `tmux::accounts::list` asked when the turn ends, never a kept one,
  so a switch just before names the new global account; and no account when
  that can't be told, or for a `harness.config_dir` of its own, which may
  hold any sign-in. The move away from the exhausted account at the next
  turn is covered by the busy rule below: Claude Code lists a session that
  only shows its limit as an `idle`, `blocked` job waiting on nothing, which
  is not busy (a regression test drives that move end to end).

- **Removing a conversation rule that set a mode drops the mode too.**
  Removing "Always allow … all edits in this conversation" restarted Claude
  Code, but it came back in `acceptEdits`, approving edits and file
  commands with no card while the rules screen said otherwise: Claude Code
  2.1.348 resumes a session in the mode it last ran in (its daemon saves a
  mode changed while it runs among the session's flags, and the transcript
  gives it back once the daemon forgot it). The start after such a removal
  now has the daemon forget the session and passes `--permission-mode` with
  the mode the remaining rules give (`launch.mode_reset`), under the same
  Claude session id; none beside `harness.claude_args`' mode, a
  `bypassPermissions` default or the skip flag. A removed tool rule needed
  nothing: Claude Code never restores a session rule on a resume.

- **A restart never cuts running work, and `claude rm` never deletes a
  worktree.** Claude Code 2.1.347 lists a session that works on a turn as
  `busy`, which the worker took for idle (it looked for `working`): a new
  model, effort, account folder or removed permission rule could restart a
  session in the middle of a turn. Any status but `idle`, or a `waitingFor`
  (a permission, a dialog), now counts as busy, only in a row that still
  runs (an ended one keeps its last state); a job `blocked` only because the
  reply ended with a question does not. A running sub-agent (Agent tool) of
  the session counts too, while it writes its transcript (not after 10
  quiet minutes): the message goes to the running session, and the restart
  waits for an idle turn. Background shells and monitors hold no restart, the one
  that drops removed permission rules included; they end with it, logged. A
  daemon that cannot be asked holds it, logged as a warning. A stop that
  fails no longer starts a copy beside a session that may still run.
  `claude rm` also deletes the git worktree a session entered with
  EnterWorktree when it is clean; the worker now forgets a background
  session (after a restart, a move to another account's folder, a deleted
  conversation, a session started but never named) only once the daemon
  lists it ended in a readable row that names the conversation's own
  folder, where it last ran too, with a readable job record naming that
  folder and no worktree, and a transcript read to its end that leaves it
  in none. Anything unknown leaves it in the daemon's list (logged, with
  how to remove it by hand in the README), and a restart continues as a
  copy. A move waits for a listing it can read before it takes the old
  session for ended. The listing's interactive sessions (2.1.348 lists them
  with no `id`) are passed over, so one open in the same folder no longer
  makes the listing unreadable, which held every restart and every
  `claude rm`.

- **A session its daemon forgot starts with every flag.** A restart that
  changes the permission flags (or moves the conversation) has the daemon
  forget the session before the start; when that start did not happen (a
  Stop, or a restart on its sign-in that held right before it), the
  conversation still recorded the old start's options as if a daemon kept
  them, and a later turn asking for those options resumed Claude Code with
  no flag at all: without the worker's settings, and without the recorded
  permission flags. The record is now marked when a daemon forgets the
  session, and the next start passes every flag. The mark is the launch's
  version (`launch.version` 0 in `sessions.json`), the field every
  provider since the Chat harness checks before a start with no flag: one
  rolled back to, which ignores a field it does not know, starts the
  session with every flag too. A session its daemon no longer
  lists at all (the person ran `claude rm`, or the daemon lost it) does
  too, as the launch's one lookup of the session reads it (`claude agents
  --json --all`, the call that already said whether it runs: no other
  call, no other wait); a row about it the lookup cannot read changes
  nothing, and a lookup that fails fails the turn, as before (PR
  #2313 review). So does a restart on its sign-in, which reads it from
  its own one listing (`--all` now, bounded by its wait): there a row that
  may be the session's, of a running process, that cannot be read holds
  the restart as before, and an unreadable row of one that ended holds
  nothing.
  A row of another session (another id) that cannot be read no longer
  hides, for every session, whether the daemon lists it.

- **No Claude Code conversation asks for `/login`: the worker recovers from a
  sign-in error by itself.** The sign-ins are tmux's Claude Code accounts,
  signed in from the iii app or the ADE, but Claude Code's own sign-in errors
  ("Not logged in · Please run /login", "Invalid API key", a revoked OAuth
  token, any `authentication_failed` or `authentication_error`, a 401
  "Invalid bearer token", any "Please run /login") failed the turn with its
  words, and an iii agent whose sub-agent failed so told the person to run
  `claude` with `CLAUDE_CONFIG_DIR` and `/login`. Now a turn that ends on one,
  and was not stopped, asks `tmux::accounts::list` anew (never a cached
  token, for at most 3 seconds) where the conversation's account keeps its
  sign-in: the pinned account's folder, or `~/.claude` when it is the global
  one; the global account's `~/.claude` for a conversation that follows it.
  When the account is signed in there, Claude Code restarts there (moved
  first when that is another folder, with the rules of any move: an idle
  session waited for up to 10 seconds, a busy one never stopped, the copy
  when unsure) and the same turn runs again as `harness::retry` runs one: no
  new message, Claude Code goes on from its transcript (or gets the message
  it never got), and the turn ends once. The Chat shows one notice ("The Claude
  Code account Work's sign-in is in another folder now: Claude Code restarts
  there, and the turn goes on."), and an agent's sub-agent gets the same. Once per turn: a second sign-in error, or an account
  with no sign-in, fails the turn (`llm.generation_failed`, retryable) with
  words that say where to sign it in ("The Claude Code account Work is
  signed out. Sign it in from Claude Code accounts in the iii app or the
  ADE, then retry this conversation.", the global account's own words, or,
  with tmux not answering, that the accounts couldn't be checked). A slash
  command's turn and a cancelled one are never run again. Claude Code's
  sign-in words reach no one: not the turn's report (so the session's
  status line), its error row and detail, a notice, a command's output, a
  wake, or a Claude Code `Agent` sub-agent's result; the account errors'
  own messages point at the accounts in the apps instead of the tmux worker.
  tmux 0.4.0 also waits for a conversation at work on the new account's
  folder before it switches.
  A start of Claude Code that fails on its sign-in (`claude --bg` answering
  "Not logged in · Please run /login") runs the turn again the same way, and
  types the person's message once. Nothing is ever typed into the Claude
  Code that refused the sign-in: one that only waits on a dialog or a
  prompt restarts all the same, and one still at work after 10 seconds (a
  running sub-agent, a turn of its own) is never cut: the turn fails,
  retryable ("…could not restart on the account's sign-in yet: retry this
  conversation once it finishes."). A Stop during that wait ends the turn
  cancelled, and a new message during it ends the old turn failed, reported
  to the harness, while the new one runs (it used to be replaced and never
  reported, and the old turn's end closed the new one). Claude Code's late
  end of the refused turn no longer closes it while it waits. In notices, a
  command's output, a wake and a start's failure only Claude Code's own
  sign-in phrasing is replaced ("gh: not logged in (HTTP 500)" from a
  background task stays), and so is each text of a Claude Code `Agent`
  sub-agent's result, failed or not. Without the tmux worker, the expired or
  rejected sign-in errors and "not configured" no longer say to run `claude`
  and `/login`: they point to Claude Code accounts in the iii app or the
  ADE, which need the tmux worker. An account named "Claude Code" (tmux's
  first one) is named by its id in these words.
  The restart is decided where it happens, under the launch's lock: it is
  bound to the turn that asked for it, so a Stop or a new message that comes
  after the turn's end chose to restart, but before the restart, stops and
  starts nothing; "only waits on a dialog" is read from the daemon's listing
  taken then, so a Claude Code back at work after its dialog (or one the
  daemon cannot list) is never cut; for a conversation on the global
  account, tmux is asked again which account that is, so a switch while the
  turn waited restarts it on the new global account, and its notice, written
  once Claude Code restarted, names that one (signed out, the turn fails
  saying so). The 10-second wait for an idle Claude Code bounds each `claude
  agents` by what is left of it (one could take 20 seconds). A message sent
  into the turn while tmux is asked waits in the harness's queue, never
  typed into the Claude Code that refused the sign-in. A usage limit or an
  account failure the proxy saw while tmux was asked ends the turn on it,
  checked in the same look at the conversation that writes the outcome. A
  pinned account tmux no longer lists fails as any gone account
  (`harness.unknown_account`, "Choose another account"), not as one to sign
  in. A conversation in a `harness.config_dir` of its own is not restarted
  on `~/.claude`'s sign-in, which it does not read: it fails saying which
  folder's sign-in was refused, and to point `harness.config_dir` at a
  signed-in Claude Code folder or remove it (never to sign in by hand). The reply of a Claude Code `Agent`
  sub-agent that did not fail keeps its text: only lines of Claude Code's
  own sign-in errors are left out, with a line that claims nothing failed,
  and one that only mentions "/login" (a page) stays. The launch looks
  again at Claude Code while the 10-second wait lasts (each listing
  bounded by what is left of it, and by nothing more: a listing that
  answers after it restarts nothing), so one still ending the refused turn
  as it looks restarts once idle instead of failing the turn; with its
  terminal's client gone, the check that the session still runs is bounded
  the same way (it could take 20 seconds). A session the daemon does not
  list is not taken for an idle one, and one gone (no terminal client, no
  session listed) starts again at once. Claude Code 2.1.348 lists a process
  that refused its sign-in idle (checked live: a folder with no
  credentials, a 401 at the start of a turn or after a tool ran), so it
  restarts, only once its terminal shows its prompt with no choice of the
  person's (a permission dialog, any other dialog, one whose footer a hint
  such as "ctrl+d again to cancel" took, its options numbered or not, as
  the account question's "❯ Go Back": a prompt is one whose box closes
  under it, right under it or under more lines of a draft, several lines
  or one a narrow pane wraps, when the box's frame is right over it,
  Claude Code's mode and status lines below (a trade-off: a draft whose
  `❯` is on a numbered line with another numbered line in the box, "❯ 1.
  …" over "2. …", holds the restart as a dialog framed the same way does,
  the two being alike, holding the safe side); or Claude Code at work, as
  work began after the listing: its running spinner over the prompt's
  box, its glyph at the line's start, or indented with one of its own
  glyphs (never "*") and its clock or "esc to interrupt" right after the
  "…" (a code block's "* item…" or "* step… (5s)" in a reply is no
  spinner), tips under it ("✶ Lollygagging…", "✻ Harmonizing… (16m 46s ·
  ↓ 110.0k tokens)", read from Claude Code 2.1.348 and the tmux worker's
  screen, where "esc to interrupt" is only in the footer), or "esc to
  interrupt" in the footer under the box, which a narrow pane may cut;
  not a transcript line or a draft quoting those words), its sub-agents
  counted again once the terminal is read
  (those Claude Code reported started, not one still being set up, that
  wrote to their transcript within 10 minutes): a terminal that shows nothing
  yet, or cannot be read, is looked at again, and the restart holds at the
  wait's end, saying its terminal did not show in time what the session is
  doing (not that Claude Code is at work, even when a later listing does
  not answer); a dialog reads so under its
  hint even with its options pointed at by another mark (its question,
  options or frame under the last `❯`), and text typed at the prompt that
  starts as "1. …" is no dialog's options; one listed waiting
  restarts only when its terminal shows it waits on its sign-in (a dialog
  titled with its "Select login method" choice, as `/login` draws it, not
  one that only says those words in its body; the account question; or
  its prompt under its sign-in error line): one waiting on a permission
  prompt (listed `"permission prompt"`, or shown), or on any other choice
  of the person's, is never stopped. A
  turn held because the daemon did not answer in time (with nothing seen
  at work before), or did not list the session, says that rather than that
  Claude Code is at work, and so does
  one whose session could not be stopped, `claude stop` given only what is
  left of the wait (not its 30 seconds under the launch's lock; given up
  then, the session may still stop, or not). tmux not answering the restart's
  question in time is asked once more, within the wait: a launch that
  gets to the restart after it does not ask, and one whose question gets
  no answer by then is not asked again; both hold as late. A Stop while
  the launch decides, tmux is asked (for the account at a restart, or for
  a pinned account's folder at any turn's start, the start after a trust
  card included, even when tmux answers), the launch waits for another of
  the conversation's, Claude Code's daemon is asked (by the restart:
  whether the session is idle yet, whether it runs, what it does, whether
  it ended; by any launch: whether the session runs) or its terminal is
  read, Claude Code stops (its `claude stop` still pending, for the
  restart or for any turn's: another model, another folder) or the
  restart moves the conversation to its account's folder ends the turn
  cancelled at once, not failed nor after the Stop's grace (each step
  still runs to its end, and one that fails after the Stop does not fail
  the turn), and starts nothing. The session is left as those steps left
  it: running when the Stop came before Claude Code was stopped, or when
  its `claude stop` failed; stopped once that stop went through, and the
  next turn starts Claude Code again as any. A Stop after the daemon forgot
  the stopped session (to change its permission flags) leaves no Claude
  Code running and no daemon keeping the old options (the version 0.9.1
  went on to its flagged start): the next message starts it with every
  flag; nothing waits on the old options after a Stop. The turn is checked again
  before anything of the session changes, right before the conversation
  moves (after the old folder's daemon said the session ended and tmux
  said where the account's sign-in is, last) and right before Claude Code
  starts. A pinned account's folder is asked of tmux only under the
  launch's lock, within the wait (the ordinary 15-second question before
  it held a restart that long past it), and a daemon's answer read after
  the wait, while the restart waits for Claude Code to be idle, decides
  nothing, nor what the hold says (the last one in time stands). A restart with no session to stop that
  gets to Claude Code's start only after its wait (another launch of the
  conversation, or tmux, held it) starts nothing ("…it could not start
  again within the wait that follows the error…: retry this
  conversation."). A Claude Code that could not be stopped for the restart
  is asked of its daemon only within what is left of the wait (it held
  the launch's lock for minutes when the daemon did not answer), and so is
  the old folder's daemon before a restart moves the conversation (no
  answer, or still listed, and it holds, nothing moved); an answer read
  after the wait confirms nothing. A Stop or a limit once the conversation
  moved leaves it in its account's folder, where its next turn runs. A
  pinned account restarts where the turn's end found its sign-in (the
  slot while it is global, else its own folder), and only there: one the
  launch finds elsewhere (made global since, or another account made
  global, either way) holds before anything changes, the conversation
  left where it ran ("…while Claude Code was restarting on it the account
  became the global one or stopped being it, so Claude Code did not
  restart on it: retry this conversation."; the next message finds the
  account where it is then). tmux is asked again, within what is left of
  the wait and only within it (no answer by then, or a later one, and it
  holds as late), right before the conversation moves and right before
  the start, for either folder: the sign-in elsewhere by then
  holds it the same way, the conversation left where it ran when the
  change came before the move. Those answers are what holds: a switch
  during the move leaves the conversation copied into the folder it moved
  to (a move never deletes), its next turn moving it to where its
  account's sign-in is then; one after the last answer, before Claude
  Code reads the folder's sign-in, is not seen, as at any turn's start
  (the stream proxy still decides each Messages API request's sign-in by
  the conversation's account). The worker's words for a turn that does
  not run again (it held, or its account has no sign-in, found at the
  turn's end or at the restart) stay as written, whatever the account's
  name quotes: an account named "Invalid API Key Lab" no longer turns
  those words into "…refused the sign-in again after it restarted…". A `harness.config_dir` that names a pinned account's
  folder (by its path, or the same folder on disk) is never restarted in
  either.
  A usage limit or an account failure the proxy saw while the restart asked
  tmux ends the turn on it: never overwritten by the account's signed-out
  words, never followed by a restart. A pinned account is asked for again
  at the restart, folder and sign-in together: one made global meanwhile in
  a worker whose `harness.config_dir` names a folder of its own fails the
  turn, before anything stops, rather than restart there. An account with
  no folder fails only the turn that asked for it, never a new one that
  replaced it while tmux was asked; the account question, after a turn's
  message or while a launch waits for the turn's prompt, is settled for
  that turn (one replaced before its folder is asked, or while it is,
  records, types and stops nothing, and one stopped meanwhile types
  nothing: the turn checked again in the same update that claims the
  copy). A launch is the turn's it was started for (the turn's own,
  or the trust card's answer, carried through the launch's checks): a turn
  replaced before its launch began, or while the folder was trusted, no
  longer starts Claude Code with its model, effort or permission mode for
  the turn that replaced it, and a trust card answered on the card (no turn
  running) yields to a message's turn that runs by its start, as does one
  whose answer comes while a turn with a message of its own runs (its
  settings recorded as the turn is created); an agent's sub-agent's card,
  answered while the turn that asked runs on, starts Claude Code for it. Claude Code's error lines are those its
  error opens, or follows a label that ends in ": " ("Step 2 · Please run
  /login first" is not one); in a failed `Agent` result each one, in Claude
  Code 2.1.348's words ("Agent terminated early due to an API error: Failed
  to authenticate. API Error: 401 …"), says its sign-in was refused (once
  for a run of them, each line keeping its ending), and the result's other
  lines (what the sub-agent did first) stay. A turn held by the account
  question whose session could not be stopped no longer sends the person
  into Claude Code's terminal (`claude attach` in its folder): it says to
  retry the conversation, and that Claude Code accounts in the iii app or
  the ADE show the account's state; one whose stop failed (or timed out)
  asks Claude Code's daemon for up to 5 seconds (the liveness pass waits
  on it, where a hanging daemon held it for minutes): the session gone, it
  says it ended, to send the message again; still listed, that it still
  waits; no answer, that the worker could not confirm the session ended.

- **An iii agent's Claude Code sub-agent no longer ends its turn when a card
  opens.** The asking turn ends there so the apps can answer by the next
  message, but only the person answers a sub-agent's cards, on the card. In a
  sub-agent, that end told the agent the sub-agent had finished (the
  harness's child report) while Claude Code only waited on the person, so
  the agent sent it work again; and it started the agent's next queued
  message, which the sub-agent must refuse while the card waits (`accepted:
  false`), so the harness failed that turn for good and told the agent
  "child ended … status=failed", while Claude Code went on and finished
  later with no report to the agent. The turn that asked now runs until
  Claude Code ends its work: the card's answer goes on in it, and the
  agent's messages wait in the harness's queue meanwhile. The person's own
  conversations are unchanged.
- A permission dialog with no card (claude-artifacts' `read_all_comments`,
  whose hook answer Claude Code 2.1.346 does not take) keeps its terminal
  card while it waits. The dialog was read as the screen's last 16 lines,
  which took in the blinking "● Calling …" above its frame: every blink made
  it another dialog, so the card opened only when a few looks in a row
  caught the same blink (minutes apart), was withdrawn as `replaced` a
  second later, and each withdrawal opened an "Answered in the terminal."
  turn that ran until the next card. A dialog now reads from its own frame
  (the rule from the terminal's first column nearest above its footer, not
  a line of `─` inside it nor a `▔` rule further up) and is timed by its
  identity, which leaves out a line's leading `●` (a dialog with no frame
  is read with the lines above it). Its card goes only when two looks in a
  row find it closed or replaced: a hint Claude Code draws in place of its
  footer ("ctrl+d again to cancel"), however long it shows, closes nothing,
  for a terminal card, a hook card's watch on the terminal, or a failed
  relay (another footer under the same lines is another dialog). A terminal
  card's Stop waits for its dialog drawn whole (a hint or a redraw torn
  halfway may hide it a moment), and says so in a notice the apps show
  when it pressed nothing.
- A card the person answers by message (an app on a harness with no
  `ask::answer`) is answered only when it is the conversation's one open
  card: with several, the message answers none and a notice says to answer
  each from its card or in the terminal (it took the newest before).
- The Chat's message no longer shows twice, with a second turn, when Claude
  Code's hook opens a card before the prompt's line reaches the transcript.
- A card whose hook Claude Code drops because the person pressed Stop is
  withdrawn as `turn_stopped`, not `hook_gone`.
- A dialog that holds back a new session's prompt gets its terminal card
  within seconds, not when the launch gives up after 45 s; the card leaves the
  dialog's frame out, and a terminal card an earlier worker left open is
  withdrawn (`hook_gone`) instead of staying beside the new one.
- "Allow all edits in this conversation" holds after a restart: Claude Code
  2.1.346 resumes with `permission_mode: acceptEdits` but asks for an edit
  anyway, with nothing to match; the rule now re-arms for an edit inside the
  conversation's folders. A hook card whose hook did not ask again after a
  restart is withdrawn when its dialog gets a terminal card (the worker
  attaches to a session whose cards are still open), and Claude Code's
  overwrite prompt counts as a permission dialog.
- Permission review round:
  - A conversation rule re-arms only for the tool it was allowed for and
    exactly its entries: a request that needs more (a folder besides the
    rule) or less asks. "Allow all edits" re-arms for any edit tool, only
    inside the folders it was approved in, symbolic links resolved.
  - A removed conversation rule stays "removing" until Claude Code is known
    not to hold it: a daemon that does not answer `claude agents`, or lists
    the session in a row the worker cannot read, is asked again at the next
    idle point instead of the rule being dropped. It is "removing" from the
    moment the remove is asked, so a turn that starts while the daemon is
    asked never arms it again. Until the session restarts, a new PreToolUse
    gate (`hook --gate`, matcher `*`, 5 s timeout, never held through a
    worker restart) answers `permissionDecision: "ask"` for every call the
    removed rule would still allow (a removed "accept edits": every edit and
    every shell command, the mode also approving common file commands), so
    Claude Code asks again; every other call gets no answer. While the
    worker is away (or answers the gate in no less than 3 s, or does not
    know the Claude session), the gate answers the same from the removed
    rules the worker keeps beside its socket (`hook.removing.json`; a
    remove fails until that file holds the rule, and a file the worker
    cannot read is left as it is). No hook lets a copy on its way take the
    id of a session that file names, nor any id while the file cannot be
    read (the gate then asks for every call of such a session). A conversation's ledger that cannot
    be read is never taken for an empty one: nothing writes over it, a
    remove fails, and the gate asks from the file what it held. The rule's
    `removeRules` and `removeDirectories` go with every allow until then (a
    mode's reversal once, and only once the ledger records it). An idle
    restart whose stop is not confirmed attaches to the session again. The idle restart never stops a session the
    daemon lists working or blocked, or one whose turn started meanwhile,
    and a finished background shell no longer keeps it from coming; it runs
    on a loop of its own, so a slow daemon does not hold up turns' liveness.
  - The ledger is one file per conversation named by the id's SHA-256 (two
    ids no longer share one), read and written under one lock (a card's
    rule and a removal made at once both stay); a settings file someone
    else changed while the worker wrote it is read again; temporary files
    are the owner's only from their creation; a folder that cannot be
    opened fails a write before the file is replaced (a failed sync after
    the rename is logged). Removing a deny or an ask
    keeps the who and when of an allow with the same text.
  - An Always chosen in the Chat that Claude Code took only in its terminal
    (the worker's "Yes" allows once) is kept: a project rule is written into
    `.claude/settings.local.json` by the worker, a conversation rule stays
    in the ledger and re-arms.
  - Claude Code's "Overwrite file" dialog is a Write's own, so an answer
    given there, or one Claude Code did not take from its hook, is seen.
  - The terminal relay and the terminal card's Stop compare the whole
    dialog (an option row's selection marker aside; spaces in a path or a
    command count): an answer or an Escape never goes to a dialog drawn
    meanwhile. Try again answers only the dialog the failed relay was for:
    another in its place (the next call of the same tool) gets no keys, and
    the relay ends as that dialog closed. A dialog that closes with no
    outcome on the screen is `closed_in_terminal`, never `allowed`; a
    failed relay whose dialog went with a Stop is withdrawn `turn_stopped`
    (`applied` with that detail on a harness that cannot withdraw an
    answered card). A Try again that gives the answer reports what it gave
    (`allowed`, `denied`). How a relay ended stays with the worker until
    the harness takes the report: it is sent again (off the terminal tick,
    one report at a time per card, up to 10 times with a growing wait, then
    by Try again), never the keys, and newer failed relays do not push it
    out. A second Try again while one
    runs (or its outcome is reported) waits and answers its outcome; each
    key of a terminal answer goes from a screen that still shows its
    dialog. A relay answers only the dialog its card was raised by (shown
    when the answer came): one drawn since, also while the relay waits for
    Claude Code to take the answer, gets no keys (the relay reports what
    the terminal shows, never the answer), and with none seen then
    the relay fails with the attach command. A terminal card's
    Stop the terminal did not take says so, with the attach command. "The rule … is kept for this conversation" only when
    the ledger holds it; otherwise the notice says Claude Code asks again.
  - Risk marks: more MCP write verbs (confirm, save, share, submit, approve,
    deploy, run, execute, upsert, put, start, restart, transfer, release…),
    camelCase tool names and server names matched; `rm` however it is
    written (`/bin/rm`, `\rm`, `sudo`, `$( )`, backticks), `find -delete`,
    `git push -f`, `git reset --hard`, `git clean -f` are destructive, also
    behind the shell's own words (`do rm`, `then rm`), and so is output sent
    over a file (`>`, `>|`, `&>`, `2>`, also inside a quoted `$( )` or
    backticks; not `>>`, `2>&1`, a device or a `$(( ))` comparison);
    curl, wget, ssh, scp, rsync to a host, nc and git clone get `network`
    ("Reaches ‹host› on the internet."), code piped from the internet to a
    shell or an interpreter, also through `env`, `sudo`, another stage or
    `|&`, gets `network` "Runs code downloaded from the internet." (`curl … ||
    bash x` does not). An MCP tool named with a read verb first
    (`read_comment`, `get_release`) is a read: comment, reply, post,
    release, share, run, set, merge, deploy and archive are things there,
    and a read of other people's words gets `others_content` even when the
    tool also changes something.
  - Only Claude Code's "accept edits" mode is forwarded by an Always choice
    (never `plan` or `bypassPermissions`); a choice that also allows the
    call's rule or a folder reads "Always allow this and all edits in this
    conversation".
  - No Always choice on a danger card: a mark with tone danger (code
    downloaded and run, words other people wrote) or a shell command that
    deletes leaves only Allow once and Deny (`always: none`).
  - One sanitizer for every card text built from tool input or the
    terminal, and for notices: no control, bidi or other invisible
    character (Unicode's default-ignorable ones: the Arabic letter mark,
    the word joiner, soft hyphens, tag characters…). An edit that inserts
    into empty text removes no line; a Write whose shown first lines were
    cut short is `truncated`.
  - Inside or outside the project is decided on resolved paths (symbolic
    links, `..`); a path that cannot be resolved is outside. A file rule
    Claude Code suggests outside the project (`Read(//<folder>/**)`, which
    it suggests for `cd <folder> && …`) marks the command outside too.
  - The 12 KiB cap covers the whole `permission` object (plain line, marks,
    rule texts, folder, details), never cutting what a choice sends.
  - Words typed as the answer choose an option only when they are its label
    (any case): "yes" or "allow" deny with the words as the note.
  - Settings files are written through a symbolic link to its target, synced
    with their folder; a removal id reaches only `permissions.allow`, `deny`
    and `ask`.
  - A rule recorded while a remove waited for the daemon is kept; the
    attach command quotes the session id; a hook card is never withdrawn
    for a hook that arrived while the worker listed the cards, and a
    resumed worker withdraws (`hook_gone`) the hook cards no hook came back
    for; a prompt the Chat sent is expected for 30 s after its card ended
    the turn, not until the next prompt.
  - A message answers a card only when the harness lists no other open card
    in the conversation or its sub-agents; when a list fails it answers
    none, and a notice says the waiting questions could not be listed. The
    worker reads every page of open cards (`state: "open"`, 200 a page).
  - A terminal card goes (`answered_in_terminal`) when another dialog takes
    its dialog's place, and the new one gets a card of its own; none opens
    for a dialog that closed while it was set up or while the cards were
    listed, nor while the harness cannot list them. A terminal card opened
    while a launch waits for Claude Code's prompt keeps the launch's turn
    (its message is still to type), and a message sent then waits in the
    queue (the card's answer or Stop moves the launch on); Stop on it ends
    that turn as cancelled, with nothing typed. A
    resumed worker that withdrew a stale terminal card attaches to the
    session, so its dialog gets a card again. No trust card opens for a
    turn the person stopped while the folder lookups ran.

- **Background shells and monitors** (chat-harnesses H26): the harness declares
  `capabilities.background` and registers `claude-code::background::list`, `::read`,
  `::stop` and `::on-changed` (internal), with acp-client 0.1.9's wire, so the Chat's
  background tray works for `claude-code` conversations. The worker follows each
  conversation's background Bash calls (`run_in_background`, or moved there with Ctrl+B)
  and Monitor calls from the transcript it mirrors (a sub-agent's included, as
  `transcript_session_id`) and from the `.output` file Claude Code writes for each task:
  a shell's output, a monitor's lines as events, the end from Claude Code's
  `<task-notification>`, a TaskStop result or the file's ending, and `lost` when nothing
  writes a shell's file, a monitor's process is gone or its deadline passed. `stop`
  signals the task's own process group (`SIGTERM`, then `SIGKILL` 3 s later), found by
  the process that writes the shell's file or by the monitor's command and Claude Code
  session, never another process, and answers `via: "signal"`. Items are saved with the
  conversation and followed again after a restart, including what ended meanwhile.
  Claude Code reports a task stopped that way as a failure ("failed with exit code
  144"), so the background sessions' settings gain a UserPromptSubmit hook: when the
  prompt Claude Code hands its model carries the notification of a task the person
  stopped from the Chat, the worker adds a note for the model (`additionalContext`) that
  the person stopped it, it did not fail and it is not to be started again unless asked,
  and the Chat's line for that turn says the task was stopped from the Chat.
- **Messages while Claude Code works** (chat-harnesses H24): the harness declares
  `capabilities.steer` and registers `claude-code::harness::steer`. A message the Chat
  sends while a turn runs is typed into the session at once, as Claude Code's terminal
  does, so its model reads it at its next step; with harness support for `steer` the send
  answers `merged: true` instead of waiting in the queue for the whole turn. The worker
  answers before it types and refuses, leaving the message to the harness's queue, when
  the turn is not the running one, is being stopped or has not shown its own prompt yet,
  runs a slash command, Claude Code is starting or shows a dialog, the conversation is a
  sub-agent's, or a question card waits for its answer (which then arrives as a turn of
  its own). Claude Code's copy of the message (a `queued_command` attachment, or its next
  prompt when its turn ended first) is matched by its text, so the Chat shows it once and
  opens no "typed in the terminal" turn for it; a turn end that finds one on its way holds
  the turn once, and after a Stop a turn opens to follow it. Messages are typed in the
  order they were sent, matched also when Claude Code runs them in one prompt with lines
  typed in its terminal (those lines open their own turn) or when they look like one of
  Claude Code's notes, and saved with the conversation, so a worker that restarts (a
  deploy) still recognizes them instead of showing them a second time. One that never
  reaches Claude Code (Claude Code started again or exited, the worker stopped before
  typing it, a Stop it dropped) is said in the Chat, and holds no later turn's end. An
  older harness never calls it: messages wait in its queue, as before.

- **A sub-agent the main agent resumes shows as running again.** A message the main
  agent sends to a finished sub-agent (SendMessage to its id) resumes it in the same
  transcript, but its child conversation stayed `done`: a finished child was never looked
  at again, so the Chat showed it as finished while it worked, and its new lines (the
  message, its replies) never reached it. Now a finished sub-agent whose transcript grows
  is looked at again: when Claude Code wrote its `.meta.json` again without `finished`,
  its conversation reads `working` again and is followed until it finishes once more; a
  new run that already ended is read and stays finished. The main agent's message, which
  Claude Code writes as a meta line from the coordinator, now shows in the child
  conversation. And a conversation moved to its account's folder (H25) no longer leaves
  its sub-agents behind: each child read the transcript it was opened on, in the old
  folder, whose copy no longer changes; it now follows the main conversation to the folder
  Claude Code writes in.
- **A sub-agent stopped by a Claude Code restart no longer shows as running for good.**
  A sub-agent whose Claude Code process ends under it (a restart, a move to the account's
  folder, a crash) never gets `finished` in its `.meta.json`, so its conversation stayed
  `working`. Now it reads `done` with the reason `stopped` when Claude Code says so in the
  main transcript (a `<task-notification>` for it with a status other than `completed`,
  queued or delivered; one older than the sub-agent's newest line does nothing), when the
  worker starts Claude Code again for the conversation (sub-agents last written before that
  start), and when the worker restarts and finds the conversation's Claude Code no longer
  running, or running in a process (`ps -o etime=`) that started after the sub-agent last
  wrote. A later resume revives it as above. The transcript's time and the start are
  compared as precisely as the file system keeps them: in whole milliseconds, a sub-agent
  last written just before the start, in the same millisecond, stayed running.
- **A permission answered in the Chat no longer leaves the turn waiting on Claude Code's
  terminal** (chat-harnesses H19). Claude Code 2.1.346 does not take the hook's answer for
  a tool that asks the person each time, such as claude-artifacts' `read_all_comments`
  (it reads what other people wrote): its dialog stayed open and the turn hung. When the
  same dialog about that tool is still open a moment after the answer, with no other card
  waiting, the worker chooses the person's answer there ("Yes", or "No" for a denial,
  never "don't ask again"), waiting for each redraw, and says so in the Chat; a denial's
  words go to the conversation as the person's next message, since a "No" in the terminal
  stops Claude Code. When it cannot, the Chat says how to answer in the terminal. A
  cancelled card is never answered there. Permission dialogs ("… · esc to cancel") now
  count as open dialogs, so nothing is typed into them.
- **A conversation moved to another account's folder no longer hangs** (chat-harnesses
  H25). Claude Code 2.1.346 does not continue a session another account started: resumed
  in a folder signed in as another account, it holds the first message and asks "This
  session belongs to another account" (Exit Claude Code, Change login, Copy to `<account>`
  and continue), then "Copy this session to `<account>`?" (Continue, Go Back). The worker
  took the question's `❯` for the prompt and typed the message into it, whose Enter chose
  "Exit Claude Code" and left its terminal client in the agents list; it counted the session
  as busy (`blocked`), so a turn never moved it back; and the turn waited for good. Now the
  worker answers the question when the session runs in the folder of the conversation's
  account (copy, continue; each key waits for Claude Code to draw the selection again), says
  so in the Chat, and follows the copy, which Claude Code writes under a new Claude session
  id: the first hook, stream request or listing that names an unknown id for it is the
  copy's, so its cards and live text reach the Chat from the start. The message waiting in
  Claude Code then runs. A session held by the question is not busy, so a turn that wants
  another folder (the account that started it, say) stops it and moves it there; a turn held
  by a question that is not the worker's to answer, or that it could not answer, fails and
  stops the session, so the held message never runs ahead of the next one. A slash command's
  watch leaves the question alone. Nothing is typed while a dialog shows at the bottom of the
  terminal: one the Chat cannot answer fails the turn with its text and the `claude attach`
  command to answer it. A turn whose prompt Claude Code has not shown asks the daemon every
  30 s, after a minute, whether its session still runs, and ends as "Claude Code exited."
  when it does not.
- A model's context window (`context_window` in `claude-code::harness::models`,
  the size the Chat's meter reads) is where Claude Code auto-compacts that model,
  resolved as Claude Code 2.1.346 does: `CLAUDE_CODE_AUTO_COMPACT_WINDOW` from the
  settings' `env` block first (`400000`, `400k`, `1m`, `1,000,000`; below
  100,000 reads 100,000), then the model's own `modelSettings` entry (its id, an
  alias such as `haiku`, or its `[1m]` key; `"auto"` is the model's full
  window, over a top-level value), then the top-level `autoCompactWindow`, else
  the model's full 1M; whole numbers of at least 100,000 only, and never above
  the model's 1M. Before, only a per-model number counted: a Sonnet 5.5 or Fable
  5.2 conversation read 1M on a machine whose settings set the variable to
  400,000 (Claude Code compacts it at 400k), a top-level `autoCompactWindow` was
  never read, and a string such as `"300000"` counted though Claude Code ignores
  it. The QA's Haiku 5.5 (400k here, 1M on the VPS) was right on both: each
  machine's settings say so.
- A running sub-agent whose child conversation reads another status than
  `working` (harness 1.17.0 wrote `error`, "This conversation's turn was lost",
  over every live sub-agent) reads `working` again on its next transcript
  line, and `done` when it finishes as before. While a sub-agent's transcript
  grows, its stored status is read back (`session::get`) at most every 10 s,
  and `working` is written only when it reads otherwise; a sub-agent that
  finishes meanwhile still ends `done`.

- **A conversation pinned to a Claude Code account runs Claude Code signed
  in as that account** (chat-harnesses H25). Claude Code used to stay signed
  in to the global account and only its Messages API requests were re-signed,
  so its transcript, `/status`, `/usage`, the claude.ai connectors, its other
  endpoints and any request the proxy could not tie to a conversation went
  out as the global account. Now a pinned account that is not the global one
  runs in its own folder (`tmux::accounts::list`'s `dir`, asked at each turn
  that types): every `claude` the harness runs for the conversation (`--bg`,
  `agents`, `attach`, `stop`, `rm`, the folder-trust run) gets
  `CLAUDE_CONFIG_DIR=<dir>`, and its transcript, sub-agents and context
  window are read there. The global account, a pin to the account that is
  global now, and no account run in `~/.claude` (or `harness.config_dir`) as
  before. `sessions.json` keeps each conversation's folder (`config_dir`, and
  the folder of its launch), so a restart finds its background session in
  that folder's daemon.
- When a conversation's folder changes between turns (another account, the
  project's pin, or a switch of the global account), its idle background
  session ends and the same conversation goes on in the new folder: the
  transcript (and its `<uuid>/` folder) is copied there unless both share it,
  both daemons forget the session, and it starts with every flag, keeping
  its Claude session id. Nothing either folder had is lost: a copy there
  that holds the whole conversation and more is kept, and one that went
  another way is set aside as `<uuid>.jsonl.diverged-<ms>`. The old session
  must have ended and the transcript must be there before any daemon forgets
  it, so a step that fails leaves the conversation where it was, to move at
  the next turn, never running twice. An account tmux does not know, or one
  signed out, fails the turn before Claude Code starts, with the same
  account failure card as before.
- A turn never stops a session Claude Code is busy in (working, or waiting
  on a question or a permission: a `blocked` job with an `idle` status), for
  a move or for another model, effort or setup: the message goes to the
  running session, and the restart waits for a turn that finds it idle.
  Before, another model or effort stopped a session that was still working.
- The stream proxy still signs a pinned conversation's Messages API
  requests with its account's token, now a safety net for the moments its
  folder does not hold that account.
- The attach command the harness shows (`claude-code::sessions::list`, the
  notice a start writes) names the folder:
  `env CLAUDE_CONFIG_DIR=<dir> claude attach <id>`.

## 0.4.0

The worker is also a Chat harness: `claude-code` runs a Chat conversation in
the interactive Claude Code CLI itself, in Claude Code's own background
sessions (`claude --bg`), on the conversation's Claude Code account. Needs
harness 1.17.0 or later, which resolves accounts and retries for foreign
harnesses (`capabilities.accounts`, `capabilities.retry`); an older harness
runs every conversation on the global account and refuses `harness::retry`.

### Added

- **The `claude-code` harness** (`src/cli`, Linux and macOS): registers
  `claude-code::harness::{describe, turn, cancel, answer, models, commands}`,
  the `session::on-deleted` observer `claude-code::on-session-deleted` and
  `claude-code::sessions::list` (the command to open each conversation in a
  terminal, `claude attach <id>`). Replies stream token by token through a
  local proxy; AskUserQuestion, permission prompts and the folder-trust
  question become Chat cards; sub-agents become child conversations; the
  Chat's model and effort restart the session with `--model` and `--effort`;
  attachments are saved and named in the prompt; a prompt typed in the
  terminal becomes a Chat message. Its models and replies are filed under
  this provider (`claude-code`), so the Chat's Claude Code account controls
  apply to them.
- **Accounts.** A turn's `account {id, source}` (the harness's D139
  resolution) decides each request's sign-in: the global account goes out as
  Claude Code sends it; any other account's requests to the Messages API get
  that account's token from `tmux::accounts::credential` and lose
  `metadata.user_id`. No token is a refused request and a failed turn, never
  another account's token; a pinned account with no proxy running (off, or
  not started) fails the turn (`harness.accounts_unavailable`) before Claude
  Code starts. The describe declares `accounts` even then, so the harness
  still names each turn's account and a pinned conversation never runs on
  the global sign-in.
- **Usage limits and retry.** A 429 the subscription backend rejected fails
  the turn with the `llm.usage_limit` row (`details {usage_limit, window,
  resets_at_ms, account}`) the Chat's limit card reads, and reports the same
  `failure {code, retryable, details}` to `harness::turn::report`, which
  `harness::status` answers; an API error Claude Code writes fails the turn
  with its text. A turn with `retry: true` (`harness::retry`) types
  `continue`, so Claude Code goes on from its own transcript on the newly
  resolved account; a turn that failed before it typed the person's message
  reports it `undelivered`, so the harness's retry hands that message over
  again. With `stream: true` a debug log names the organization
  each Messages API answer came from (never a token), to tell which account a
  request went out as.
- At start the turns left running are resumed once the harness answers
  `harness::status` (asked again for up to 30 s): the engine starts both
  workers together, and the harness can come second.
- **`config.yaml`'s `harness` block** (`enabled`, `claude`, `claude_args`,
  `config_dir`, `state_dir`, `stream`, `proxy_port`, `compact`). A file that
  cannot be read or parsed (a symlink whose target is gone among them), or
  an unknown key in the block, turns the harness off with a warning (nothing
  at the path is the defaults). Other keys are still ignored with a warning.
- `provider-claude-code hook --socket <path>`: the hook command the harness's
  Claude Code sessions run.

## 0.3.1

### Changed

- The provider's display name is "Claude (subscription)" (was "Claude Code
  (subscription)"). In the Chat, Claude Code is a harness, the agent loop that runs a
  conversation (tech-specs/2026-12-chat-harnesses); this provider only serves Claude
  models on the subscription's sign-in. Its id stays `claude-code`.

## 0.3.0

Turns run on their own Claude Code account, and an account's usage limit is
told apart from a busy moment. Needs llm-router 1.6.0. Earlier versions were
published from `main` without a changelog.

### Added

- **Accounts from the tmux worker.** When the tmux worker registers
  `tmux::accounts::credential` (found with `engine::functions::list
  {include_internal: true}`, kept 30 s), every token comes from it: a stream
  uses `provider_options.account`, the account the harness froze on the turn;
  a stream without one, model discovery and token counting use the global
  account, named by `tmux::accounts::list`'s `global` id. Tokens are cached per
  account until a minute before they expire, and an answer that arrives after
  the account's token was dropped is never cached. tmux's answer must name the
  account asked for. The source sits behind an
  `AccountSource` trait (`src/accounts.rs`), so the accounts can move into this
  provider later without touching its callers.
- **A 401 asks once more.** On a 401 with an account's token, the provider drops
  that token, asks tmux again and sends the request once more with a different
  token; a 401 that survives is `auth_expired` and names the account, while
  tmux giving no token on that second ask keeps its own kind (`busy` stays
  `transient`). Streaming, discovery and token counting all do this.
- **Usage limits.** A 429 whose `anthropic-ratelimit-unified-status` is
  `rejected` is the account's usage limit: the error frame stays `rate_limited`
  and carries `error_details: {usage_limit: true, window?, resets_at_ms?}`
  (`five_hour` or `week`, from the representative claim; the reset in
  milliseconds), which the router never retries. Any other 429 is the plain
  `rate_limited` it was.

### Changed

- **No vault while tmux holds the accounts.** The provider then neither reads
  nor writes the `auth-credentials` vault, and skips its boot import of
  `~/.claude/.credentials.json`. tmux's refusals become the turn's error:
  `not_signed_in` and `token_expired` are `auth_expired`, `busy` is
  `transient`, `unknown_account` is `permanent`.
- **A pinned account never falls back.** A turn pinned to an account runs on
  its token or fails as `transient`: without the tmux worker, or while its
  function list cannot be read (tried three times, never taken for absence),
  it never runs on the `~/.claude` token of another account.
- Without the tmux worker, calls on the global account get their credentials
  from the vault or `~/.claude` as before. The boot import of `~/.claude` runs
  only when the tmux worker's absence is confirmed.
- Tokens never appear in `Debug` output (`AccountToken`, `Credential`,
  `ClaudeCodeConfig`, a failed count).
