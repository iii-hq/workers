# Changelog

## Unreleased

### Added

- **An agent asks for a key, a password or an address with a private form**
  (`secrets::form::ask`). The conversation gets a card with the form's name;
  what the person types goes to the `secrets` worker and to the one worker that
  uses it, and the agent hears that it is there and what to call it. What
  workers say (answers, errors, observed events, a validator's or a condition's
  reason), what an agent writes to another chat, and the title that another chat
  is told, is searched for the values before it is written or sent to the model;
  when `secrets` can't check it, or when an answer lists many guesses, it is
  held back and the agent is told so. After the first such list, that
  conversation and those its agent opens get no list shaped like a stored key or
  password, with one in it or without. All that schedules and scripts send and
  open counts as one conversation for this. While `secrets` does not answer, the
  person reads that answers are held back, a worker's `harness::send` fails
  instead of being taken in, and conversations that observe with `filters` hear
  afterwards in which time events may be missing. The form waits in "Needs you"
  (`kind: "form"`), can be put off, and is erased with its conversation where
  the person chose that. Only for iii's own agents: another harness hears
  `NOT_HERE` and sends the person to Settings, Private. An agent that runs
  commands on that computer could still look for the value there.
- An observer's `filters` other than `$eq`, `$exists` and a short `$in` are
  compared by the harness and not by the engine, on the call without private
  values. An observer whose filter does not match is not delivered, as before;
  the engine's own count of its deliveries can be higher.
- **Agents write to each other** (`tech-specs/2026-12-agent-messages`):
  `harness::tell` sends a message to the agent of another chat, in any harness and
  account, and `harness::peers` lists the chats it can reach. An agent at work reads it
  at its next step, a free one starts on it, and the reply comes back as a message.
  Chats of one project write freely; between two projects, and to a chat that runs
  without asking, the person is asked the first time, on the card held messages have.
  A hand-off now calls such a message a teammate's, not a notification.

- **A call made for a conversation while no turn makes it** (internal):
  `harness::outside::call|judge|asked|answer`, for the `cockpit` worker, whose widgets are
  written by agents. The call is held to what the conversation itself may do: its policy
  and limits, the approval gate and the other hooks. What the person has to allow answers
  `asks` with an id, good for five minutes, once, and for that very call; their app reads
  the question from the harness and gives the answer to it, never through the worker that
  asked. What a widget observes, the harness observes for it (`harness::outside::feed`), by
  the rules of the agent's own `harness::observe`, asked again while it goes on; what
  another conversation was answered isn't passed on. Nor is a private value, in an answer, an
  event or a refusal. No agent calls or observes any of them.

- **Every profile asks for a key with a private form.** What the prompt said of
  `secrets::form::ask` is no longer in the default prompt, which a profile replaces. The
  harness adds it after the prompt of a conversation that can ask one: the function is on the
  engine, the policy offers it and a person answers, also one that `harness::spawn` begins
  without a parent turn. It goes under the profiles that a person or another kit wrote, too.
  Their files, and what the directory shows and exports, don't change. A conversation from
  before this goes on being told. Sub-agents, which can't ask, are no longer told to.
- **An agent knows when to show a widget.** iii's own prompt, and iii's own profiles as they
  came, end with a few words on it in a conversation that can write one: `cockpit::widgets::write` is
  on the engine and the policy offers it. The conversation's first prompt decides, for good.
  A prompt or a profile that a person wrote or edited stays as it is.

- **The Chat shows what an iii agent left running** (chat-activity D8). iii's
  row of `harness::harnesses::list` says `capabilities.background: true`, and
  `iii::background::list|read|stop|on-changed` (internal) give the commands of
  `shell::exec_bg`, a conversation's and its sub-agents', in the wire Claude
  Code's already have (chat-harnesses H26): the apps show them, their output as
  it comes, and stop them. A job whose shell worker restarted is `lost`, not
  running for ever. An older shell worker, or none, is an empty list. Agents
  cannot call these, nor the shell worker's `shell::background::*` behind them.
  A job that a `fp::pipe` or `fp::batch` step or an observer's delivery started is
  its conversation's too: the person sees it, and `harness::stop` ends it.

- **Workers' widgets beside a conversation.** `harness::context-widgets { session_id }`
  (internal, agents are refused it) asks each worker whose native UI declares a widget
  for the Context what it knows of the conversation, and
  `harness::on-context-widgets-changed` says when to ask again. A worker that is slow,
  fails or knows nothing holds nobody up, and none takes the place of the others: three
  widgets of a worker at most, 32 in all.
- **`harness::hooks::list` says what hooks there are** (internal): every hook
  point with what an observer may answer (`deny`, `hold`, `mutate`), what a
  failing observer means, and the observers active now in the order they run.
  The points are defined in one table; their names, inputs and behaviour stay
  as they were.
- **`harness::harnesses::list` says which agents read a file's name in the
  sentence** (`capabilities.attachment_mentions`): an app writes
  `@attachment(id="…")` into a message only for those. iii's own does.
- **A conversation's title can be written again.** `harness::regenerate-title
  {session_id}`, internal, reads the whole conversation and answers `renamed`,
  `unchanged` or `superseded`. `metadata.title_writing_at_ms` says while a
  title is being written, a first one too, and a rename in between always wins.
  Scripts can't call `harness::regenerate-title` either; it belongs to the person.
- Scripts can't call or observe `harness::chat-key::*`, as agents can't. A test compares the
  two lists from now on.
- **A schedule's message survives a provider that is away.** With `options.carry_on` on
  `harness::send`, a turn that fails at a usage limit, because the provider gives no
  answer or because it wants a new sign-in runs again by itself, with no second message:
  after 2, 5, 15 and 30 minutes, then every hour for a day. `harness::status` and
  `harness::on-turn-completed` say so (`waiting_for_provider`), so do
  `harness::usage-limits::list` (`provider_waits`) and `::on-changed` (`provider_wait`),
  and `harness::usage-limits::dont-wait` takes `by`. A turn that wrote something and then lost
  its provider is not run again, nor one whose failure names no reason. An agent that wants a sign-in now gives its turn the failure
  code `llm.auth_expired`; where the provider or the agent has a code of its own for
  that, the failure's `details` say `signed_out`.
- **A chat at its usage limit looks again as soon as there is room.** When another
  chat on the same model and account gets an answer, the ones that wait for that limit
  try at once instead of at the time the provider named, every 30 minutes at most.
- **News isn't sent into a usage limit that is known.** A notification that starts a turn
  of its own, or a send with `options.carry_on`, waits for the time this chat or another
  one on the same model and account was told, without asking the provider, and starts then by
  itself, also with `limits.carry_on` off. What a person writes or retries goes at once.
  A limit of five hours counts for every model of the account, a weekly one for its model. At
  Antigravity, where each of two groups of models has its own five hours, every limit counts for its model.
- **A chat at its usage limit follows your account rule.** When the rule switches to an
  account with room, the chat carries on there within a minute instead of waiting for the
  old one, and says so in one line. A pin keeps its account.
- **Whoever starts chats by the clock can ask first.** `harness::usage-limits::check`
  (internal) says whether a chat, or a new one with a given model, would run into a
  usage limit the harness knows of, and when to ask again.
- **A conversation can ask the person first** (chat-harnesses Part 9).
  `options.functions` takes `ask` and `ask_each`, beside `allow` and `deny`: a
  call only they reach waits for a permission card in the conversation, which
  any device answers; only that answer runs it (`harness::function::resolve` does
  not). A card of `ask` offers "Always allow this here", for that function in that
  conversation. A policy that asks stays with its conversation
  whatever policy a later client sends, and its sub-agents are held to it; `rev`
  numbers a client's editions of it, so that a message sent under an older one does
  not bring that back. After the `pre_call` hooks, which are told of it
  (`limited: true`), so a yes given on approval-gate's card is enough. A pipe, a
  batch, a schedule, a queued message, a bridge or a command of iii's shell is judged
  as the strictest of the calls it names. An observer that stays is not told of what
  such a conversation did itself, so that it can't notify itself in a loop. An older
  harness refuses what only the new lists reach. No agent calls or observes
  `approval::*`, in any conversation.
- **Another harness's conversation can be told what it is for, and held to such a
  policy.** `capabilities.instructions`: the turn carries the send's
  `options.system_prompt` as `instructions`. `capabilities.limits`: the turn
  carries `limited: true`, with `person: true` when a person wrote its message, and
  the worker asks `harness::limits::check` about each shell command, which reads an
  `iii call` as the function it names, and leaves alone what a commit message, a
  search or a note says of iii. A worker that takes no turn may say why
  (`{ accepted: false, reason }`), and the person reads it. New,
  internal: `harness::limits::check`, `::always`, `::get`, `::forget`. Such a
  conversation doesn't switch harness. One that doesn't declare `limits` gets no
  message under such a policy (`limits_not_held`), unless the policy says that the
  person knows: `unheld: true`, which its turns carry too. A worker may say why it
  holds nobody to one now (`limits_detail` of its description, in
  `harness::harnesses::list` and in the refusal).
- **A voice call in any conversation, not only in a side chat** (home-views H60–H64).
  `options.voice.returnable` gives words said aloud back in every conversation when
  something waits for a tap. `harness::side-chat::said` takes `own: true`: what a call
  heard and said is written there, and an agent that keeps a conversation of its own
  gets it once, beside its next message (`said` of a turn and of a steer, for a harness
  with `capabilities.said`; at the head of the message for any other).
  `harness::on-turn-started` carries `entry_id` on another harness's turn. In a
  conversation with limits iii is told that a card, not words, takes the yes. No agent
  calls `voice::talk::*`.
- **A message remembers which chat sent it.** When a chat's agent calls
  `harness::send`, the message carries `sender { kind: "session", session_id,
  title }`: in the transcript entry, on `harness::status` as
  `queued[].sender`, and on a send to the agent's own chat. The harness fills
  it in from the call and drops what the request says; it counts only on a call
  the agent made itself, from the harness's own connection as the engine names
  it, so another client cannot pass for a chat, not through
  `harness::function::call` either. A person who edits a queued message makes it
  theirs. `title` is the title at that moment, without private values, for a
  chat that is gone. It is not part of `origin`: memory, search, titles, hand-off and
  question cards treat the message as before. A message without a `sender` is
  not proof that a person wrote it. Needs a session-manager that keeps the
  field; an older one drops it.
- **What another chat sent is not listed as yours.** Pictures and files of a
  message with a `sender` are `received` in `harness::context-items`, not `sent`.
- **A run remembers which chat stopped it.** `stopped_by`, the same shape and
  known in the same way, on `harness::status`, on
  `harness::on-turn-completed` and on every turn of the tree that was stopped
  with it, in iii and in other harnesses. The first stop decides. The
  transcript gets one `turn_stopped` entry (`{ turn_id, stopped_by }`); a
  person's stop writes none.
- **An agent is told that another chat wrote to it, not the user.** A message
  with a `sender` opens with one line in the model's request that says so and
  names the chat. The transcript and pre-generate hooks do not get it. Other
  harnesses' workers get it in the message they are handed, except before a
  command or skill. Where a side chat is told who said what, such a message is
  `another chat`'s, not the person's.
- **Agents link the chats they name.** The default prompt says to write
  `@session(id="…")` for a chat, never a bare id, also without the `judge`
  worker, whose `<mention_providers>` block was the only thing that named it.
- **The Auto-compact size reaches Claude Code conversations.** A `claude-code` turn
  carries `auto_compact`: the size of the conversation, its project or the global
  setting, as iii's own conversations follow it. Where none applies,
  `claude_code.auto_compact` of the Chat settings decides: `"default"`, Claude Code's
  own 400,000 tokens on models with a 1M window, or `"model_limit"`.
- **Side chats of a Claude Code conversation** (chat-harnesses H34–H40). A
  harness that describes `side_chats` has them: iii sessions that consult the
  conversation, on a model of their own, and may do what it may do at that
  moment. New, internal: `harness::side-chat::consult`, `::digest`, `::said`,
  `::settle`, `::take-back`, and the tools `harness::side-chat::source::search`
  and `::read`. `harness::send` takes `options.consult.agreed` and
  `options.voice.settles`. A call is judged by the very words it runs with, once
  more when its card is allowed, and what is not wholly understood is a card.
  Secrets of a known shape are masked on the way to a model. Needs a
  provider-claude-code with `claude-code::permissions::check`; an older one
  answers `side_chat_unsupported`, as before.
- **A held message is a card** (held-messages §1). `harness::ask::open` takes
  a fourth object, `held_message`: a message another session sent that an
  agent holds until the person delivers or declines it. The Needs-you index
  lists it as kind `message` (`Message from ‹name›`), always high risk and
  with no quick answer. `harness::ask::withdraw` takes the reason `expired`,
  for an agent whose own deadline ran out; an earlier harness keeps it as
  `other`.
- **A conversation in another harness gets the name its agent gives it.**
  `harness::agent-named {session_id, title?, description?}`, internal, for
  the worker that runs the agent: the title replaces a client's provisional
  one or the agent's last, never one the person typed, and the description
  an empty one or the agent's last. Neither moves the conversation in the
  list.
- **Codex conversations run on their account** (harness-hub W8). A harness
  that describes `account_family` of a family another worker holds (`codex`,
  acp-client's built-in Codex) gets an account at each turn, resolved as
  Claude Code's is: the conversation's `accounts.codex`, its project's pin,
  else the default account its owner lists. `<namespace>::harness::turn`
  gets `account {id, source, family, name}`; the turn record, the verbose
  `harness::status` and `harness::on-turn-started` carry `family` and `name`
  (absent for Claude Code's, as before). A pin with no owner to place it, or
  to an account the owner no longer lists, fails the turn
  (`harness.accounts_unavailable`, `harness.unknown_account`) in the
  family's words; no pin and no owner runs as before, on the agent's own
  sign-in, and says so when the default the owner listed last was another
  account (`source: "fallback"`, `why`). An owner that answers it can't
  read its accounts fails the turn as retryable
  (`harness.accounts_unavailable`). `harness::report` takes `account {id,
  why}`: the account a worker ran the turn on instead, which the record
  then names. A multi-account family's `used_by.conversations` counts each
  account's conversations; a single-account family's counts those its
  turns named too.

### Fixed

- **A sign-in's link and code go to the app that asked.** `harness::accounts::sign_in::start`,
  `status`, `input` and `cancel` can no longer be observed (`NOT_OBSERVABLE`), and their input,
  answer and error text are not kept in the harness's traces.
- **An agent queues only what it may call itself.** `engine::queue::enqueue` is refused, in
  every conversation of iii's own agent, when a call that it would have made is one that the
  conversation's policy refuses or that approval-gate denies, and so is an observer or a
  validator that queues one. A policy with an allow list has to name what may be queued too,
  not only the queue. `harness::*`, `workflow::start` and `workflow-result::submit` are
  refused to a queue whatever the policy says, as they are to an observer: they go by the
  conversation that calls them, so the agent calls them from its own turn. So is a call
  whose function can't be read: a schedule that starts an agent, or a message that takes the
  function's name from another step's result. Its other data may come from one.
- **The steps of `fp::pipe` and `fp::batch` are held to the conversation's policy, with `ask`
  lists or without.** The call is refused when the policy refuses a function that one of its
  steps names, and `harness::*`, `workflow::start` and `workflow-result::submit` are refused
  as steps whatever it says. The same holds for a pipe or a batch that an observer or a
  validator calls, one that was made before the update included. **An allow list that names
  only `fp::pipe` is not enough any more: name its steps too**, `fp::get` and the other
  transforms included. One with `fp::pipe` and `session::read-attachment` needs
  `session::get-attachment` and `fp::get` as well: the pipe that `how_to_read` gives for a file
  starts with them, and goes on with what reads it (`pdf::to-markdown`, `shell::exec`). A policy
  that allows `*` and denies some functions needs no change.
- **A `coder::scaffold-worker` inside another call counts as `compose::add` too**, as it does when
  the agent calls it itself: it starts the worker it writes. Where the conversation may not call
  `compose::add`, the pipe or the batch is refused, and the refusal says to write `start: false`
  in the step, which has it write the files only. In another namespace, where it never starts a
  worker, it isn't an observer's target any more either.
- **An observer whose pipe, batch or command calls what the person would be asked about is refused
  when the agent makes it**, as a validator is: it could never run. One that is there already
  doesn't call it either after the conversation's policy allows it: like its target, what it
  calls goes by the policy it was set up with.
- **What a policy denies by name is denied to a plain `iii call` too.** A command of
  `shell::exec` or `shell::exec_bg` that is one `iii call` of a function that `deny` names is
  refused, and the refusal says which. An allow list alone changes nothing there. A plain call
  counts as one of this engine wherever it is typed: name a project's own engine with `--engine`.
  The rule reads a direct `iii call` and nothing that a script does, so a conversation that must
  not reach a function should not have a shell.
- **`--engine` with this engine's own address is this engine.** Such an `iii call`, or one with
  `III_URL=` in front, is read like a plain one, in every rule that reads the agent's commands.
  With another address it is a call elsewhere, as before.
- **No agent calls `mcp-server::handler`.** It is where MCP clients from outside call in. fp
  refuses it as a step too.
- **No agent calls `gantry::middleware` or `harness::retry`, whatever its policy says.** The first
  is for opengantry's governed listener and makes the call it is given: an agent makes that call
  itself. The second is the person's choice on a failed turn. fp refuses both as a step, and
  code-runner to a script.
- **An agent's validator and the conditions of its observers say whose conversation they
  are for.** The harness called both without the mark every other call of a conversation
  carries, so a worker that keeps conversations apart couldn't tell whose they were.
- **A compaction keeps the last question when the harness wrote after it.** A notice to
  the model (the session context changed, a skills update, what a hook adds, a rejected
  result, a reply that was cut) is a user message, so a compaction took the newest one for
  the start of the last exchange, and a forced `/compact` summarised the question it came
  after. The harness now tells context-manager which messages nobody sent
  (`options.notice_indices`), in a compaction of any kind. A message of the person's, a
  steer, another agent's message, a sub-agent's report and an observer's notification still
  begin an exchange. A last exchange too large to keep whole is cut as before. A forced
  `/compact` of a conversation with one exchange answers that there is nothing to compact,
  notices or not. An older context-manager ignores the list and cuts as before.
- **What you asked for last goes along when a chat moves to another agent.** A long chat is
  shortened for the new agent, to your first message and the newest items. Several long
  results after your last message pushed that message out. It is kept now, before what is newest.
- **`compose::validate` no longer answers about another file than the one
  named.** Every `compose::*` call of a turn is pinned to the project's compose
  file, so a `compose::validate` that named a file the agent had written got the
  project's file checked and a clean answer, and the agent delivered a file that
  starts nothing. A call that names another file is refused
  (`compose_validate_file_not_read`) and says the file was not read.
- **A read that fails while the harness starts no longer costs a session its
  observers.** The startup sweep gave up on it, and nothing observed those
  bindings again: a parent then heard of its sub-agent's end only at the
  report's deadline, six hours later. The sweep now runs again, and a list of
  bindings it cannot read never makes it wait for a worker to connect. A start
  that finds an observer's id still held reads the binding again before it takes
  the id over, and leaves alone an observer that a spawn put there meanwhile.

- **A state change missed while the harness was away is delivered after a failed
  read too.** A one-shot observer of a state key reads that key once it observes
  again. When that read failed, or the store did, or the session's own harness
  had not connected yet, the session heard nothing before the observer's
  deadline. The harness now tries again until then.
- **An observer that fires at once is no failed observe.** When a one-shot observer
  delivered its event before `harness::observe` was done, as one of a workflow run
  that already ended can, the agent was told that observing failed, and got the
  event all the same. It now gets the observer's id. An observer that is refused
  still fails with the reason.
- **A skipped question is dimmed once.** Its boxes were fainter than the words beside them, and so was
  the field of a question that has nothing but a field.
- **A worker's card opens while another of its cards waits.** `harness::ask::open`
  took only the session's running turn, and a card ends the turn it opens in, so
  an agent whose sub-agents asked for two permissions at once had the second one
  refused with `stale_turn`: the person saw it only in the agent's terminal. While
  a card of the same worker waits in the session, its last turn takes the next one.
- **A call that a worker's hook holds is settled by that worker.** `harness::function::resolve`,
  with `execute` or `deliver`, goes by the connection that registers the holding function, in
  the harness's namespace; any other caller gets `function.resolve_not_holder`, and the call
  keeps waiting. What the harness holds itself, for a conversation's card or a side chat's, is
  settled by that card. A pending call that no hook holds takes its result from any worker.
- **A permission card settles only the call it holds.** The answer to a card of a side chat, or
  of a conversation with limits, leaves a call that approval-gate or another hook holds by then
  waiting for that hook's worker.
- **An answer about a folder settles only a call that waits for a folder.** `execute` with
  `fs_scope` on a call that `approval::gate` holds answers `resolved: false`, and the call keeps
  waiting for the answer to its own card. Other holders send `fs_scope` as before.
- **`harness::ask::settle` is not for agents**, like `harness::ask::answer` and `::dismiss`.
- **An agent doesn't install Claude Code.** `provider::claude-code::install` and its `::status`
  are refused to agents, whatever a policy says: the person starts it, from the apps.
- **A message that comes out of a queue answers no question card.** A queued `harness::send`
  doesn't say who queued it, so it is no person's answer; the message itself arrives as before.
- **Agents' calls wait for the project's approval gate while it is away.** In a project that has
  approval-gate they wait for it, all together for about 10 seconds, and are then refused until it
  is back; the agent reads why. The same for what an observer and its conditions call, and for a
  sub-agent in another harness. A project has the gate when its compose file declares it or when
  the harness saw it run; one that never had it sees no change. What to know:
  - To go on without approvals, remove approval-gate from the project (`compose::remove`), and the
    next call runs. Stopping it is not enough. A gate that is still being installed, or fails to
    start, counts too.
  - A gate run by hand is expected until the harness restarts.
  - A one-shot observer whose target is refused while the gate is away is used up, and its event is
    lost.
  - A call that another hook or a side chat's card held is refused when the person allows it while
    the gate is away. One allowed on the gate's own card runs, but `harness::observe` with a target
    or conditions, and `coder::scaffold-worker` for the start of its worker, ask the gate once more.
  - A released call is judged by the gate when the hook that held it does not observe `pre_call`
    (any more).
  - Under `filesystem_boundary: auto` the boundary is `workspace` in a project that has the gate,
    also while the gate is away: a call that waited for it is held to the chat's folder.
  - An observer's target is refused under an approval-gate too old to have `approval::evaluate`.
- **A side chat of another harness's conversation stores a call's result the same way with or
  without a card, and after a retry.** Secrets of a known shape are `[masked]` in its text and in its
  `details`, so a call's card in the chat shows `[masked]` too, also for a number of six or more
  digits under a name like `total_tokens`. The chat's list of files and pages is read from there.
- **A retried answer to words said aloud stays a spoken one**, in every conversation: it is written to
  be read aloud, where `harness::retry` told the model that the person was typing again. In a side
  chat of another harness's conversation it still waits for the end of the phrase, and
  `harness::side-chat::take-back` can take the words back. When the harness restarted in between,
  nobody says any more that the phrase ended: a call that does more than read is refused after 20
  seconds, and the person says it again.
- **Agents no longer write a conversation's one-line description.** The tool
  `harness::set-description` is gone, and a call to it gets the ordinary answer
  for an unknown function. The harness still names a new conversation, but writes
  no description with the title and refreshes none later.
  A sub-agent keeps the name its caller gave it. The setting
  `descriptions.agent_writes` is gone too: a stored one is ignored,
  `harness::chat-settings::get` always answers `false`, and `set` accepts it
  and changes nothing. Descriptions already written stay in their conversations.

### Changed

- **An agent observes a function only where it could call it without asking.** An observer of a
  function hears the calls others make of it, with what they asked and what they got. So
  `harness::observe` asks the approval gate about a function that is not an event, as it does about
  a target, and refuses one that the gate denies, would ask a person about, or cannot answer for.
  The gate, and the limits the conversation has by then, are asked again before each delivery, for
  the observers made before this update too. The gate judges that call by its own arguments, since a
  rule can allow only some. A call the agent may not hear, or whose arguments are not known, is held
  back, with one entry in the timeline that says why, and the observer stays. An observer with
  `filters` gets no entry, which would say that they matched the call. The gate is asked with the
  private values of a form cut out. The gate's own calls are not delivered. Events
  (`<worker>::on-<event>`, `publish`) are observed as before. A worker whose source delivers itself
  under another name is no longer heard where the project has a gate: give the source an
  `on-<event>` name, and keep the old name beside it until its observers have moved to the new one.
  What a widget observes (`harness::outside::feed`) is held to the same rule, as it starts and
  before each call is passed on; a call held back there leaves a line in the harness's log, and the
  observer stays.
- A function of iii's workers that gets a new name and goes on under the old one
  is refused, or asked for at each call, under both names, whichever the policy's
  `deny` or `ask_each` says, and a hook's `functions` glob covers both. An
  `allow` or `ask` gives only the name it says. The first ones are the functions
  of `home`, which the worker `cockpit` will serve; until it is out nothing changes.
- **Permission settings and chat projects are changed by a person, in the console.** An agent's
  call is refused in every chat and every mode, with no card, and the refusal says what to ask
  the person: the writes of `harness::projects` and `harness::folders`, `harness::chat-settings::set`,
  `harness::filesystem::grant`, `configuration::set`, `register`, `ensure` and `migrate` on the
  entries `approval-gate`, `harness` and `harness-chat` of any namespace, and state writes in the
  scopes `harness_*` and `approval_*`, which until now only a conversation with limits refused.
  The same for a call an observer delivers, a post-turn validator's too, and for one named in a
  pipe, a batch, a schedule, a queued message, a bridge or a plain `iii call` in iii's shell. So an
  agent can no longer set the default model, change the Chat settings, or create, change or delete
  a chat project when asked to. Reading them stays as it was, and so do the other settings entries.
- **What a chat holds is changed by a person.** An agent's call is refused in every chat and every
  mode, its own chat included, with no card, and the refusal says to ask the person: every
  `session::*` function but its reads and its events (so also `session::store::*`, and a function
  that the session-manager adds later), `harness::compact`, `/compact` (in a Claude Code chat also
  `/claude-compact`) sent with `harness::send` or by a schedule, `harness::side-chat::*` but a side
  chat's reads of its source, and `harness::filesystem::revoke`. It holds for the calls that the
  entry above names, and an observer, a condition or a post-turn validator with such a target is
  refused when it is made, and doesn't run when it was made before the update. None of those calls
  links a card to a chat either (`harness::link-card`), nor does an `iii call` that another
  harness's agent writes in a chat with limits: only the agent's own call does, to its own chat. So
  an agent can no longer rename, copy, delete or compact a chat, or change the memory bank saved on
  it, when asked to. It still reads and searches chats, archives and unarchives them as the chat's mode
  says, describes its own chat with `harness::set-description`, and starts sub-agents. `/compact`
  from a code-runner script or out of a queue is refused as well (`compact_not_yours`). The name
  decides on any machine: a function of another worker called `<name>::session::*` is refused to
  agents too, but for Devin's.
- **An `iii call` among other commands is held to what one alone on its line is.** In iii's shell,
  in every chat, `cd x && iii call …`, one in a pipe, a loop or `sh -c`, and one with `--engine` are
  read for the function and what it is given, and refused by this section's other entries as the
  plain one is. Any other such call runs as before.
- **What an agent's call makes another worker call is held to what the agent may call itself.** In
  a pipe, a batch, a schedule, a queued message, a bridge and a plain `iii call` in iii's shell, in
  every chat: a function no agent calls (`approval::*`, `harness::function::resolve`) is refused. A
  call that writes files (`coder::*`, `shell::fs::*`, `shell::turns::revert`) is the agent's own or a
  step of its own `fp::pipe` or `fp::batch`, which carry the chat's folder; a schedule, a queued
  message, a bridge, an `iii call` and a post-turn validator make none, and neither does a call an
  observer delivers for a conversation that has no turn in this harness. And `configuration::*`,
  `state::*`, `coder::*`, `shell::*` and the calls that make others take their fields by name,
  never as a list.
- **A post-turn validator an agent makes is called like what its observers call.** Where
  approval-gate runs, the gate must allow the validator's function without asking, when
  `harness::observe` makes it and again before each call with the payload that goes out. So
  `fp::pipe` as a validator now needs an allow rule, an "approve always" or a mode that allows it,
  also after the person approved the `harness::observe` card. A validator that works in a folder
  (`shell::*`, `coder::*`, `fp::pipe`, `fp::batch`) gets the folder of the session that made it as
  its `fs_scope`, and a call the conversation's limits would ask about does not run. One that would
  be refused, or that writes files, is refused when it is made, and the agent reads why. A validator
  refused later, or whose checks do not finish within its `timeout_ms`, counts as failed
  (`on_error`). The same holds for one a person or a worker makes by calling `harness::observe`; a
  validator a worker registers itself with the SDK is called as before. The validators sessions made
  run when a turn ends, not on a direct call of `harness::hook::on-post-turn`, and one that is being
  removed does not run.
- **An observer's call sends no list as its whole payload.** Such a call is refused and the fired
  record says why; an event that is a list goes into a field, which `event_into` names. An empty
  payload goes out as `{}`.
- **An agent changes a failed queue message by queueing a new one.** Its call to `queue::replace` is
  refused in every chat and every mode, with no card, also when an observer delivers it or another
  call names it. This replaces the earlier choice, where the shipped rules asked the person and a yes
  let the agent do it. The refusal says what to do: queue a corrected message with
  `engine::queue::enqueue`, which is a new job with a new id, and discard the old one, or ask the
  person. The queue's own screens, scripts and other workers call `queue::replace` as before.
- **A worker's own records are written by that worker.** `<worker>::state::get`, `list` and
  `compare-and-set`, a worker's private state, are refused to agents by the form of the name, where
  until now they were for the workers in a list: called, observed, named in another call, or as a
  binding's target. A call that an observer set up before the update would deliver is refused as
  well, and an observer that watched a worker's private state is retired, with a notice to its
  conversation. An agent uses the worker's own functions (`cron::schedules::*`, `home::get`).
  State writes in the scopes where workflow keeps its runs (`workflow_run`, `workflow_def`,
  `workflow_node_result`, `workflow_session_index`, `workflow_idem`) are refused as those in
  `harness_*` and `approval_*` are; an agent writes every other scope as before. In a mesh older
  than machines as namespaces, `<machine>::state::get`, `list` and `compare-and-set` have the same
  form and are refused too.
- **An `on-post-call` hook decides the whole result, and can withhold it.** For hooks of your own on
  `harness::hook::on-post-call`; the ones iii ships (`ide`, approval-gate) answer as before.
  - New `content` without `details` drops the old `details`, and what the console draws from them.
    A hook that wants to keep them sends them back. The same `content` keeps them.
  - `deny` withholds the result: a `result_withheld` error stands in its place, in the chat and for
    the caller of `harness::function::call`. It names the hook and tells the model not to repeat the
    call to see the result. `harness::hooks::list` names `deny` among the point's answers.
  - With `on_error: "fail_closed"`, a hook that fails, times out or answers a `content` that is no
    list of content blocks withholds the result too. The default stays `fail_open`.
  - A chain that takes more than ten minutes withholds the result, also when every hook of it asked
    for `fail_open`.
  - A withheld result counts as a failed call: it does not move the session to a new worktree, the
    harness's own file records skip it (a read is not in the session's list of read files, a write
    not among its writes), and a call withheld twice in a turn with the same arguments is not run a
    third time (a call released from a hold is not counted).
  - iii's own hooks see the result as the hooks before them left it. After a hook that withholds it
    or drops its `details`, approval-gate may not show its card for a folder, and `ide` may miss a
    file change in its history. A `priority` above 0 lets them go first.
- **The model reads a file's name where the message mentions it.** A user message's
  `@attachment(id="a_…")` tokens reach the model as the names of their files (`compare
  report.pdf with login.png`), with the id beside a name that two files share, and with the
  token kept beside the name of an earlier message's file. In a message that names a file it
  carries, the `<attachment>` note of each picture stands right before the picture and tells
  which of the message's pictures it is. A compaction record keeps the names of the files
  before the tail it leaves (`file_names`, up to 16 KiB, the oldest forgotten first), so that
  the kept messages are sent as they were. Titles, previews, side chats, memory queries and the
  context given to another harness's agent get the names as well. The transcript keeps the
  tokens, and a message without them is sent byte for byte as before. A conversation that
  already has such messages is read anew once, on its first turn after the update: its cached
  prefix changes, and a model whose reasoning is bound to that prefix loses the earlier
  reasoning.
- **A small model names every conversation, once.** The title comes from the
  person's first message, through the router's small model
  (`router::title`), as soon as the message is sent; the conversation's own,
  often expensive, model is no longer asked. This now covers conversations in
  Claude Code, Codex and other agents: their agent's later names no longer
  replace the title. With a router that doesn't have `router::title` yet a conversation keeps its
  opening words, and the harness tries again at the next message. A
  conversation from before that has a real title keeps it, also where an older
  client left its provisional mark on it.

- Observer terminology: "wake" / "arm" is now observe / observer / observing / notify in every
  model-facing text, notice, error and doc. `harness::status` answers `observing` (was
  `expects_wake`) and, verbose, `observers` (was `armed_wakes`); both old keys still go out with
  the same values as deprecated mirrors for workers built before the rename. The turn record
  writes `fired_observers` and still reads `took_wakes` from records stored before. A
  `harness::switch` refused by a live observer says `reason: "observing"` (was `armed_wake`).
  The notices read `[notification] observer expired without firing: …` and
  `[notification] observer removed: …` (were `wake expired unfired:` / `wake removed:`);
  transcripts already stored keep the old prefixes. Integration scenario ids and the e2e
  scenario `timer_wake` take observer names (e.g. `timer-observer`, `timer_observer`), and the
  integration runner's `arm` phase is now `observe`. The observer notices and refusals say
  observe where they said watch (an observer with no known source reads `an unknown function`),
  and the docs call iii function calls function calls; the usage-report keys keep their names
  (`tool_calls_total`, `tool_call_errors_total`).

- Claude Code's accounts, with a tmux that knows these fields: a sign-in's code goes to
  `tmux::accounts::login_code` as `secret_code`, masked in iii's traces, unless tmux's schema
  says it takes only `code` (read once until tmux's functions change); with no schema to read,
  `code` goes only after tmux turned `secret_code` down for its shape. A sign-in is told on the account tmux says it landed on
  (`landed_on`) before what the switches since tell, and one tmux signed in but can't place
  (`failed` with `unreadable`) is `done` with no `result` and the problem `unreadable`: never
  failed, its account never removed, also when a cancel finds it so. While tmux's list can't
  be read after a `failed` code, it stays `checking`. Without tmux's account to read after a
  sign-in, `result.default` is whether the account it landed on was the default.
- An account made for a sign-in is removed with `only_if_signed_out`: one tmux says is signed in
  stays, the person's; one it can't tell yet (`signing_in`, `unreadable`) is tried again later.
  A tmux whose schema doesn't take it has none removed: the account stays, signed out.
- `pin` of a window to `null` sends `over_project: false`: the window goes back to its folder's
  project's account (to an older tmux, which would move it to the default one, it answers
  `not_supported` and changes nothing), and the answer says
  `source: "project"` with `project_id` when its project pins it. `pins` leaves out the windows
  only their project pins.
- A send may hold its session to its folder with `metadata.fs_scope.boundary: "workspace"`,
  whatever `filesystem_boundary` is and with or without approval-gate. Its scoped calls
  (`coder::*`, `shell::fs::*`, an exec's `cwd`) then stay in the folder; a command that an
  allowed `shell::exec` runs is not a scoped call. The session, its later turns, its sub-agents
  and its side chats keep the folder and the functions they were opened with: a later
  message may narrow them, never widen them, and a sub-agent in another harness is refused
  (`session_held`). A message that names a folder outside it is refused, and so is one that asks
  for the hold while a turn without it runs. `harness::filesystem::info` answers
  `session_boundary: true`.
- A copy of a held session (`session::fork`) is held as well: its first
  turn keeps the folder and the functions of the conversation it was copied from.

### Added

- **Spoken side chats**: `harness::send` takes `options.voice: { heard?, returnable? }`, a message
  said aloud whose reply is read aloud. In a side chat a notice asks for a short reply that names file and
  line, once while it stays in the window, and another says how far a cut reply was heard. Such a
  message never answers a question card and is never a command, and the agent is told that a
  microphone may hear somebody else.
  With `returnable: true` the message goes no further than what waits for the person's tap: it is
  refused (`waits_for_person`), or leaves the queue unread (`harness::on-message-returned`).
  `harness::side-chat::summarize` takes `items: true`: it
  waits for the reply, up to a minute, and returns each conclusion with the message it was said in
  (`{ turn_id?, entry_id?, summary?, items? }`), kept in the side chat's
  `side_chat_summary_items`. A side chat in which the person sent nothing answers
  `{ items: [] }` and asks no model. Without them both answer as before.
- **What a person queued no longer sends itself after a restart.** A message
  sent with `options.hold_on_restart` that still waits in the queue when the
  harness starts again is held (`harness::status` → `queued[].held`): no turn
  reads it until `harness::resume_queued { session_id }`, new and internal, or
  the person's next message (one that only answers an open card does not).
  Without the option nothing changes.
- **A worker's question card takes a free-text question, a longer list and a choice with no
  free text.** In the `request` of `harness::ask::open`, a question with no `options` is one
  the person types the answer to, a question may have up to 12 options (it was 4), and
  `free_text: false` on a question makes it take only its options: the card shows no
  "Something else" row, and an answer with `other` text for it is refused. A model's
  `harness::ask` keeps its 2 to 4 options and its free-text row, and is refused when it sends
  `free_text`. The Chat's question card shows each of the three.

- **"Switch now"** (harness-hub D393–D395): `harness::accounts::switch_now { harness,
  conversation }` (internal; the person approves) has the Chat harness that runs a conversation
  on Claude Code's accounts stop what holds its move (its answer, its sub-agents, then its agent
  with its background commands) and start it again, idle, on its account:
  `{ state: moved | unchanged, account?, stopped: { answer, sub_agents, commands } }`.
  `set_default` takes `now: true`: once tmux answers `waiting` for the Chat's conversations alone,
  the Chat harness that runs each stops what holds the switch in them
  (`<namespace>::accounts::stop-holders { account, conversations }`), and tmux's list is read
  again until the switch goes through (never a new switch: a newer choice of the default made
  meanwhile ends it, `replaced`, and nothing more stops).
  While anything else holds it (a terminal, a window, a conversation that went to work after the
  stop), nothing stops, and the answer is `waiting` with it. Each of the Chat's conversations among
  `waiting_for_sessions` (the answer, and `switch.pending` in `list`, asked only while a switch is
  pending and for 1.5 s at most) has `conversation`, `answering`, `sub_agents` and `commands`.
  Older Chat harnesses and clients go on as before.
- A side chat's fork and a conversation moved to another harness (`harness::switch`) drop
  `metadata.account_in_use` (P156): neither runs on the account it names.

- One contract for the accounts of every harness, `harness::accounts::*` (harness-hub W1):
  `list`, `usage::read` and `pins` (public; agents may read them), `sign_in::start`, `status`,
  `input` and `cancel`, `set_default`, `pin`, `update`, `remove`, `rules`, `dismiss` and
  `resolve` (internal), and the private event `harness::accounts::on-changed`. Accounts come by
  family: `claude-code`, still held by the tmux worker, whose `tmux::accounts::*` stay as they
  are, and `codex` (its usage) where tmux reads it. `start` without an account makes one and
  signs it in; it goes away again when the sign-in ends without `done`, unless it holds a sign-in
  all the same. `input` takes the code as `secret_value`, which iii's traces mask. `cancel` answers
  `checking` while Claude Code may still save the sign-in. `remove` with `delete_files` is refused
  (`in_use`) while a Chat turn runs on the account, and a turn that starts there meanwhile doesn't
  run on it. Errors are one JSON object with a `code`. The event is a hint to read again, carries no link or code, and has the
  harness observe `tmux::on-changed` only while something observes it. A row of
  `harness::harnesses::list` names its family in `account_family`.
- `harness::accounts::*` serves every family a worker holds (harness-hub F3, F4): a worker with
  `<prefix>::accounts::describe` is found by it, and its families are listed, signed in, changed
  and removed through its own functions. Today those are `codex` (provider-openai-codex) and
  `antigravity` (provider-antigravity); a later one needs no change here. This is the version that
  provider-antigravity's notes call the harness's next one: with it, clients reach agy's account.
  Families are read at the same time, and one whose worker fails stays, `unavailable`, with its
  error. `codex` shows tmux's reading only while no worker holds it. `claude-code`, `codex` and
  `antigravity` are their own workers', whoever else claims them; another family that two workers
  claim as well is neither's. A worker of another contract keeps its families listed,
  `unavailable`. A request about an account or a sign-in goes to no other worker than the one they
  came from. `on-changed` tells their changes, and that a family came or went.
  Conversations and projects are pinned to accounts of these families in their `accounts`, by
  family id; `harness::projects::update` takes `accounts` for it.
- **The queue can go on by itself after a restart.** The Chat setting
  `queue.go_on_after_restart` (`harness::chat-settings::set`, off by default) lets the messages
  of `options.hold_on_restart` go on instead of being held: behind a turn that still runs as if
  nothing had happened, else as soon as the chat's agent is there, after the turn that its
  worker's restart cut. Tried once; a Stop, and a turn that is cut again right away, leave them
  to the person.
- A `client_ref` answers its sign-in while `sign_in::status` does, also one that ended; with
  another account or shape it is `invalid_input`.
- **A stopped or failed chat can go on, in every harness.** `harness::resume
  { session_id, turn_id? }`, internal, starts a turn that goes on where the last
  one stopped, after a Stop, any error or the step limit, and then releases the
  held messages. The person's last message is handed over again only when the
  agent never got it. `harness::resume::get` says beforehand whether it can and
  how. `harness::retry` stays, for a failed turn only.
- A sign-in with `make_default` whose account didn't become the default ends `done` with the
  problem `default_unchanged` and why; `result.default` is what tmux says, or said last.
- `harness::accounts::resolve` answers the default account for a pin whose account is gone.
- A turn on an account whose removal tmux never answered says that tmux isn't answering.
- Permissions: agents may call those three reads; sign-ins, `set_default`, pins, edits, removals
  and rules need the person's approval, as `tmux::accounts::*` do; `resolve` is denied.
- Skipping Claude Code's permission prompts (claude-code-skip-permissions §1-§3). The Chat
  settings gain `claude_code: { skip_permissions }` (`false` by default, always in
  `harness::chat-settings::get` and `on-changed`; `set` takes `true`, `false` or `null`, refuses
  anything else with `bad_setting` and a `field`), stored in the `harness-chat` entry and left out
  while off, so a rollback still boots. A project gains `skip_permissions: { mode: "inherit" |
  "on" | "off" }` (`inherit` by default, also for projects stored before it), taken by
  `harness::projects::create` and `update` (an update without it, or with `null`, keeps it;
  another value is `bad_setting` with `field: "skip_permissions"`) and listed on every project
  (a stored mode this harness cannot read is kept as written but lists, and counts, as `off`).
  Each turn of the `claude-code` harness that reaches its worker resolves it when it starts (the
  conversation's project when it says `on` or `off`, a sub-agent's or a side chat's being its
  root conversation's, walking up the parents; else the global setting) and passes
  `skip_permissions: { on, source: "project" | "global" | "unresolved" }` to
  `claude-code::harness::turn`, always, `on: false` included; projects or metadata that cannot be
  read make the turn ask (`on: false`, `unresolved`, a warning logged) and never fail it. The
  turn record keeps it and the verbose `harness::status` shows it next to `account`. No other
  harness gets it.
- An agent's sub-agent in another harness (tech-specs/2026-12-chat-harnesses H32).
  `harness::spawn` takes `harness`, an id of `harness::harnesses::list`: from an agent's turn,
  `"harness": "claude-code"` starts the child as a Claude Code conversation, with an iii child's
  linkage (taken from the turn, never from the arguments), depth and fan-out guards, answer and
  report: its end notifies the parent with `[notification] child <name> finished: …` and the last
  reply its agent wrote (`failures` mode and a silent cancel as for iii children). Its turns go
  through `<ns>::harness::turn` with `parent_session_id` (kept on the turn record), the named
  `model`/`provider` (checked against `harness::harnesses::models`), `thinking_level` only for a
  harness that declares `effort`, and the caller's folder as `cwd` (or `options.filesystem_root`
  inside it). Only a harness that declares both `permissions` and the new catalogue capability
  `delegation` (its worker clamps a sub-agent's permissions; iii declares `false`) runs one, so an
  older worker is never handed one whatever the deploy order; options that configure an iii
  agent are refused by name, and a direct `harness::spawn` call that names `harness` is refused.
  The agent re-tasks only its own sub-agent (a spawn with its `session_id`, queued behind a
  running turn, never steered), and never while a card waits on the person. New
  `harness/rejected` codes: `iii_only_options`, `outside_caller_root`, `unknown_model`,
  `not_a_delegated_child`, `child_waits_on_person`, `delegation_outside_turn`,
  `delegation_needs_approval`, `parent_stopping`, `invalid_session_id`, `task_command_prefix`,
  `task_control_character`, and `unsupported_by_harness` with `what` `delegation` or
  `thinking_level`. The parent's Stop and a
  session-tree delete cancel a foreign child's turn. H18 stands: an agent's `harness::send` to a
  foreign session is still `agent_send_unsupported`, and its message now points at
  `harness::spawn` with `harness`. The default prompt says how to hand a task to Claude Code.
  The child's agent runs with the person's own permissions there. With approval-gate, each
  delegation needs the person's approval: one starts only on the release of the gate's hold
  (which holds every spawn into another harness, whatever the policy;
  `delegation_needs_approval` otherwise). Without approval-gate, delegation follows the engine's
  trust like every other agent call. An agent can no longer call `harness::function::resolve`. Before anything is read for it: a
  stopping parent starts none (`parent_stopping`), a named `session_id` is letters, digits, `_`
  and `-` (`invalid_session_id`), and the task cannot start with `!`, `/`, `&` or `#`
  (`task_command_prefix`: Claude Code's terminal reads them as commands, `!` running a shell
  command unasked) nor hold a control character (`task_control_character`). The child's folder
  is passed with its links resolved, and a re-task cannot name another one. The child's reply
  reaches the parent quoted between `<sub_agent_reply>` lines, framed as the sub-agent's output;
  a failure held for the person's retry is no ending (`terminal: false`), so the parent is notified
  once, when the retry ends.
- Permission cards v2, relay states and the Needs-you index (tech-specs/2026-12-chat-harnesses
  H27–H30; the ide project permission-requests). `harness::ask::open`'s request may carry one
  `permission`, `trust` or `terminal` object (at most 16 KiB as JSON), kept as given in the
  entry, `harness::ask::list` and the ask events; a model's `harness::ask` has no such fields.
  `<ns>::harness::answer` also gets `by` (`by.user`, the answering device), and `by.channel` takes
  `notification` for an answer from a notification's action.
  `harness::harnesses::list` passes on `capabilities.permissions` from a harness's
  `<namespace>::harness::describe` (`false` when absent; iii declares `false`): the apps show the
  Permission rules screen (`<id>::permissions::list|remove`, `retry-relay`) for a row that has it. The new internal
  `harness::ask::relay` lets the worker an answer went to say how it reached its agent
  (`applying`, `applied`, `failed` with `attach`, one line of at most 512 bytes): the entry
  keeps `relay` and `harness::on-ask-relay` fires, never a second settle. Its caller must be the
  connection that registered `<deliver_to>::harness::answer` (the engine-stamped
  `caller.worker_id`, checked with `engine::workers::info`), in a call of its own; anything else
  is `ask.relay_not_owner`. A relay left `applying` for 120 s becomes `failed` ("no update from
  the provider"). `harness::ask::withdraw` takes `reason` (`answered_in_terminal`,
  `turn_stopped`, `hook_gone`; an unknown one is kept as `other`) and `detail`, kept as
  `withdraw`; a turn the harness ends withdraws that turn's cards with `hook_gone` when its
  worker is gone, else `turn_stopped`. The internal `harness::needs-you::list` and the private,
  closed `harness::on-needs-you {item_id, root_session_id, op, revision}` give what waits on a
  person: open cards (`permission`, `question`, `trust`, `terminal`), failed relays
  (`relay_failed`) and approval-gate's held calls (`approval`), rebuilt at start and reconciled
  with `approval::list-pending` on every engine worker change and every minute (a gate that is
  gone holds nothing). A permission item is high risk when its provider says so or a D19 high
  mark is present; `quick` answers only a normal-risk card with one question (two
  `harness::ask::answer` call templates: the client adds `by`). Item ids are
  `ny_q_<n>_<session>.<question>` and `ny_a_<n>_<session>.<call>`; the revision's high-water
  mark is kept in state (`harness_needs_you`), so a restart counts on past it. Agents can call
  none of the new functions.
- `harness::on-ask`, `harness::on-ask-settled` and `harness::on-ask-relay` carry
  `root_session_id`, the root of the asking session's tree, so an app can observe one
  conversation with `input.root_session_id $eq …`; it is left out when the tree does not
  resolve.
- Agents cannot call or observe another harness's agent options:
  `<ns>::harness::options::get|set|reset|on-changed` are the person's, from the composer.

### Fixed

- **The end of a turn in another harness is announced when its queue cannot be read.** The end
  reads the session's queued messages after the turn is written as ended, and a read that failed
  there returned its error: no `harness::on-turn-completed` went out, a parent agent was not told
  that its sub-agent ended, and the worker's resend was answered as stale, so nothing announced
  it later. The end now goes out as `terminal: true`, and the queued messages, which could not be
  read, start when the session's next turn ends.
- **A turn in another harness that ended on a question is not announced with none open.** The end
  of such a turn counts the session's open questions for `harness::on-turn-completed`, and a count
  that could not be read went out as `open_asks: 0`: the board moved the card on while its agent
  waited on the person. It now goes out as `1`, so a reader of the event holds and reads
  `harness::status`, which has the count or says that it cannot be read.
- **`harness::metrics` reports a session another harness runs as complete once its turn ended.** It
  read only iii's own turn record, so `complete` stayed `false` for ever for a Codex or Claude Code
  conversation, and for every tree with one: a caller waiting for it never went on, and the card
  always said "partial". It now reads that harness's turn record, and for a sub-agent the other
  agent started itself, the status its worker wrote. As in an iii session, a turn that ended on a
  question is complete, and `open_asks` tells of the question. A refused turn held for a retry stays
  incomplete until it is retried, and so does a session with a message still queued. A turn that
  starts while the transcript is read makes that answer incomplete.
- **A message sent right after a Stop is answered.** While the stopped turn still ended, the
  message joined its queue and the turn's end dropped it: the person saw it in the chat with
  nothing after it. A person's message that comes after `harness::stop` now gets the next turn; so
  does one that joins a stopped turn while a function of another worker runs. As before, what
  already waited in the queue is dropped with the turn (the ADE takes it back to the composer
  first), an agent's or an observer's message starts nothing, and a second Stop ends the new turn.
  The turn record keeps `stopped_at`, `written_at` and `opened_at`: stamps taken when the stop or
  the message came. They only go up, so their order holds when the system's clock is set back.
- **A Stop pressed right after a message stops it.** A send takes a moment to start its turn; a stop
  that came in that moment found nothing to stop, and the reply was written all the same. Now the
  turn starts stopped: the message is in the chat, marked as stopped, and the model is not asked.
  Two stops are not about that message: one that was refused, because the session or its sub-agents
  could not be read, and the one that only ended the compaction at the end of the turn before (a
  second stop is).
- A client that sends a queued message again, because the harness died before it answered the first
  time, gets `deduplicated` and no second answer. The key was noted only when the send returned; now
  it is also noted before the message leaves the queue.
- **A message sent again after the harness died is answered once.** The turn started first and the
  send's `idempotency_key` was noted after it, so a harness that died in between answered the retry
  with a second turn. The turn record now keeps the keyed sends it took in (`sends`), written with
  the turn itself, and a retry that finds its key there gets `deduplicated` with the first turn's id.
  The keys are noted as before when a next turn replaces the record. The same goes for a turn that
  another harness runs. A stopped turn that nothing follows gives its keys up: the retry is what
  gets that message an answer.
- A whole-stack kill no longer breaks a session for good. The state worker saves the turn
  record on a timer, so a kill could roll it back a step while the transcript kept the step's
  reply and the results of its calls. The redelivered step then generated again over that reply
  and left the results without their call, which the OpenAI Responses backend rejects on every
  later request. Now a step whose reply already has a logged call result replays that reply and
  rebuilds the lost call checkpoints from the transcript, without generating or running anything
  again, at the `max_turns` cap too. A generation whose count the kill lost is counted then, so
  the cap still holds. A call that may have been running at the kill closes as interrupted. A delivery ahead of
  the record runs the record's step at once instead of waiting about two minutes for the orphan
  redrive. A request never carries a function result without an earlier call, so a session
  already broken this way continues.
- **What a person queued doesn't start by itself after a worker's restart.** When
  the worker of another harness restarts or stays away in the middle of a turn,
  messages sent with `options.hold_on_restart` are held, as when the harness
  itself starts again, and go out with Resume or the person's next message.
  Before, the next one started at once, or was written into the chat as failed
  while the worker was away. Other queued messages still do.
- A message with only a picture or a file no longer breaks the conversation. The clients send
  it with an empty text block, the harness stored that block, and Anthropic refused every
  later turn of the session ("text content blocks must be non-empty"). The harness now drops
  the blank block when it stores the message and when it builds a request, so a conversation
  already broken this way works again with its next message.
- A sub-agent spawned with no `display.name` and no profile is named by the start of its task,
  in place of a session id. One that names itself later (`title` in `harness::set-description`)
  changes its `subagent_display.name` with its title, so every client shows the new name. One a
  person renamed goes by its title among the files of `harness::context-items`.
- The context meter fills for a conversation another worker runs (an ACP agent, Claude Code).
  The context a harness worker reports was kept on its turn only, while the ADE's meter reads
  the `harness_context` row, so it said "waiting for usage" for good. Its breakdown shows one
  "Used by the agent" row, since such an agent does not say what fills its window.
- `harness::context-items` lists the files an ACP agent read, edited, deleted and moved
  (`agent::read`, `agent::edit`, `agent::delete`, `agent::move`), and the pages it fetched
  (`agent::fetch`) as `fetched` links.
- A restart during delivery no longer loses a queued message. The harness keeps the row until
  the transcript accepts it and retries a failed deletion once. If cleanup still fails or the
  worker stops after appending, the console may show an already delivered row until the next
  drain. The harness refuses edits and withdrawals for that row and reuses its entry id on
  retry so the message appears only once. A message delivered as a turn ends still starts a
  turn if cleanup fails. Repeated failures on that same row cannot keep starting turns.
- A Claude Code sub-agent's report never carries Claude Code's own sign-in words. Its sign-ins
  are tmux's Claude Code accounts, signed in from the iii app or the ADE, yet an agent read
  "Not logged in · Please run /login" in its child's failure and told the person to run
  `claude` with `CLAUDE_CONFIG_DIR` and `/login`. The parent's `[notification] child ended`
  (and the notification's `child_report`) for a child of the `claude-code` harness now says, in place
  of an error with a line of Claude Code's own sign-in errors, that its sign-in was refused,
  that the accounts are signed in from the apps, not in a Claude Code session, and that a
  `harness::spawn` into the same `session_id` runs it again once that is done. A line is one
  when Claude Code's error opens it, or follows a label that ends in ": ", as Claude Code
  writes it ("Not logged in ·", "Invalid API key ·", "OAuth token revoked ·", "Login
  expired ·", "Please run /login · API Error: 401 …", "Failed to authenticate. API Error:
  401 …", a 401 "API Error" about the sign-in, "Agent terminated early … error type
  authentication_failed"); "Step 2 · Please run /login first" or "gh: not logged in (HTTP
  500)" is not, even in a failed child's error. Only a failed child's error says so: its
  quoted reply, failed or not, is the child's, and keeps every line but those, each left out
  with a line that says so and claims nothing failed; a line that only mentions "/login" or
  `authentication_error` (a page, a handler it wrote about) stays. `harness::status` (so what
  an agent reads after its observer notifies it) hands out a `claude-code` session's
  `result_error` and `stop_reason`, and those of an iii turn on the `claude-code` provider,
  the same way: a failed turn's sign-in error in those words, any other text with only
  Claude Code's own error lines left out. provider-claude-code already words these failures
  so and runs the turn again once by itself; this covers an older worker's records and a
  reply that quotes them. Other harnesses' and providers' words are untouched.
- A conversation of an external harness (`claude-code`, an ACP agent) that `harness::send`
  created, or sent to, never joined the project of its working folder: the external path left
  before membership on send, so its project's account pin and `skip_permissions` were ignored
  and the turn followed the global settings. It is now stamped as an iii conversation is
  (only without a `project_id`, `"none"` kept; the default folder only for a conversation the
  send creates), before the turn starts.
- An iii agent's `harness::ask` card stayed `open` (and a `question` item of the Needs-you index
  for every app) after the person answered it the way its tool result says, with their next
  message: the apps send the card's `Header: answer` lines through `harness::send`, and only
  `harness::ask::answer`, dismiss, withdraw, expiry and purge closed the entry. A person's message
  to the session through `harness::send` now settles the session's open cards of the iii model
  asked before it was sent, just after the send has answered (its result and latency never wait
  on the ask store): state `answered`, outcome `answered`, `by: {channel: "message"}` (a new
  channel, set by the harness only: `ask::answer` and `ask::dismiss` refuse it), the message text
  as `answer_text` (at most 4,096 bytes), and `harness::on-ask-settled` and the Needs-you item as
  on every settle. Nothing is delivered or appended: the message is the answer. A send is a
  person's only when it carries an `idempotency_key` (every app, ADE and terminal-client send
  does), has no session stamp, is no observer's activation, and its engine-stamped caller is not
  one of the workers that send on their own (`a2ui`, `acp-client`, `code-runner`, `control-plane`,
  `eval`, `iii-cloud`, `kanban`, `security-scan`, `sentinel`, `workflow`); `/compact`, a message
  without text, a deduplicated retry and the harness's in-process sends (a side chat's summary
  prompt) never are. An unkeyed send (the iii CLI, a script) settles nothing. A worker's card
  (`deliver_to`, or a `permission`, `trust` or `terminal` object) is still answered through
  `harness::ask::answer` only. A settle that fails is tried again (1 s doubling to 60 s, 10 tries
  in all, then left to the boot heal); closing one card gives up after 16 compare-and-set tries
  against writers that keep changing it. A person's send stamps its idempotency record (written
  on the send path already) with `person: true`; the transcript row itself stays origin-less,
  because any origin marks a user row as no person's for memory, session search and handoff. The
  legacy `harness::ask::settle` closes the card's entry too, delivering nothing (`answered` with
  `by.channel` `chat`, or `dismissed`), tried again the same way when that fails. At boot, in the
  background, an open card of the iii model closes when the console's `harness::ask::settle`
  record names it, or when the transcript after the card's result holds a later user message (no
  origin, not a card's delivered answer, sent after the card was asked) that is stamped a person's
  in that session or, sent before this harness began stamping, is the card's own formatted answer:
  one `Header: label` line per question in order, each answer an option label (a multi-select's
  labels in option order, joined with `, `), never an Other text. The first boot records when
  stamping began (`harness_ask` key `/person-stamps-since`, written once). Each session's
  transcript is read once for all its open cards and the first answering message settles a card;
  a session that cannot be read is logged and tried again on its own (up to 10 tries) while the
  others settle. Cards stuck by an earlier harness that the person answered through the card leave
  the Needs-you index without anyone writing again.
- A worker's relay state set while its card's answer was in delivery left the card
  `answering`: the close now keeps it.
- The 120 s watch of an `applying` relay could be lost: an older `harness::ask::relay` call
  finishing after a newer one cancelled the newer one's watch, and a watch whose state read
  failed gave up. A card's relay write and its watch now go one at a time (boot recovery reads
  the card again first), and the watch tries again, waiting 1 s doubling to 60 s, until the
  state answers; a newer state still ends it. When boot recovery cannot read such a card, it
  goes on (a saved answer is still delivered) and watches the card again in the background
  (1 s doubling to 60 s), from its state then. A relay of a multi-select answer that names no
  `choice` takes the answer's first pick.
- `harness::ask::open` for a question id that already had a card answered as if the new card
  were shown while the first one stayed. The same open again answers the stored card while it
  is open; a different one is refused with `ask.question_id_taken`, and one for a card no
  longer open with `ask.question_closed`. A turn the harness ends withdraws all of its open
  cards, however many earlier turns' open cards the session holds (one page of 200 could hide
  them).
- **A Stop can leave the queue where it is.** `harness::stop_and_hold
  {session_id, on_their_way?}`, internal, holds those messages the same way and
  then stops the turn. `harness::stop` and a parent's stop of its sub-agent hold
  those messages too, instead of writing them into the chat unanswered. In a chat
  another harness runs, every stop holds all that waits: its end used to start the
  next message, so the agent went on. An agent that somebody stops in its own
  terminal counts when its worker says so (`harness::turn::report` →
  `stopped_by: "person"`); with a worker that does not say it the queue goes on, as
  before. Words said aloud that can be given back (`options.voice.returnable`) are
  (`harness::on-message-returned`), not held. What the other harness's own worker
  queued goes on. An older harness does not know held messages: after going back to
  one it sends them like any other.
  A client without a Resume needs no change if it sends the person's
  messages with an `idempotency_key`: the next one sends what is held. A parent that
  stopped its sub-agent sends a task again that is still wanted; what a caller wants
  to run after a stop, it sends after the stop.
- A Needs-you permission item offered `quick` answers that could not work: a scalar `choice` on
  a multi-select question (refused by `harness::ask::answer`), and answers while the card's
  answer was already reserved (`answering`). `quick` is now only on an open card whose one
  question is single-select, so a reserved answer sets the item again without it. A reply of
  `approval::list-pending` without a `pending` array no longer clears the approval items
  (`{"pending": []}` still does).
- A Needs-you card could stay under the wrong conversation, or stay after it settled, when a
  session lookup or the note's read of the entry failed and the card got no other write: such
  a note is tried again (2 s doubling to 60 s), reading the entry as it is then, until it
  finishes. A note schedules or cancels that retry under the card's lock, so an older note no
  longer cancels a newer one's. An item that moves to another tree fires
  `harness::on-needs-you` `clear` for the root it left and `set` for its new one, at one
  revision.
- Needs-you revisions are kept before anyone can see them. The harness restores the
  high-water mark before it registers `harness::needs-you::list`, and does not start when the
  mark cannot be read or the new one written (20 tries, 250 ms apart; a missing mark is a
  first run); likewise it is not ready until the cards are rebuilt from the ask store (a saved
  card that cannot be read fails the try). A mark is never written below the one kept, and a
  reconcile keeps a mark covering its whole batch, counted from where another run's mark moves
  the counter, before applying it; when it cannot, the batch waits for the next round.

- Background shells and monitors of another harness (tech-specs/2026-12-chat-harnesses H26).
  A harness can declare `capabilities.background` in its `<namespace>::harness::describe`
  (`false` when absent; iii declares `false`): its worker keeps each conversation's
  background shells and monitors in `<id>::background::list|read|stop|on-changed`, with
  acp-client's wire. The catalogue keeps the flag and `harness::harnesses::list` passes it
  on, as `steer`; the apps show the Chat's background tray for a row that has it and whose
  four functions are listed. Agents cannot call `*::background::list|read|stop|on-changed`
  (H18's suffix list): they read and stop another agent's processes.
- Claude Code accounts in another harness (tech-specs/2026-12-chat-harnesses H22, H23).
  A harness can declare `capabilities.accounts` and `capabilities.retry` in its
  `<namespace>::harness::describe` (both `false` when absent; iii declares both).
  - `accounts`: every turn that starts in it (a send, a queued message, a notification, a
    retry) is resolved to a tmux Claude Code account as an iii `claude-code` turn is
    (D139: the conversation's `claude_account`, its project's pin, else the global), and
    `<namespace>::harness::turn` gets `account {id, source}`; no tmux, no `account`. A pin
    to a removed account fails the turn before the worker runs, with the iii loop's error
    notice (`harness.unknown_account`, `details {account}`); accounts that cannot be read
    (asked twice) fail it with `harness.accounts_unavailable`, retryable. The turn record
    keeps the account; `harness::status` shows it (verbose) and
    `harness::on-turn-started` carries it.
  - `retry`: `harness::retry` on the conversation's failed last turn starts a new turn in
    its worker with `retry: true` and no message, on the failed turn's inputs and a newly
    resolved account; nothing is appended. A turn refused before its worker ran (an
    account it could not use, or metadata that could not be read), or one its worker did
    not take, or that its worker reports `undelivered`, is retried with the message it never
    handed over instead; after such a refusal, or a worker's `undelivered` end with a
    `failure`, the later queued messages stay queued until that retry's turn ends, and a
    send or notification that arrives meanwhile is queued behind it while the harness starts
    that retry itself (once per new message; refused again, the new message stays queued).
    A send from the harness's own worker (work its agent already runs) starts at once.
    `busy` while a turn runs, `nothing_to_retry`
    when the last turn did not fail; a harness without `retry` still answers
    `unsupported_by_harness`.
  - `harness::turn::report` takes `failure {code, retryable, details?}` for a failed end
    (a Claude Code usage limit is `llm.usage_limit` with its window, reset and account),
    which `harness::status` answers as the turn's `failure`, and `undelivered: true` when
    the worker failed before it handed the message to its agent (the retry hands it over).
- **Taking a message out of the queue rings `harness::on-message-queued`**, as editing
  or moving one does, so that every view of a chat stops showing it.
- A message sent while another harness works goes into its running turn
  (tech-specs/2026-12-chat-harnesses H24). A harness can declare `capabilities.steer`
  (iii declares it); the turn record keeps it from the turn's start. A `harness::send` for
  a running turn of such a harness that is not being stopped, with nothing queued before
  it and not sent by the harness's own worker, is offered to
  `<namespace>::harness::steer { session_id, turn_id, harness, message, user_entry_id }`
  (3 s) before it would be queued; when the worker takes it, the message is appended then
  and the send answers `merged: true` with the running `turn_id`, as iii's steering does.
  A refusal, an error or a timeout queues it as before; notifications still wait for the
  turn. Agents cannot call `*::harness::steer` (the H18 guard, here and in code-runner).
- Agents cannot call `claude-code::*` (provider-claude-code's Chat harness: the observer
  that ends a conversation's background session, the list of its terminals), whatever a
  policy says, as for `acp-client::*`; fp and code-runner refuse them too.
- **The harness says when another harness came or went.**
  `harness::harnesses::on-changed { connected }` follows once the harness itself
  has the change, so nobody has to ask it again on a timer.
- A harness names its icon in `<namespace>::harness::describe`: `mark`, the id of a
  provider mark the apps carry (`claude-code`), and `icon_svg`, its own monochrome `<svg>`
  (at most 32 KiB, llm-router's rule for a provider's). `harness::harnesses::list` passes
  both on, so a new harness shows its icon without an app release. A malformed one is
  dropped and logged; the harness stays listed.

### Changed

- A turn's step reads the chat from its latest `compaction` record (or from the kept tail it
  names, when that starts before it) with `session::messages { start_at }`, instead of every
  page of the active path: on a 2,000-entry compacted chat, 33 entries instead of 2,022. The
  step still sees what it did: the first `runtime_context` entry is fetched on its own, and it
  reads the whole path when a record has no summary or a missing, non-string or off-path
  boundary, when a `message_order` crosses the cut, when the previous step's watermark (or,
  without one, a reply or notice this step wrote) lies before it, when Memory's pre_generate
  hook is bound, and with a session-manager that predates `start_at`. A compacted window
  without the todo call checks the log for a `harness::todo` result only when an open list
  would be told back. That lookup and the `runtime_context` one read the branch the step read,
  and a branch switch between the read's pages, a failed `runtime_context` lookup or one a
  session-manager answered without `start_offset` reads the path whole. A `message_order` moves
  only messages logged before it, so one before the cut never reaches into it. A chat never
  compacted takes one call per page, as before. Compaction, titles, hand-off and the other
  readers still read the whole path.

- `/compact` sent to a foreign harness whose capabilities name `compact` goes to its worker
  as the turn's message, and its agent compacts its own conversation. A harness that does
  not name it still refuses it with `unsupported_by_harness`.
- `harness::link-card` with another ticket on a root session that already links one
  replaces the link instead of refusing (`already links ticket`), so a later goal's run
  shows its own card in the Runs view. The same ticket again still writes nothing, and the
  root's other metadata is kept. Questions accepted earlier keep the card they took.

### Fixed

- A Claude Code sub-agent no longer shows as failed while it runs. provider-claude-code
  0.4.0 stores each sub-agent's child conversation with `harness: "claude-code"` and
  `metadata.agent`, and no foreign turn record of its own; the status repair (any read of
  a `working` session: `harness::status`, Stop, the boot sweep, the foreign-turn liveness
  pass) took it for a foreign conversation whose turn was lost and wrote `error` ("This
  conversation's turn was lost: the harness has no record of it.") over every live
  sub-agent. A session whose status another agent worker owns (`metadata.agent`) is now
  left alone whatever harness it names; a conversation the apps start in another harness
  (no `metadata.agent`) still ends as lost, and an iii session still goes back to `idle`.
  A sub-agent already left in `error` stays so until it finishes (`done`), unless the
  provider-claude-code with the matching fix writes `working` back on its next transcript
  line.
- **A send no longer asks the engine for its function list.** Every send looked
  there for the directory worker, to find a stored default prompt, and waited for
  the answer: a second on a busy engine. The harness's own copy of the registry
  is enough now when it lists the worker.
- A turn that names only a model (`claude-code/…`, `codex/…`, a bare id the router
  resolves) no longer stores its replies with an empty `provider`. The final write records
  the provider that served the reply, so `harness::metrics` `by_model` and the
  `harness_model_calls` usage telemetry name it instead of `""`. Needs session-manager's
  `session::update-message` `provider` field; an older session-manager ignores it and the
  provider stays empty as before.
- **A finished answer is kept while the session store is away.** The last write of
  an answer was tried once. When `session-manager` was restarting or slow at that
  moment, the step ran again: the model answered a second time, billed again, and
  the first answer was overwritten. When its storage failed, the turn ended as
  failed. The write is tried again for about a minute now. It and the write of a
  function's result are also tried again when the store went away during the call.
- **A queued message moved while another one is edited ends where it was asked for.**
  `harness::move_queued` could answer `moved: true` with the message one place off. And one moved
  while the queue is written into the chat no longer lets those behind it go first.
- **One queued message can be sent at once.** `harness::send_queued { session_id,
  entry_id }`, internal, puts it into the running turn or starts one with it, and
  leaves the rest of the queue as it is. When the agent doesn't confirm that it took
  the message, it is held (`held_for: "unconfirmed"`) instead of being sent twice.
- **Pull requests, issues and tickets are linked to a chat.** `harness::link`,
  `harness::unlink` and `harness::links` for one chat, `harness::linked-chats`
  for one item. An address of GitHub, GitLab, Bitbucket, Forgejo, Gitea, Jira or
  Linear is enough; any worker links an item of its own by `kind`, `provider`
  and `key`. The links are the root session's metadata (`linked_items`), so
  `session::list` carries them. What was unlinked is not linked again by itself.
  An agent of iii's own harness links and unlinks with a direct call only, in its
  own chat: not from a shell command, a call inside another or a script.
- **A message can wait for the running turn to end.** `harness::send` with
  `options.after_turn` keeps a person's message out of the turn that runs: it gets
  one of its own afterwards, on the model it was sent with. Without the option a
  message joins the running turn, as before.
- **A chat at its usage limit carries on by itself.** With the new Chat setting
  `limits.carry_on` (`harness::chat-settings`, off by default), a chat whose
  answer hit its provider's usage limit waits until the limit is back and then
  runs the failed answer again, once, as `harness::retry` does, in iii's loop
  and in every harness that declares `retry`. Without a time from the provider
  it tries after 2, 5 and 15 minutes and then gives up. It survives a restart,
  does not start more than 24 hours late, nor while the chat is archived or a
  card is open, and `harness::stop` ends the wait. `harness::usage-limits::list`,
  `::carry-on` and `::dont-wait` (internal) read and change it per chat, and
  `harness::usage-limits::on-changed` says every change. `harness::status` carries
  `waiting_for_limit` while the failed turn is not the end. A sub-agent's parent
  hears of the failure only when the sub-agent no longer waits; of a wait of more
  than five minutes it is told once, unless it would run into the same limit. A
  sub-agent doesn't start by itself while its parent is archived, unless a person
  told that sub-agent to carry on. A side chat that
  consults another harness's conversation only says when the limit is back.
  The queue waits along, with what observers and other agents send meanwhile, and goes on
  after the answer; it stays held when the wait ends without one. While a schedule's message
  is in it, the chat tries for up to a day.
- **`/clear` starts a fresh session in the same chat.** The history stays on
  screen, and the agent starts with nothing from before. It works from every
  client, in iii's own loop and in the harnesses that declare `clear`. Before,
  the model got the word as a sentence, and Claude Code started a session the
  chat didn't follow. Only a person's own message clears a chat.
- **A queued message can stay in the queue while it is edited.** `harness::hold_queued
  { session_id, entry_id, held, editor? }`, internal, holds it at its place (`held_for:
  "edit"`) until the person is done, in every tab in which it is open (`editor`), so
  nothing reads it half-written and a client that goes away doesn't lose it.
- **A chat's metadata is no longer written back whole.** A send that stored the
  folder, model or language, a worktree the session moved to and a re-tasked
  sub-agent each wrote back what they had read, and so undid what somebody else
  had changed meanwhile, such as a link. They write only their own keys now.
- **`/clear` waits its turn.** While the chat works or messages wait, it takes its
  place in the queue (`harness::status` → `queued[].alone`): what stands before
  it runs in the old session, what stands behind it in the new one. It can be
  moved, edited and removed, and an edit to `/clear` makes a queued message the
  command. A Stop holds it with all behind it, and so does a refusal, which the
  chat explains. Before, `/clear` was refused then.
- **A queued message can run on the model picked since.** With `options.model_follows` on
  `harness::send` its model and effort are the conversation's, and `harness::repick_queued
  { session_id, model?, provider?, thinking_level?, provider_options? }`, internal, changes them
  while it waits, paused or not, in iii's loop and in every other harness. Without the option a
  message keeps the model it was sent with, as before.
- **A local model's path no longer goes into the anonymous usage reports.** A
  model named by a path or a model file is reported as `local`. A relative folder
  with no file ending looks like any other model id and stays.
- A reply cut at the model's output limit before it made a call or wrote any text (only
  reasoning, or nothing) no longer ends the turn with the task undone: the turn goes on
  with an `output-limit` `model_notice` that asks the model to continue with less
  deliberation, at most 2 times in a row (`length_cuts` on the turn record); the third
  such reply ends the turn as before. A provider error retried between them does not
  reset the count; any other reply does. The cut reply stays in the transcript but is not
  sent to the model again. Under a JSON output contract it keeps its validation retry. A
  reply cut after it wrote text still ends the turn on that text. After a reply kept beside
  `harness::set-description`, a next step cut this way also goes on instead of ending on
  the kept reply, which is still the result if the turn then ends with no text.
- **`/compact` waits its turn.** Sent while the agent works, it takes its place in the
  queue and runs when the turn has ended; what was sent after it is read when the compaction
  is over. `harness::send` answers `queued: true` then, without `compaction`. "Send now"
  runs it at once beside the turn, as every `/compact` did before, and a queued message can
  be edited into one. A Stop ends a `/compact` that runs in a chat without a turn, and holds
  what waits behind it.
- **A message the agent may already have isn't sent twice.** When another agent's worker
  doesn't confirm a message sent into its turn, the chat can't write it down, or the harness
  dies while the worker gets it, the message is held as `unconfirmed`. Before, it went out
  again after the turn, or came back to the person as not sent.
- **After a restart in the middle of a reply, the answer to a waiting message stands below it.**
  The interrupted step runs again and writes where its half-finished reply stood. It took the
  messages that waited along, so its answer to them stood above them and the chat looked
  unanswered. They are now read by the next step, or by a turn of their own.
- **A new worker's functions are there at once.** The harness reads the engine's
  functions again when a worker announces itself, with every schema, and when
  functions change. When the first was slow and ended last, it put the older
  list back: a harness or function that had just come was missing for every chat
  until the next change. The reads take turns now, the harness's first one too,
  and changes that come during one are read together after it. A call the engine
  doesn't answer keeps what there is, and what was missing is read again. At its
  start the harness listens for changes before it reads, for functions and skills.
- **What waits is held after the person's no.** Some agents end their turn as completed when the
  person refuses what they asked for. When the worker reports `stopped_by: "person"` then, the
  next waiting message no longer goes out right after the no, also when the queue can't be held
  just then, and a message from before the no that arrives after it lets nothing go.
- **A message sent into another agent's running turn says whether the agent has read it.**
  `harness::status` lists it in `steered[]`: not read yet, read, or never confirmed before the
  turn ended. A worker takes part with `confirms_read: true` in its answer to
  `<namespace>::harness::steer` and `read` in `harness::turn::report`.
  Messages that joined one of iii's own turns are listed too, and so are the notices of
  observers with a `rule`.
- A call an `agent_call` model made under its target's own name (`coder::read-file` with
  `{description, payload}`, which provider-claude-code models send now and then) ran as the
  wrapper would, but stayed in the transcript as the model wrote it: the Chat cards named the
  function and showed `{description, payload}` under ARGUMENTS, and the model saw its own
  direct calls in its history. The harness now records such a call as the `agent_call` it ran
  as, `{function, description?, payload}` under the same call id, in the reply's final write,
  before any hook or dispatch reads it and before the reply is ever sent back to the model.
  Streamed revisions keep the call as the model emitted it (whether a call may be recorded
  depends on what follows it), so its card turns into the wrapper's when the reply ends. A
  stringified payload is recorded as the object that ran; a call with no `payload` records the
  arguments its target got. Readers that unwrap the wrapper (the cards, the reconciliation
  intent, the description `pre_call` hooks such as approval-gate get, the chat files,
  `session::messages-tail` labels, eval) read it like any wrapper call. Left as written: native
  exposure, the harness's own tools, `submit_result`, real wrappers, arguments the turn loop
  refuses (`_partial`, `_raw`, `_invalid`, a payload that is not an object: the refusal quotes
  that text), and a call with a thinking block after it in the same message, whose signature
  covers the call. Stored transcripts are not rewritten.

## 1.15.0

### Added

- Context snapshots report `categories.summary`, the compaction summary, outside
  `system_prompt` (context-manager 1.4.0's `summary_tokens`; an older context-manager
  reports 0).
- `harness::compact {force}` and `harness::send` `options.force` compact a conversation
  even when it still fits, keeping only the last exchange verbatim. `force` is ignored on
  a send that is not a `/compact` message.
- A side chat starts with its conversation's context snapshot, marked `inherited
  {tokens, session_id, entry_id}`, and its own cost at 0. Each next snapshot of the side
  chat keeps `inherited` until a compaction replaces the copied history.
- Chat settings hold `default_model {model, thinking_level}`, the model new conversations
  start with on this engine, for every device. `harness::chat-settings::get` and
  `on-changed` always carry the key (`null` when unset); `set` replaces it whole, `null`
  clears it, and a `model` that is not `"<provider>::<id>"` (up to 200 characters) or an
  empty or over-32-character `thinking_level` is refused with `bad_setting`.
- A configuration entry of its own, `harness-chat` (`default-harness-chat`), holds
  `default_model` and `folder_preload`, so rolling back to an older harness keeps
  booting: the `harness` entry of 1.14 and earlier refuses unknown keys. At boot the
  harness moves either key a pre-release build left in the `harness` entry there.
- `harness::metrics::usage {from_ms, to_ms}` answers tokens and cost per provider and
  model, per conversation (subagents included), for side chats, and per project. It reads
  a daily ledger the harness keeps from this version on, in the state scope
  `harness_usage_daily` (`<yyyy-mm-dd>/<root session id>`); a window that starts before
  its first day is not `complete`. A window over 366 days is refused
  (`invalid_request`); rows older than 400 days are dropped; a row lists at most 50
  sub-agent sessions and counts the rest; titles come from one `session::list` page
  (null for the others).
- `harness::context-items` lists `files`: what the conversation and its subagents read,
  created, edited, deleted or moved, with line counts when known. Rows carry `path`,
  `rel_path`, `actions`, `by`, `own`, `entry_id`, `last_at_ms`, `read_at_ms`, `count`,
  `added`, `removed`, `from`, `stale` and `changed_by`; 200 at most, and
  `truncated.files` counts the rest. The model's file paths are normalized (`.`, `..`,
  double slashes) before they are keyed; a path outside the folder has no `rel_path`.
- The harness notices when a file the agent read changed since: a `file-changed` notice
  in the conversation, a line for the model, and `files[].stale`. It keeps a read ledger
  per session, in a state scope of its own (`harness_read_ledger.<session_id>`, key
  `ledger`: a session's 200 most recently read paths, deleted with the session; the 500
  sessions that read most recently keep theirs), and the last writer of each path
  (`harness_file_writers`, its 5,000 newest entries), and checks at each turn's first
  step and before a `coder::update-file` to a file it read. Ledgers a pre-release build
  kept in one scope (`harness_read_ledger`) move to their own at the start.
- `harness::context-items` keeps its work per call to what changed: an unchanged
  session's index is shared, not copied, and each session's files are summarized once
  per change; the in-memory indexes are bounded by their size as well as their number
  (256 sessions). Line counts are read only for the rows it sends, and a row with a
  change the ide no longer has asks for no more. The subagent tree is listed a level at
  a time, 8 lists at once. The shell's turn log and the read ledger a call read serve
  the next calls until the conversation or a subagent changes, once they had all been
  idle for 10 s (else for 3 s).
- `harness::context-items` links include the pages the agent fetched
  (`source: "fetched"`, `title`, `session_id`).
- A conversation in a folder starts with the coder, shell and web::fetch contracts
  preloaded (`folder_preload`), as many as fit in 10 % of its model's input window,
  counted at three characters a token (the list's last ones are left out first); none
  for a model with an input window under 32,000 tokens or one the router does not
  list. An id several providers serve is sized by the smallest of their windows.
- After a conversation's first turn the harness writes its title once
  (`title_by: "harness"`), unless the person or the agent named it; a client's
  provisional title (`title_by: "client"`) may be replaced. Chat settings say
  `titles: "harness"`. An answer without a title is asked once more, and logged with
  its stop reason and length only, never its text. A title call counts in the daily
  usage only when it reports usage, and a failed one counts as failed. Conversations
  with an `external_source` (imported, or from a channel) and automation sessions are
  not titled.
- Once, when a later turn of a root conversation ends with every sub-agent finished, the
  harness writes the description it wrote after the first turn again, from the first
  message and that turn's reply, unless the person or the agent changed it since
  (`harness_description_at_ms` marks the harness's own).
- An explicit request for sub-agents is treated as an instruction; `harness::send`
  `options.parallel` asks the agent to split the request into sub-agents.
- Retrying a sub-agent's failed turn wakes its parent again when it ends
  (`harness::retry` `report_to_parent`, default true).
- A child report's wake carries `origin.child_report`: `child_session_id`, `name`,
  `status` (`done` or `failed`), `duration_ms`, and `error`, `reply_first_line` and
  `stop_reason` when known.

### Changed

- `/compact` keeps the person's command as a `command` entry (with the time it was
  sent), written only when a compaction starts; the start notice has its own id. One sent while another compaction
  runs answers `busy` under the command's id, and a retry whose row is already there is
  answered as a duplicate. Compaction notices carry `context_before` (and
  `context_after`), and the start notice the `instructions`. A `/compact` that worked
  reads "Compacted · 33k → 15k tokens".
- `harness::metrics` no longer counts the history a side chat copied: a forked session
  reports it apart as `forked`. The anonymous usage report stops taking that history as a
  fork's baseline; a row an older version wrote drops it once.
- `harness::harnesses::models` passes llm-router 1.7.0's pricing `tiers` through.
- The default prompt asks for folder-relative `path:line` file references.
- `harness::set-description` may replace a client's provisional title
  (`title_by: "client"`).
- A seeded `<preloaded_functions>` block (the folder preload, a child's contracts) is a
  prompt-cache section of its own between the stable prefix and the session context, so
  later conversations on the same profile and policy read it from the cache. Sessions
  that started with the block in their session context keep it there.

### Fixed

- Per-session lock entries are dropped once unused, so they no longer pile up for the
  life of the process.

## 1.14.0

### Added

- **Harnesses** (tech-specs/2026-12-chat-harnesses). `harness::harnesses::list {}`
  (internal) answers the harnesses a Chat conversation can run in, `{ default: "iii",
  harnesses: [{ id, name, description, worker, state, detail?, capabilities }] }`: `iii`,
  this worker's own loop, first, then every harness an agent worker describes with
  `<namespace>::harness::describe` (3 s each; a malformed, reserved or repeated
  description is left out). `state` is `ready`, `sign_in`, `install` or `soon`;
  `capabilities` are the composer controls (`model`, `effort`, `profiles`,
  `attachments`, `compact`, `stop`, each a boolean).
- `harness::harnesses::models { harness? }` (internal) answers the models a conversation
  in a harness can pick, `{ harness, providers, models }` in the shape of llm-router's
  catalogue: for `iii`, `router::provider::list` and `router::models::list` passed
  through; for another harness, its `<namespace>::harness::models`. The Chat's model
  picker reads it instead of the router. `harness::harnesses::on-models-changed
  { harness, provider? }` announces a change (for `iii`, llm-router's model and
  provider change events, which the harness now observes).
- `harness::send` takes `harness`. Only `iii` runs here: another id is refused with
  `unsupported_harness`, and `iii` for a session another harness runs with
  `harness_mismatch` (both `harness/rejected`). Without it, a send runs as before.
- Every session this worker creates (sends, sub-agents, side chats) records
  `harness: "iii"` through `session::create` / `session::ensure` (session-manager 1.4.0;
  an older one ignores it).

### Fixed

- A session `harness::send` starts for another client (a workflow node, a kit, the
  CLI) now records the folder its first turn runs in and its model in the session's
  metadata (`fs_scope.root`, and `model` as `provider::model`), as a console chat and a
  spawned child do. The Chat read "Choose folder" and "Choose model" on such a chat,
  since both lived on the turn record only; keys the session already names are kept,
  and a side chat names no model of its own. A child `harness::spawn` creates records
  its model the same way (its folder already was): the Chat read "Choose model" on a
  child through its whole first turn, until a reply named one.

## 1.13.0

### Added

- **Autocompact** (chat-projects phase 3). A conversation compacts by itself when its
  context passes a number of tokens set globally (`autocompact {mode: "off" | "tokens",
  tokens?, instructions?}` in the configuration, through `harness::chat-settings`), per
  project (`autocompact`, accepted by `harness::projects::create` too) or per conversation
  (`metadata.autocompact`), each `{mode: "inherit" | "tokens" | "off", tokens?}`. The first
  level that is not `inherit` decides; a side chat follows its conversation, a sub-agent its
  project. Writes are checked: `bad_setting`, `bad_tokens` (20,000-2,000,000) and
  `bad_instructions` (over 1,000 characters).
- **The end of a turn** compacts once the last step's billed input (`input + cache_read +
  cache_write`; the snapshot's `total` when the step reported none) plus its output reaches
  the threshold (when it is below the model's `usable`), before the queue drains: the record
  stays `running` with `compacting`, a send queues and runs after it, a Stop abandons the
  summary (`status: "cancelled"`) and only that (a message queued during it still runs),
  sub-agents never do it, and `harness::on-turn-completed` carries the refreshed snapshot.
  `harness::side-chat::open` takes a compacting turn's reply as final;
  `harness::side-chat::summarize` answers `side_chat_busy` while it compacts.
- **Inside a turn** `context::assemble` gets `compaction_budget` (the setting plus
  `max(10 %, 20k)`), `compaction_instructions` and the turn's `provider_options`
  (context-manager 1.3.0). A failed or busy inline attempt drops the budget for the rest of
  the turn; a context-manager without the budget echo runs the turn without it.
- **Contract C on every compaction**: the `compaction` record and `harness::on-compaction`
  carry `trigger` (`command`, `auto`, `inline`, `limit`), `source`, `threshold_tokens`,
  `rule`, `context_before` and `context_after`; inline compactions get a `compaction_id` and
  emit their `completed` phase. The context snapshot gains `autocompact {setting_tokens,
  effective_tokens, cap_tokens, rule}`.
- **The notices say why** a compaction failed, from context-manager's `failure`: "a larger
  context window" only for an input too large, and a usage limit names the account with no
  clock time. After a failure, or a gain under 10 %, the next attempt waits until the
  context grew by another 10 % of the threshold (`harness_autocompact/<session_id>`); a usage
  limit starts no back-off.
- **`harness::autocompact::models`** (the models that ran a turn here in the last 7 days,
  with their limits) and **`harness::autocompact::log`** (the last 50 automatic
  compactions), both internal and denied to agents. Deleting a session drops its back-off
  and its log entries.

### Changed

- `/compact` and `harness::compact` run the summary on the conversation's Claude Code
  account (resolved at the call; a side chat uses its lock's) instead of the global one.

### Rollback

The configuration refuses unknown fields. Once the global autocompact setting holds
anything but its default (a mode of `tokens`, or a size or instructions, which stay stored
while the mode is `off`), a harness below 1.13 does not boot on that configuration: remove
`autocompact` from the `harness` configuration entry before rolling back. The default (off,
with no size and no instructions) is never stored, so an install that never set a size, or
cleared it, keeps a configuration older versions read. The other state it writes
(`harness_autocompact`, `harness_autocompact_log`, `harness_autocompact_models`, and the
new fields on turn records, snapshots and compaction records) is ignored by older versions.
