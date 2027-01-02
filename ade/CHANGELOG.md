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
- **A chat whose folder is gone stays where it is.** Opening it, or sending in it, used to move it to
  the default folder, and the next message then worked there. Now nothing is sent, the text stays in
  the composer, and a notice above it offers "Check again", "Choose folder" and "Go on without a
  project". A folder that is back is noticed at the next message. A new chat still starts in the
  default folder when the one it was given is gone, and now says so. Messages that were already
  queued are the harness's and still run.
- **Update `ide` together with the ADE.** The chat's side panel asks the `ide` worker which repository
  on GitHub a folder belongs to (`shell::scm::repository`) and no longer reads the remote's address
  itself. Beside an `ide` up to 0.13.24 it shows no repository and no pull requests for the folder.
- Enter that finishes a word in an input method (Japanese, Chinese, Korean) no longer runs the
  palette's first result.
- A double click on inline code in a reply marks all of it, a command or a branch, not one word of it.
- **A new chat asks what to build in the project.** "What should we build in shop?" replaces the
  logo, the headline and the line under it. The project's name opens the project picker, on a phone
  too, and "or start without a project" stands under it. The composer starts a little over the
  middle and keeps its place whatever appears under it.
- **Chat rows show the project, the harness and more.** A chat's row is a card with its project and
  status above the title and the harness that runs it beside it. After a handoff the earlier ones
  stand greyed out behind it, from a session-manager that remembers them (`earlier_harnesses` of the
  session); from an older one only the present harness shows. A bottom line opens when there is
  something for it, such as sub-agents at work.
  A chat without a project, or under its project's header, names its harness there instead, and its
  model where iii runs every chat. So the status always stands over the title, which has a line of its
  own.
  Resting the pointer on a row shows the whole title, the folder, the model, the agent and what the
  chat does. Files dropped on a row go to that chat's composer, a right-click opens its menu, and
  pin and archive are one click away while the pointer is on it. "Failed" goes once the chat was
  opened, as "Done" does. A row of one line has archive and the menu, which pins, unpins and discards
  a draft there, so that a click on its middle always opens the chat; on touch a card's draft is
  discarded from the menu too.
  Under a project's header the project is not repeated; sub-agents keep one line. "Rows" in the
  list's view options goes back to one line per chat ("Compact"): the status stands beside
  the title there, sign and word, as it does for an archived chat. A sub-agent's row has the sign alone. The words replace the dot glyph.
- **A chat's row says in words what the chat does.** Where its age stood: "Working 3m",
  "Waiting 1m", "Approval", "Input", "Limited", "Failed", or "Done" for a reply not read yet; at rest
  the age stays. "Limited" is a used-up usage limit (`status_failure` of the session, from a
  session-manager and harness that write it; "Failed" from older ones). Resting on the row says when
  it resets, and the sub-agents above the composer and in the details say "limited" too. Approvals
  and questions come from the harness's Needs-you index
  (`harness::needs-you::list`), one read for the whole list. Colour is for status only, so a chat
  that merely waits on an observer or a sub-agent is grey, not amber, and compacting is blue like
  other work. The minutes count from a start the page heard: after a reload a running chat says
  "Working" until its next turn.
- **The model's name stays readable in a narrow composer.** In the message box itself the harness
  is only its logo (its name is in the tooltip), and the decision model and memory are icons. The
  agent and the effort fold earlier than before, one after the other, and the permissions give up
  everything but their word.
- **Folder and branch leave the composer once a chat has started.** The row above the message box is
  there while you choose them, and goes with your first message. It comes back when that message
  was refused, and when the folder can't be reached. A chat keeps the folder it was
  started in; one that was started without gets a folder once, in the Context pane. The pane says
  which it is, under Project, and has the branch; "Change branch" in the palette leads there.
- **The permissions are in sight on a phone too.** They stood only inside the "+" sheet. An icon
  beside the "+" now shows the mode, and a tap opens the choice. Each mode has an icon of its own:
  a shield for Manual, one with a check for Auto, a crossed-out one for Full.
- **A long reply costs less while it is written.** Blocks that are finished keep what was drawn; only
  the last one is read again as text arrives.
- **An unsent draft keeps its files where they stand.** After a reload, in another chat and back, and
  when you go on writing here what you began in the iii app. Before, they moved to the front, and
  so did those of a queued message when you opened it to edit it.
- **One set of logos.** A harness, the service behind it and its models show the same logo in the
  same colours in the composer, the chat, the sidebar, the pickers, Settings and setup. Codex was a
  blue cloud in one place and OpenAI's mark in another. The logos are T3 Code's, and the ACP
  registry's for other agents; they ship with the console, which never loads one from the internet.
  In the sidebar an agent the console doesn't know shows the logo it brings instead of a letter.
  In a reply's header the model's logo now stands beside the model's name. The console serves
  their notices at `/NOTICE.txt`.
- **The chat list starts with one row:** Search, the view options and New chat. The first chat
  stands right below it, where three rows and a heading were. "New project" (or "Add folder") and
  "Import chats" are the last rows of the view options.
- **An ACP agent's requests follow the permission mode in the composer.** With an acp-client
  that follows it, Manual, Auto and Full count for the requests Codex and the other ACP agents send. Codex in its
  default mode, Auto review, sends none. Where
  something else decides, acp-client's settings or a mode picked in the agent's list, the composer
  shows that ("Allows all", "Allows edits" or "Shows requests") in place of a permission mode that
  would not count. The acp-client form has the choice "Follow the chat's
  permission mode", its default. In a narrow composer the permission mode keeps its word; it folded
  to a shield before. An older acp-client with no `auto_allow` set still allows every
  request, though the form then shows the new default: update acp-client with the ADE.
- **Settings › Chat › Auto-compact: where Claude Code chats compact** while no size
  applies to all: at 400k, Claude Code's own size on models with a 1M window, or only
  at the model's limit. A size for all chats, a project or one chat now holds for
  Claude Code chats too.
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
- **A new chat has one quiet row under its message box,** on a phone too: the machine when there are
  several, the branch, and the permissions. The row above the box is gone there, since the headline
  names the project, or it is in the row while there is no project yet. With the first message the
  row goes, and the permissions are where they were: in the box.
  "Change folder" in the palette opens the headline's picker.
- **"Current checkout" or "New worktree" for one new chat.** The row under a new chat's box says which
  of the two it gets, and changes it for this chat alone, whatever the settings say. Shown where the
  harness has `worktrees` in its chat settings and the IDE worker has `shell::worktree::create`.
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
- **"Needs you" in the chat list,** in indigo and with T3 Code's icon, for a chat that waits for
  something only you can do ("Wake the Mac"). It stands apart from "Working" and "Waiting", and an
  approval or a question comes first. A sub-agent's shows on its main chat too. Needs a harness with
  `harness::waiting::needs-person`.
- **Chats have no description any more.** Conversation details no longer edits one, its recent ones
  or "Let the agent keep it up to date", and the command palette shows and searches a chat's name
  only. Names work as before, and a chat that has a description keeps it in the store, unread.
  "Session descriptions" stays in Settings only on a harness that still writes them, to turn that
  off.
- **Chat names come from the harness.** The console no longer asks the chat's own model for a
  heading. It shows the first words, marked as provisional (`title_by: "client"`), until the
  harness names the chat with a small model. With an older harness a new chat is named after its
  first turn.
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
- **Regenerate title.** In a chat's menu in the list, and in Conversation details: a small model
  reads the whole chat and writes its name again. It keeps the name when that still fits, and says
  so. While a name is being written, the first one of a new chat included, a light runs over it in
  every open window. Needs a harness with `harness::regenerate-title`.
- **Search says why it found a chat by its pull request or branch.** With no message to show, the
  palette names it under the title: `acme/shop#12` or `feat/login-fix`. Needs the session-manager
  that finds chats by them.
- **A Claude Code session that starts in a terminal can go on in the chat.** Above the usage at the
  end of the chat list, the ADE says that Claude Code is open in a terminal, with what the session is
  about, and asks once: **Continue here** opens it as a chat, **Not now** leaves it. With the list
  hidden, a marked button under New chat has the same question. The notice's menu stops the
  question, and Settings › Chat › New Claude Code sessions brings it back. Needs a
  `provider-claude-code` with `claude-code::terminals::list`.
- **A Claude Code history continues in Claude Code.** Import conversations offers **Continue in
  Claude Code**, on by default, when `provider-claude-code` can take a session over. The chat opens
  with the history, reasoning and sub-agents included (not its pictures, nor what `/rewind` took
  back), and works as one that began in the console. A session still open in a terminal shows in the
  chat as it goes; type `/bg` there to go on with that same session from the chat. Turn the box off
  to import a copy, as before.
- **A new chat suggests how iii can help,** from what you really do: a chat that stopped at a usage
  limit and can go on, or a schedule for what you asked by hand on three different days. One
  suggestion at most, last. The words you repeat are kept in this browser only.
- **⌘K finds projects.** Type a project's name or folder; Enter starts a chat in it, in the folder
  used last there. The filter "Projects" shows them alone.
- **A new chat in the project of the open one, or without a project, with one key.** ⌃⌘G (Alt+Shift+G
  on Windows and Linux) or Shift+click on New chat starts one beside the chat that is open, without
  asking; with none open, New chat asks as before. ⌃⇧N (Alt+Shift+N) starts one without a project;
  "or start without a project" in a new chat shows that key.
  Both are in the command palette too.
- **A new chat says which pull requests wait for you.** With the `github` worker: one whose checks
  failed, one with changes asked for, a question to you, a review asked of you. One row for each
  reason, only of the chosen project, and of the one it was forked from once the `ide` worker names
  that too (`remotes` of `shell::scm::repository`). It opens the chat it is linked to, else its page.
- **A new chat says what waits for you.** Under the message box: chats that need an approval or an
  answer, runs and chats that failed, and answers not read yet; then where you left off, the
  project's changed files and chats written but not sent. Four rows at most, each opens with one
  click and can be put away, on every device. "See what iii can do" stays for somebody new.
- **A chat in Claude Code, Codex or another agent takes the name its agent gives it.** The first
  words stay as its title only until then (`title_by: "client"`).
- **"Add project" always shows every source.** GitHub and GitLab are listed without their worker
  too, and before anybody has signed in: `owner/name` (on GitLab also `group/subgroup/name`) is then
  cloned from github.com or gitlab.com with the computer's own Git sign-in. "Connect" opens the
  service's setup, or "Add worker" on the Workers page when the registry has a worker that isn't
  here. What an older harness or IDE worker can't do is shown, disabled, with what it needs. Another
  part of the console can open the page at one source:
  `requestPaletteOpen({ page: 'add-project', source: 'github' })`.
- **"Add project" is a page of the command palette.** It makes a project from a name, a folder on
  the engine's computer, a Git address, or a repository of yours at a connected service. The
  sidebar, ⌘O, the palette, a new chat's list of projects, Settings and the page without projects
  all lead there. The form "New project" is gone; "Edit project" still sets the colour, more
  folders and accounts. While a repository is being cloned, a banner above its chat's composer
  shows the progress, also after a reload. What you write there stays, and you can send it once the
  clone is done. "Cancel" stops it; after that, or when it failed, "Retry" clones again and "Remove
  project" takes the project out of the list. "Local folder" works with every harness that has
  projects. Nothing asks where a clone or a new project goes: that is Settings › Chat › "Folder for
  projects", empty for the home folder, and when the name is taken the next free number follows. The
  other rows need newer workers: a new project `harness::projects::create-new` and
  the `ide` worker's `shell::repository::create`, cloning `harness::projects::clone` and the `ide`
  worker's `shell::repository::clone`.
- **A new chat asks which project it is for.** With several projects, New chat opens a list with the
  one used last on top: Enter takes it and the cursor is in the composer. Letters search projects,
  folders and their paths, Escape takes the marked one, and what is pasted goes into the message.
  A new chat you already gave a project keeps it: that one is marked, and Escape changes nothing.
  "No project" is always in the list and no longer decides the chats after it. With one project or
  none nothing is asked, nor from the "+" on a project. Without a project the page offers "Add
  project" and "Start without one". Settings › Workspace › "Ask which project" turns it off for
  every browser. New chat in the command palette now opens what the New chat button does. The quick
  dialog keeps what you wrote when New chat is pressed again or the list of models changes.
  The list is a page of the command palette, "New chat in…": Backspace on the empty field, or the
  arrow, goes back to the whole palette. The first nine places have a number (Ctrl+1 to 9 on a Mac,
  Alt+1 to 9 elsewhere). "Add project" is its last row and leads back to the list.
- **A draft you wrote in another browser is there when you open its chat,** come back to the window,
  or type after a pause. Until now the composer stayed as it was when the page was loaded, and the
  next key saved that over the newer text.
- **A chat that only reads says so.** An investigation of Sentinel's is held to the functions it
  was opened with, whatever is typed in it. The line above its composer says "This chat only reads.
  Open a new chat to change things." (session metadata `held_to_reads`, the
  chat's own id, so a fork doesn't say it).
- **Start in background.** Cmd+Enter (Ctrl+Enter elsewhere) in a new chat sends the message and opens
  the next new chat at once, with the same project, model and agent. Cmd+Alt+Enter does it
  too, also where Cmd+Enter is the send key and in a chat that has started. On a phone it stands in
  the composer's menu. The chat is in the sidebar from the first moment, and a line says when it has
  started, with Open. One that could not start says why and keeps the message and its files as its
  draft.
- **Send and go to the next chat.** Cmd+Enter (Ctrl+Enter elsewhere) in a chat that has started sends
  the message and opens the chat below it in the list; after the last one a new chat opens. With
  Cmd+Enter as the send key it is Cmd+Shift+Enter. Until now Cmd+Enter only sent. It still only
  sends, and stays, while the chat works, has queued messages or sub-agents at work, or waits on an
  observer, and with a message you began during a turn.
- **A reload no longer loses a new chat's first message.** While the chat was starting, its files
  uploaded or the harness had not answered yet, the message was only on the page. It is now kept
  with its files, and is back in the composer after the reload unless the harness has it already.
- **New chat in this folder.** The menu of the folder row in a chat's side panel opens a new, unsent
  chat that works in the same folder, also when that is a worktree. It gets no worktree of its own.
- **A new chat shows how its worktree is set up.** While the worktree is made, a card under the
  message shows each step with its time: fetching the base branch and checking out the files, with
  git's own percent. "Work locally" goes on in the project's own folder, and Cancel stops it, takes
  back what was made and returns the message to the composer; Stop does the same. When it fails, the
  card says why and offers another try; the message stays where it is until you choose. After a
  reload in the middle the card is there again in the chat you have open, and the message goes out
  once the worktree is ready; another chat goes on when you open it while its worktree is still
  being made. Otherwise, and over plain `http` from another device, the message waits in the
  composer, and sending it uses the worktree that is there. Needs an IDE worker with
  `shell::worktree::setup::get`; with an older one "preparing worktree" stays.
- **A new chat can get a git worktree of its own.** Settings › Chat › "New chats in their own
  worktree" (off by default), or a project's own choice in its dialog. The first message makes the
  worktree beside the repository, on a new branch from the newest commit of the default branch, and
  the chat works there, in the same subfolder. A line in the chat names the folder and the branch,
  and says when the remote could not be reached or local commits stayed out. The message shows at
  once, with "preparing worktree"; Stop ends the wait and gives it back. If making the worktree
  fails, nothing is sent and the text goes back into the composer. A folder that can have none is
  used as it is, and the chat says why. The worktree does not become the next chat's folder, and the
  chat stays in its project. When the worktree is gone, the chat says so and waits for another
  folder. Needs a harness whose chat settings have `worktrees` and an IDE worker with
  `shell::worktree::create`.
- **A new chat's worktree is made while you write.** Two seconds after the first letter the console
  begins with it, so in most cases it is ready when you send. Pick another folder, delete the chat or
  leave it unsent for ten minutes, and it is removed again. Needs an IDE worker with
  `shell::worktree::remove`.
- **The folder picker works with the arrow keys.** They walk from the search field through the
  folders and back, and Enter takes the first match.
- **A chat you wrote but never sent stays in the list.** It leads the list in yellow, with its first
  words, and survives a reload with its text, files and settings. New chat always gives a fresh one.
  The X on its row discards it, with five seconds to undo.
- **A chat with something unsent in its composer says so in the list,** with a pen and a light
  yellow tint. The open chat isn't marked.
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
  Claude Code provider's own screen (the model picker's Claude Code page) has the same switch after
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
- **The empty composer suggests what you might write next.** After a reply it stands there in grey:
  Tab or → takes it as text, on a phone a space or a tap on the hint, Escape or typing is rid of it,
  and nothing is sent for you. On by default with a harness that has `harness::next-prompt`; Settings › Chat turns
  it off.
- **A repository on GitHub can be cloned with the account that is signed in in the `github` worker**,
  also a private one. "Use your GitHub account" on the page where the folder is chosen is on until
  somebody turns it off, and this browser remembers it. When the account can't be used, the page says
  so before there is a project. Later fetches use this computer's Git sign-in. Needs an `ide` with
  `shell::repository::clone-with-account`.
- **Undo in the chat list.** Pinning, unpinning and archiving a chat or a project can be taken back
  for five seconds, with Undo at the end of the list or Cmd+Z (Ctrl+Z).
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

- **Importing a Claude Code session that was compacted brings all of it.** The preview, the number of
  messages and a plain import had only what came after the last compaction, and a session compacted
  at its very end was refused with "No supported Claude Code messages found".
- **One broken line no longer hides a history from the import.** A Codex or Claude Code history with
  a line cut in the middle of a write was left out of the list and refused with "Invalid history at
  line N". The line is left out now, and the preview says so. The same goes for a Claude Code history
  in which a message follows one that is not in the file.
- **The import says why it leaves a history out.** The count under the list names the reasons, and
  the search finds a history by its id. Continuing in an agent whose worker cannot do it says to check
  that the worker is running and up to date, instead of "Function not found".
- **The engine's address is shown without its credentials, query and fragment** in the ADE's own log
  lines, in `ade::status` and in `/runtime`, which the engine indicator shows. The ADE still connects
  with the whole address. An address that can't be read, or has an `@` after its host, is shown as
  "unparseable url". The ADE's log no longer has the SDK's "iii connected" line, the debug lines of
  its telemetry connection or the trace lines of the WebSocket handshake, which repeat the address;
  the ADE's lines at the start name the engine.
- **A chat let go right after it was dragged stays where it was dropped.** Without a last move of the
  pointer it went back to its old place.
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
- **A double click on Send no longer stops the agent it has just started.** Stop takes Send's place
  as soon as the message is out, and got the second click. For half a second after a click on Send it
  now ignores the mouse; a key always stops.
- **A Mermaid diagram no longer loads anything from another site.** A node's `img`, an actor's `icon`
  and `url()` in a style or in `themeCSS` were fetched while the diagram was drawn, though the
  finished one never shows them. Mermaid now draws in a document of its own, whose policy lets only
  its script and `data:` through; a diagram with a remote `img` shows its source instead.
- **The message field takes the cursor when something asks for it, also on a phone.** In a chat nobody
  had written in yet it stayed out with touch. New chat itself leaves a phone's keyboard down, as
  opening a chat does.
- The ADE's pages tell the browser not to look up the hosts of their links at rest
  (`X-DNS-Prefetch-Control: off`); Firefox still does on hover.
- **The times of a Traces tab no longer show through the tab in front of it.**
- One Mermaid diagram with a theme colour Mermaid can't read no longer makes every later diagram show
  its source until a reload.
- **A chat that finishes while you are elsewhere no longer misses its mark.** With another change on
  the way at the same moment the list overlooked it, and the chat looked as if its reply had been read.
- **A sent message no longer comes back as a draft.** Sent while its draft was still being saved, or
  after a save whose answer got lost, a message stayed in the session as an unsent draft and was
  back in the composer after a reload.
- **The composer's harness picker no longer draws over the buttons beside it.** In a narrow chat
  pane the group of controls on the left shrank under its own buttons, and the harness picker
  and the model sat on top of them. That group now keeps the width of its buttons, the harness
  picker folds to its mark in a narrow row as the other pickers do, and the model's name is what
  gives way.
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
- **A message sent before the permission mode has loaded waits for it.** The composer names no mode
  until it knows it; it showed "Manual" until the mode was read, and also when it could not be. A
  message also waits for a mode you just picked, and the last one picked is the one that holds. When
  the mode can't be read or set, or the gate doesn't answer within 10 seconds, nothing is sent, the
  text goes back into the composer and the chat says why; the next message asks again. Without the
  approval gate nothing changes.
- **A folder dropped on a chat says that it can't be attached.** It became a chip like a file's, but
  its content couldn't be read. Files dropped with it are attached as before.
- **No "1 more" that hides a single chat.** Under a project a fourth chat stood behind a line as tall as
  itself. It shows now; from the fifth on it is "2 more".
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
- **A pinned chat stays in the list, however old it is.** Pinned was built from the sessions the list
  had read, so a pinned chat left it once 200 newer ones were there.
- **Your chats stay in the list beside many workflow runs.** Runs of automations took the newest 200
  places also while the Type filter hid them. The two are read apart now, and "Load more" goes on in both.
- **Search finds a chat however old it is.** The palette asked session-manager, which reads every
  conversation, and then dropped each answer that was not among the 200 sessions the sidebar had
  loaded: "No results" for a chat that is there. An older chat now shows with its matched line and
  opens like any other, among the best 100 matches (30 before). Conversations archived with
  `session::archive` and side chats stay out, as before. A search also no longer starts over with
  every token another chat streams.
- **A reload opens the chat again that was open.** The chat pane came up with an empty new chat
  instead.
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
- **A click in the chat list opens the chat you aimed at.** Sorted by activity, a row could move away
  just before the click, which then opened its neighbor. The order now waits while the pointer moves in
  the list or the keyboard walks through it.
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
