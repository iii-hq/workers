# Changelog

## Unreleased

### Changed

- **A story preview has an origin of its own**, as has every page a worker serves under `/ui-files`.
  It is no longer a page of the console, so `localStorage`, `sessionStorage`, cookies and IndexedDB
  are not available inside a story; one that uses them without a guard shows an error or stays
  empty. A picture, sound, video or font of a type the stories worker does not know (`.bmp`, `.wav`,
  `.ogg`, `.mov`, `.eot` and the like) no longer loads inside a story. If you opened
  stories before, clear the browser's cache once after the update: files it kept can leave a preview
  empty. Behind a proxy that signs people in with a cookie or HTTP login a preview can stay empty,
  and clearing the cache does not help there.
- **Claude Code installs from the ADE.** Ticking Claude Code in setup on a computer where it is
  neither installed nor signed in installs its CLI, with no terminal and no Node.js, and signing in
  to a Claude account installs it first when it is missing. The Claude Code provider's own screen
  (the model picker's Claude Code page) has an "Install Claude Code" button in its Sign-in card, and
  once the CLI is there it shows the command that signs in, by the CLI's path. All three need a
  `provider-claude-code` that can install it; with an older one, or when the install fails, the ADE
  shows the command, now Anthropic's own installer instead of npm.
- **Sub-agents no longer push your chats off the list.** The sidebar lists the 200 newest
  conversations, and the sub-agents and side chats beside them no longer count, a workflow's
  included. Older ones come with "Load more" at the end of the list, and the number on a group counts
  its conversations only.
- **An agent settles where a worker's new page opens before it writes one.** The iii app doesn't show
  an ADE page and the ADE doesn't draw a native screen, and the skills said neither. When the person
  didn't say, the agent looks at where the conversation comes from: in the iii app it makes the native
  screen, and in the ADE it lets the person choose.
- Switching a conversation to a model the router no longer lists is refused while
  `context-manager` only remembers its limits, as it is for one it knows nothing about.
- **The model's button says the level by its name.** "Default (Medium)" is "Medium" there. Where
  the model doesn't say which level is its default, the button says nothing; the picker still says
  "Default". Who serves the model and how it is paid for has no button of its own beside it any
  more: it is the picker's last line.
- **You choose which buttons the message box has.** Right-click them, open "Edit buttons" behind the
  "+", or go to Settings › Chat. Decision model, agent, memory, mode, permissions and the controls
  workers add can each be taken out; the model always stays. What you take out is behind the "+",
  and comes back by itself while it isn't at its default, so a chat that runs on Full still says so.
  Nothing is taken out until you do it. The choice is one entry in `configuration`
  (`console-message-bar`), so every device follows.
- **The message box is calmer, on a phone most of all.** The microphone and Send share one place:
  the microphone while there is nothing to send, Send once there is. On a phone the box is one line
  until you tap it, with the permissions in sight when they let more through than asking. The "+" is
  a list on a desktop too: files, commands, dictation and what the chat's other choices are set to.
  The palette opens it as "Chat options". What is at its default is only its icon; Auto and Full
  always say their word. Both message boxes have it.
- **"Create repository" is in the folder's menu.** It stood beside the folder above the message box,
  where it took the room of the branch. In a started chat it is in the Context pane, under Project.
  A worker can put a row of its own there: `host.chat.registerFolderAction`.
- **The model's name stays readable in a narrow composer.** In the message box itself the harness
  is only its logo (its name is in the tooltip), and the decision model and memory are icons. The
  agent and the effort fold earlier than before, one after the other, and the permissions give up
  everything but their word.
- Enter that finishes a word in an input method (Japanese, Chinese, Korean) no longer runs the
  palette's first result.
- **A chat whose folder is gone stays where it is.** Opening it, or sending in it, used to move it to
  the default folder, and the next message then worked there. Now nothing is sent, the text stays in
  the composer, and a notice above it offers "Check again", "Choose folder" and "Go on without a
  project". A folder that is back is noticed at the next message. A new chat still starts in the
  default folder when the one it was given is gone, and now says so. Messages that were already
  queued are the harness's and still run.
- A double click on inline code in a reply marks all of it, a command or a branch, not one word of it.
- **A long reply costs less while it is written.** Blocks that are finished keep what was drawn; only
  the last one is read again as text arrives.
- **One set of logos.** A harness, the service behind it and its models show the same logo in the
  same colours in the composer, the chat, the sidebar, the pickers, Settings and setup. Codex was a
  blue cloud in one place and OpenAI's mark in another. The logos are T3 Code's, and the ACP
  registry's for other agents; they ship with the console, which never loads one from the internet.
  In the sidebar an agent the console doesn't know shows the logo it brings instead of a letter.
  In a reply's header the model's logo now stands beside the model's name. The console serves
  their notices at `/NOTICE.txt`.
- **Folder and branch leave the composer once a chat has started.** The row above the message box is
  there while you choose them, and goes with your first message. It comes back when that message
  was refused, and when the folder can't be reached. A chat keeps the folder it was
  started in; one that was started without gets a folder once, in the Context pane. The pane says
  which it is, under Project, and has the branch; "Change branch" in the palette leads there.
- **The permissions are in sight on a phone too.** They stood only inside the "+" sheet. An icon
  beside the "+" now shows the mode, and a tap opens the choice. Each mode has an icon of its own:
  a shield for Manual, one with a check for Auto, a crossed-out one for Full.
- **An ACP agent's requests follow the permission mode in the composer.** With an acp-client
  that follows it, Manual, Auto and Full count for the requests Codex and the other ACP agents send. Codex in its
  default mode, Auto review, sends none. Where
  something else decides, acp-client's settings or a mode picked in the agent's list, the composer
  shows that ("Allows all", "Allows edits" or "Shows requests") in place of a permission mode that
  would not count. The acp-client form has the choice "Follow the chat's
  permission mode", its default. In a narrow composer the permission mode keeps its word; it folded
  to a shield before. An older acp-client with no `auto_allow` set still allows every
  request, though the form then shows the new default: update acp-client with the ADE.
- **A model's name in the picker comes first.** In Line and T3 Code's style it has the row to
  itself: where two providers serve the same model, the provider stands under the name, and a long
  name takes a second line. In Classic the provider stays beside it and gives way first.
- **Providers have a dialog of their own.** Who serves iii's models, their settings and adding
  one: from the picker's +, Settings and ⌘K. "Manage models" is about models alone now: which ones
  are starred, and the five that stand first. It does so for every harness. A model you never use can be
  hidden from the picker in its provider's settings, or for another harness in Settings › Harnesses. xAI's notice about its
  last model lookup stands in xAI's settings.
- **One picker for the harness, the model and its options.** The composer's model button opens
  one picker for all three: the harnesses in a thin column, their models beside them, and with
  those the effort, speed and other options of the current model. It searches all harnesses and
  works by keyboard alone. It says what a switch of harness does to the chat before you click, and why something
  can't be changed. The separate harness button is gone.
- **Three styles for the model picker.** Classic is the one you know, with the thin column of
  harnesses and, where a model has a choice, its context size; on a phone it stays the sheet with
  each provider's models, and the harnesses stand over them. Line shows harness, model and effort
  in three columns with one line through what is set, and a dotted one to what you only look at.
  T3 Code's has T3 Code's own look. Change it in the picker's last line or in Settings › Appearance;
  it changes at once, and on every device.
- **The models you use come first.** A harness with many models shows your starred ones, in the
  order you give them, the ones you used last there, and then the newest of each line. All the
  others are one row below. You can star as many as you like; Classic shows the first five.
  A search goes over all.
- **The Console proves it changes secrets for the person.** The `/ws` proxy adds the `secrets`
  worker's manager token to the page's `secrets::set`, `access`, `import` and `delete` calls. A
  `secrets` worker from before the token gets the calls unchanged. Update the ADE before
  `secrets`: with an older ADE, a newer `secrets` refuses to store a key from the Console.
- **What you attached stays in your sentence.** In a sent message a picture's or file's chip stands
  where you put it, with its name and the picture itself, small. One tap opens it. Before, all chips
  moved to a row above the words. The same after a reload and in a fork, and in the message box.
- **The agent takes the picture you point at in your sentence.** "Make [shop.png] look like
  [bikes.png]" reaches it as one sentence with both names, and each picture comes with its name, in
  the order of the sentence. The console writes `@attachment(id="…")` where a chip stands, as the
  iii app does, for every agent that says it reads it (`attachment_mentions`); for others a file goes
  between the words. Before, the pictures came last, without a name, in the order you added them, and
  with two screenshots the agent often took the wrong one.
- **A mentioned chat shows its title as it is now.** Rename a chat and every `@session` pill and
  its preview card say the new name at once, in every open tab; delete it and the pill stops being
  a link. Before, a pill kept the title it had read until it was drawn again. A title that is
  cleared goes away too, also in the chat list, where the old one stayed until a reload.
- **The composer says what really holds for permissions.** A chat on Claude Code showed iii's
  "Manual", "Auto" or "Full", which have no effect there: Claude Code has a mode of its own. The
  composer now names that mode in its place, "Skips prompts" when Claude Code asks for nothing. A
  chat on iii with no approval worker connected showed nothing; it now says "No prompts", and a side
  chat of another agent's chat says "Same as its chat". A click leads to the setting that decides,
  the project's or the general one, or to the workers page, and the tooltip says which.
- **Another engine's worker pages load once you trust that engine.** Each saved engine or iii Cloud
  computer in Engines has a "Trust this engine" switch, off to begin with, also for the ones you
  already saved. Until it is on, the IDE, Kanban, the microphone and the settings forms workers
  bring stay out of that engine's tabs, and the console says so. Chats, traces, workers and the
  ADE's own settings work as before.
- Opening the console no longer installs `voice` in the background. Click the
  microphone in the composer to install it and start dictation.
- **A closed call shows its command without the passwords and tokens in it.** Its row reads
  `API_KEY=••• make`, and so do the background list, a running monitor's card and the preview of a
  chat to import. An argument named `password` or `api_key` reads `•••` too. The common forms are left
  out, not every possible one. Open the call to see the whole command. A call that waits for your
  approval looks as before.

### Added

- **A chat says who started it, when no person did.** Where it begins: "Started by the schedule
  “Morning check”", from the `started_by` the harness records for a worker's send. A saved
  schedule's own chat is listed with the person's chats; other automation keeps to its filter.
- **Search says why it found a chat by its pull request or branch.** With no message to show, the
  palette names it under the title: `acme/shop#12` or `feat/login-fix`. Needs the session-manager
  that finds chats by them.
- **A chat in Claude Code, Codex or another agent takes the name its agent gives it.** The first
  words stay as its title only until then (`title_by: "client"`).
- **Keep folder and branch above the composer,** in Settings › Chat. A started chat has them in the
  Context pane; with this they stay above the message box as well. Off at first.
- **A star on every model.** A click on it puts the model among the starred ones, or takes it out.
  There is no limit of five any more. A star belongs to the harness it was starred in; the ones you
  already have stay, and are shared by every harness that offers the model.
- **A default model for new chats.** Settings › New chats has the model they start on, with its
  effort and options, in any harness. A project can have its own. The harness keeps them, so they
  count on every device and for chats a schedule starts; one on iii also for those of agents and the
  terminal. Without a default a new chat starts on the model used last, as before. Shows on a
  harness with `harness::new-chat-model`.
- **A chat that only reads says so.** An investigation of Sentinel's is held to the functions it
  was opened with, whatever is typed in it. The line above its composer says "This chat only reads.
  Open a new chat to change things." (session metadata `held_to_reads`, the
  chat's own id, so a fork doesn't say it).
- **Which look of a part is drawn is one entry in `configuration`,** so every device follows. The
  first is `console-model-picker`: `ade:NAME` for one of the console's own looks, `null` while
  none was chosen.
- **An ACP agent's mode and its other options in the composer.** For a harness that serves
  acp-client's options functions, a pill after the memory picker names the mode the agent is in
  ("Auto review · Plan") and opens a menu of its modes with the agent's own descriptions, its
  other lists and its switches. The choice belongs to the chat; picking the mode it is already in
  counts as a pick. A line says what happens to permission requests ("acp-client allows every
  request in this chat. Pick a mode to be asked." or "This chat shows you each request."), and
  while a turn runs that a change takes effect with the next message. "Use the settings' default"
  shows once the chat has a choice of its own. A value the agent no longer offers reads as such.
  On a phone the same content is the Mode page of the chat settings sheet. The pill folds to its
  icon in a narrow composer and stays usable while a turn runs.
- **Drag a chat from the chat list into a message.** Dropped anywhere on another chat, it becomes the
  same `@session` chip the `@` menu makes, where the caret is. Pinned chats and a project's chats
  are still rearranged by dragging them within the list.
- **Skip permission prompts in Claude Code** (project `claude-code-skip-permissions`, contract §5).
  Settings › Chat has a "Skip permission prompts" switch under "Claude Code accounts", and the
  Claude Code provider's own screen (Providers › Claude Code) has the same switch after
  its accounts, shown even without tmux: on, the Chat's Claude Code conversations run with
  `--dangerously-skip-permissions` (`harness::chat-settings` `claude_code.skip_permissions`).
  Turning it on asks first ("Skip permission prompts?", Cancel or Skip prompts); turning it off
  applies at once; it follows `harness::chat-settings::on-changed`, so another device's change
  shows live. A refused change puts back that one key (not the other settings) and says why until
  the value moves on; with quick toggles only the latest change's answer counts. The project dialog
  (new and edit) gains "Permission prompts" beside the Claude Code account: Default (Ask) or Default
  (Skip), naming the global value, Skip or Ask, saved as `skip_permissions: {mode}` with
  `harness::projects::create|update`; choosing Skip asks with the same confirmation scoped to the
  project. A project stored before the field reads as Default; one whose stored mode can't be read
  reads as Ask (fail closed, D10). Both show only where the
  harness reports `claude_code` in its chat settings and the engine has the `claude-code` harness
  (D8). A project's `bad_setting` lands where its `field` points: `skip_permissions` under
  Permission prompts, `autocompact` under Auto-compact, anything else under the form. The switch is
  in settings search.
- **The effort one step up or down with a key.** `Ctrl+Shift+.` goes one level up and
  `Ctrl+Shift+,` one down, with Control on a Mac too. `⌘⇧/` still goes round in one direction.
- **A switch for ACP version 2 with Codex** in the acp-client settings form (`protocol_v2`, on by
  default): off makes the built-in Codex speak version 1, as every other agent does.
- **A new message box to try: Settings › Chat › "Rich text composer".** It shows headings, lists,
  bold and code as you write, instead of their Markdown. It's off by default and set per browser. Both
  boxes keep the same draft, so an unsent message and its files stay when you switch. If it can't be
  loaded, the usual one takes over and says so. A build starts everybody on it with
  `VITE_ADE_COMPOSER=rich`; a choice made in Settings wins.
- **The background tray is back, fed by the conversation's harness** (tech-specs/2026-12-chat-harnesses
  H26). Workers #2216 removed it with acp-client's `acp-client::background::*`, its only source. The
  tray above the composer, the chip on a call that started a shell, the live card under a Monitor
  call and the item view (output, events, Stop, "Show in transcript") return unchanged in looks and
  words; they now read `<harness>::background::{list, read, stop, on-changed}`, the same wire
  acp-client 0.1.9 had, with the ids built from the conversation's harness (`claude-code::background::*`
  for Claude Code). The tray turns on only when the harness's `harness::harnesses::list` row declares
  `capabilities.background: true` and the engine's catalogue (read with `include_internal`) has all
  four functions; `on-changed` is observed filtered on the session (`input.transcript_session_id` in
  a sub-agent's transcript), as before. Any other harness, an older engine, a draft or a side chat
  shows nothing. Claude Code's ACP continuation, also removed by #2216, stays removed.

### Fixed

- **The engine's address is shown without its credentials, query and fragment** in the ADE's own log
  lines, in `ade::status` and in `/runtime`, which the engine indicator shows. The ADE still connects
  with the whole address. An address that can't be read, or has an `@` after its host, is shown as
  "unparseable url". The ADE's log no longer has the SDK's "iii connected" line, the debug lines of
  its telemetry connection or the trace lines of the WebSocket handshake, which repeat the address;
  the ADE's lines at the start name the engine.
- **What a page of the console observes goes to that page alone.** The functions a page registers
  for its own updates, such as the output of a terminal, a file watch or a chat, can no longer be
  observed by another worker, a script or an agent (`NOT_OBSERVABLE`). The page receives them as
  before. The ADE sees to it for every page, on this computer's engine and on a saved one. A saved
  engine needs iii 0.26 or later: an older one does not register these functions, so the page's
  updates do not arrive there.
- **The auto-mode allowlist in Settings lists only functions allowed whatever their arguments.** An
  approval rule with argument limits stays a rule: it isn't ticked there or added to new chats as
  trust, and saving the default mode or the allowlist leaves it as it was written.
- **The browser no longer translates the console.** Chrome and Edge put elements of their own where a
  page's texts were. The console then went white on the next change, for example when a turn ended.
  It now asks them not to translate it. An agent still answers in the language you write in.
- **A call that waits for your approval shows the function and the request that will run.** The card
  writes the function id under the title, also when it is collapsed, and marks the agent's description
  with "Agent says:". The function and the request are the approval gate's: where they differ from what
  the agent wrote, the card shows what the gate holds and says that long values may be cut and secrets
  masked. The end of a cut value comes from the transcript only when it stands in the same place there.
  What the agent wrote is a click away, under that name. "Show raw" has the whole request behind a
  preview, also the folder scope the harness adds and the values a worker's own card hides, long lines
  wrap, a JSON text stays as it is sent, and a preview that draws nothing gives way to the request. A
  line above the buttons says which function "approve always" allows, and in which chat.
- A call whose arguments the agent wrote beside `function` shows them. The card said the request was
  empty.
- **A tap in the phone composer's row gets its click in every browser.** The composer kept the keyboard
  open in a way that made some browsers drop the click of the same tap, on "+", the model or Send.
- "Approve always" on a sub-agent's call is stored in the sub-agent's chat, so it stops asking there.
  It was stored in the open chat. In any chat, the rule is stored once the approved call is over. If it
  can't be stored, the chat says so: the call was approved, and the function asks again.
- **An answer to an approval is for the request on the card.** The console sends which request it
  shows, so an answer that comes late, when the call was answered elsewhere or waits for something
  else by then, changes nothing. The card says so, and "approve always" then stores no rule. An open
  confirmation closes when another request takes its place.
- The approve, deny and always commands answer the row of the chat you last clicked or focused, also
  when it is in a group of calls. While that row waits for no answer, because it is a message, a
  group's header or an answered call, they are off: click or focus the waiting call first. When you
  used no row yet, they answer the only waiting call.
- "Next message" and "Previous message" reach every call of a group. They stopped at its first one.
  "Expand or collapse" and "Copy" act on the call in focus, not on the first of its group.
- **A reply no longer loads a picture from another site by itself.** `![x](https://…)` in any text the
  ADE draws as Markdown (a reply, a tool's result, a diagnosis, a Markdown file's preview, a worker's
  page) became an `<img>`, so an agent talked into writing one sent whatever the address spelled out
  to that site. The picture is now the file chip with its host beside it and, once the reply is
  written, a "Show picture" button; nothing is asked of the host before the tap, on hover neither, and
  the tap loads that picture only.
  A picture of the ADE's own origin, `data:` and `blob:` show as before. The address decides, as the
  browser reads it: `//host`, `https:/host`, `name@host` and another port are other origins. A signed
  storage link is one too.
- **A disabled switch, checkbox or radio button looks disabled.** It was dimmed only by a style that never
  applied to it, so it looked like one that can be used.
- **A Mermaid diagram no longer loads anything from another site.** A node's `img`, an actor's `icon`
  and `url()` in a style or in `themeCSS` were fetched while the diagram was drawn, though the
  finished one never shows them. Mermaid now draws in a document of its own, whose policy lets only
  its script and `data:` through; a diagram with a remote `img` shows its source instead.
- The ADE's pages tell the browser not to look up the hosts of their links at rest
  (`X-DNS-Prefetch-Control: off`); Firefox still does on hover.
- **The times of a Traces tab no longer show through the tab in front of it.**
- One Mermaid diagram with a theme colour Mermaid can't read no longer makes every later diagram show
  its source until a reload.
- **A model that has only an id shows its version with a dot.** `claude-sonnet-5-6` from a provider
  that gives no name read "Sonnet 5 6"; it is "Sonnet 5.6" now. A date or a size in an id stays as
  it was.
- The sign-in window of an ACP agent says that the agent's own command can close by itself once the
  agent is signed in, and to quit the command if it stays open after that. With acp-client's change that stops
  such a command, a person no longer has to quit one that stays open, as pi's terminal does after
  `/login`; an older acp-client, or a command whose screen does not change, still needs it.
- **A chat picked in the palette opens in the workspace the palette switches to**, and so does "New
  chat". A chat page there went back to the chat it had shown last. "New chat" also stays while a
  chat picked before is still being read.
- A message with only a picture or a file is sent without an empty text block, which made
  Anthropic refuse every later turn of the conversation.
- **A folder dropped on a chat says that it can't be attached.** It became a chip like a file's, but
  its content couldn't be read. Files dropped with it are attached as before.
- The context pane names a sub-agent once when its title is its display name.
- **A draft that is only a file stays when you press ↑ or Edit a queued message.** Without words
  it counted as empty, and the queued message took its place.
- In a conversation opened again, the row of an ACP agent's tool call or sub-agent has its name
  while its result is not fetched yet. It showed the function id and the raw arguments until it was
  opened. A row whose arguments are not fetched either still shows the function id.
- **A message you just sent keeps its bubble.** It could lose its background until a reload if its
  movement was cut off right at the start.
- A sub-agent renamed after it started, by itself or by you, shows its new title in the chips
  above the composer, on its card and on its task. They kept the name it was spawned with.
- **No empty space above a reply that was fed no memory.** The memory worker notes the bank also when
  it recalled nothing, and the reply got a header line with nothing in it.
- **The setup wizard no longer blames the key when listing the provider's models fails.** A provider
  rejects a key by answering with no models; when its `refresh_models` fails instead
  (`provider/upstream_unavailable`), the Connect a model step said "returned no models for this key"
  all the same, and sent the person to paste a key that was fine. With no HTTP answer
  (`models fetch failed: …`: no network, a proxy, TLS) it now says "Could not reach <provider> to list
  its models: <the provider's error>" and to check the machine's connection; when the API answered with
  an error (`models fetch http 429 …`), "<provider> did not list its models: <the error>" and to try
  again in a moment.
- **The clean-up of answered side chats no longer lists every chat.** On opening and after each
  break in the connection it read all sessions, a page at a time, to find the few it looks after.
  It asks for those alone.
- Chat waits for the Harness worker to connect after installation and clears a
  previous installation error when the worker connects from outside the console.
- **The ADE answers a host name only when it is listed.** Every route now refuses a request whose
  `Host` is not an IP address, `localhost`, a name under `localhost`, or the host of an origin in
  the new `allowed_origins` setting (seed file or stored `console.allowed_origins`, which applies
  without a restart). The engine sockets also admit a browser upgrade only from an `http` page of the ADE on
  such an address, or from a listed origin. Before, a page that re-pointed its own name at this
  machine (DNS rebinding) was same-origin with the ADE and could drive the engine through `/probe`
  and the sockets, and the sockets did not compare the scheme. The dev server's `/ws` proxy now
  drops the page's `Origin`, as the binary's proxy does. **Upgrade note:** an ADE opened under a
  host name (a reverse proxy, a MagicDNS or `.local` name, an `/etc/hosts` alias) answers `403`
  until that page's origin, such as `https://console.example`, is in `allowed_origins`. That
  includes a `tailscale::share` link: list its `https://<node>.ts.net` origin.
- **Search finds a chat however old it is.** The palette asked session-manager, which reads every
  conversation, and then dropped each answer that was not among the 200 sessions the sidebar had
  loaded: "No results" for a chat that is there. An older chat now shows with its matched line and
  opens like any other, among the best 100 matches (30 before). Conversations archived with
  `session::archive` and side chats stay out, as before. A search also no longer starts over with
  every token another chat streams.
- **A global account switch that waits names the Chat conversations it waits for.** tmux 0.4.0
  also waits for Claude Code background sessions at work on the new account's folder (the Chat's
  conversations pinned to it), which the banner over the account cards and the limit card counted
  as nothing ("when the windows pinned to it finish their turn"). It now reads
  `waiting_for_sessions` and `sessions_error` from `tmux::accounts::global`'s answer and
  `pending_global`: one conversation is named in the line ("when "Fix the login"
  (/home/dev/acme-web) finishes its turn", "gets your answer and finishes its turn" while it waits
  on a permission), more are counted with a line each (`"Fix the login" · /home/dev/acme-web ·
  working`), and a listing that failed says "Claude Code couldn't tell whether its conversations
  on Work are busy." with tmux's reason beneath it, small (and as the line's tooltip), never as
  the sentence. A switch that waits for nothing it can name says "Switching to Work shortly."
- **Chat lines written almost together no longer swap places.** Two entries stored a few milliseconds
  apart (an agent's notice and the empty-turn line, a burst of imported messages) could show in the
  wrong order until a reload, because the chat listed them as their events arrived. It now follows
  the stored order.
- **A file you take out of a draft and bring back with an undo arrives.** Taking it out had deleted
  its stored copy, and the message then pointed at a file that was gone. It is stored again now.
- **A direct call's card shows its description again.** An `agent_call` model sometimes calls
  the target by its own name with the wrapper's arguments (`coder::read-file` with
  `{description, payload}`); transcripts written before the harness recorded such a call as
  `agent_call` keep it that way, and its card named the function with `{description, payload}`
  under ARGUMENTS. The card now shows the description in its header and the payload as the
  input. Arguments count as that envelope only when their keys are some of `description`,
  `payload` and `namespace`, `payload` among them, and the payload is an object or strict JSON
  text holding one object and nothing else, with no `_partial`, `_raw` or `_invalid` mark, which
  is what the harness dispatched; a call the harness refused (any other payload), the harness's
  own tools (`harness::todo`, `harness::set-description`), `submit_result` and a function's own
  arguments are left alone. The transcript does not say which exposure a turn ran in, so in
  native exposure a function whose own arguments are exactly `{payload}` or `{description,
  payload}` with an object payload shows that way too; the ADE sends `agent_call` itself.
- **An attached file stays one block in the message.** A file whose text holds the console's own
  `attached-file` tag, iii's source code for example, reaches the agent whole. The tag is written with a
  backslash there (`<\/attached-file>`), and a `<` in a file's name no longer reads as a tag. The chip
  and the stored original are as before.
