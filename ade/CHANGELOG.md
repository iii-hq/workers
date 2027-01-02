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
- **Schedules have a tick of their own in the chat list.** The chats your saved schedules run in
  are still listed with yours; to hide them, untick Schedules under Type in the list's view options.
  Automation no longer counts them in.
- **An agent settles where a worker's new page opens before it writes one.** The iii app doesn't show
  an ADE page and the ADE doesn't draw a native screen, and the skills said neither. When the person
  didn't say, the agent looks at where the conversation comes from: in the iii app it makes the native
  screen, and in the ADE it lets the person choose.
- Switching a conversation to a model the router no longer lists is refused while
  `context-manager` only remembers its limits, as it is for one it knows nothing about.
- **Update `ide` together with the ADE.** The chat's side panel asks the `ide` worker which repository
  on GitHub a folder belongs to (`shell::scm::repository`) and no longer reads the remote's address
  itself. Beside an `ide` up to 0.13.24 it shows no repository and no pull requests for the folder.
- Enter that finishes a word in an input method (Japanese, Chinese, Korean) no longer runs the
  palette's first result.
- A double click on inline code in a reply marks all of it, a command or a branch, not one word of it.
- **A chat's row shows its pull requests and issues.** A badge for the pull requests and one for the
  issues, with the number of the one that is linked or how many there are, in the colour of their
  state. One opens its page; several open their list. Resting on the row names the pull requests,
  and Customize in Settings moves or hides both badges. One-line rows show the issues only. An
  engine that keeps no links shows none.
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
  discarded from the menu too. On touch, unpin from the menu. Pinning or unpinning with
  the keyboard moves focus to Undo.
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
- **An open private form stays marked in the chat list**, even after another turn ends.
  A sub-agent’s or side chat’s form marks the main chat too. The row says "Private form"
  without showing what it asks for.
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
- **A chat's row says how the checks stand.** Behind the badge of its pull requests stands a dot and,
  where there is room, a count: `9/22` while nine of 22 run, `2/22` when two failed. The lists behind
  the badges, the Context panel and links in a reply show it too, for every service whose worker says
  it, not only GitHub. The list asks nobody by itself: it shows what was read last and says so when
  you rest on it, and a grey dot means that checks ran then and nobody has looked since.
- **Archive in the chat list archives the chat, on every device.** It only filed the chat in that
  browser. Archive, Unarchive and Undo now go through `session::archive` and `session::unarchive`, and
  the Archived section shows what any device archived, the last one first. A chat that works, or whose
  sub-agent does, can't be archived; one that waits for you asks first, and the folded section says
  when a chat in it waits. Writing in an archived chat brings it back. What a browser had filed by
  itself stays there: a line in the section counts it and offers to archive it everywhere. Archived
  projects are still per browser. A session-manager without the two functions: as before.
- **A Working section, if you want one.** "Working section" in the list's view options moves the chats
  at work into a folded section below the others, the one you wrote to last on top. A chat comes back
  two seconds after its turn, so the list stays still between two turns, and at once when it needs you
  or failed. Pinned and snoozed chats stay where they are, and a chat that only waits for an observer
  is not at work. Off at first; needs a harness with the Needs-you index.
- **Snooze a chat.** The clock on its row, its menu or the command palette puts it aside for an hour,
  until this evening, tomorrow, next week, a time of your own, or until you wake it. It stands under
  "Snoozed" at the end of the list, folded, the first to wake on top, and comes back to its place by
  itself, on every device. It comes back early when it needs you: an approval, a new question or a
  failure. A turn that merely ends leaves it asleep, and a question that was open before stays put
  off. Undo gives an earlier time back, unless the chat needs you by then or was changed elsewhere;
  with the list out of sight it is above the message. Snoozing the open chat goes on to the next one;
  a sleeping chat you open says how long is left, with "Wake now", and does not ring when its turn
  ends. "Woke" stays on a row until you open the chat. Needs a session-manager with `session::snooze`
  and a harness that wakes a snoozed chat when it needs you; with older ones nothing changes.
- **A chat at its usage limit says when it carries on.** Where it goes on by itself once the limit is
  back, its row says "Waits until 23:00" in grey instead of "Limited", and resting on the row says it in
  full. It counts as a chat at work for the Working section, and a snooze holds, since nobody is needed.
  Until the time is known it says "Waiting". A sleeping chat that stops at its limit does not ring.
  Needs a harness with
  `harness::usage-limits::list`; with an older one the row says "Limited", or "Failed", as before.
- **A chat that is tried again because its provider was away doesn't look failed in the list.** Its row
  says "Waits until 12:15" in grey, and resting on it "No answer came through. Tries again at 12:15".
  It doesn't turn to "Failed" between two tries, a sleeping chat doesn't ring for them, and once the
  last one is over the row says "Failed" also if you had opened the chat before. Where a new sign-in is
  needed it says so at once, since that is yours to do. Needs a harness whose `harness::usage-limits::list` answers `provider_waits`.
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
- **A mentioned chat shows its title as it is now.** Rename a chat and every `@session` pill and
  its preview card say the new name at once, in every open tab; delete it and the pill stops being
  a link. Before, a pill kept the title it had read until it was drawn again. A title that is
  cleared goes away too, also in the chat list, where the old one stayed until a reload.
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
- **A chat says who started it, when no person did.** Where it begins: "Started by the schedule
  “Morning check”", from the `started_by` the harness records for a worker's send. A saved
  schedule's own chat is listed with the person's chats; other automation keeps to its filter.
- **A project has an icon of its own**: the favicon or app icon in its repository, else one or two
  letters from its name, in its colour. It takes the coloured folder's place in the sidebar and
  its rows, the chat header, "Move to project", Settings and the dialogs that list projects. **Edit project** has
  an Icon row to choose another: a symbol or letters in the project's colour, an emoji, a picture,
  or "Only the colour" for the folder; "Automatic" takes the choice away. A picked file (PNG, JPEG,
  WebP or SVG) is scaled to at most 128 by 128 pixels in the browser. The row shows only with a
  harness that takes icons, and the repository's icon needs an `ide` with `shell::workspace::icon`.
- **Regenerate title.** In a chat's menu in the list, and in Conversation details: a small model
  reads the whole chat and writes its name again. It keeps the name when that still fits, and says
  so. While a name is being written, the first one of a new chat included, a light runs over it in
  every open window. Needs a harness with `harness::regenerate-title`.
- **Search says why it found a chat by its pull request or branch.** With no message to show, the
  palette names it under the title: `acme/shop#12` or `feat/login-fix`. Needs the session-manager
  that finds chats by them.
- **Menu opacity in Settings, Appearance.** Menus and popovers can let the page shine through, from solid,
  which stays the default, down to 40 %. The settings say from where on quiet text can be hard to read.
  Dialogs, approvals, the composer and a menu that takes a key stay solid; so do all with more contrast, or when the device asks
  for less transparency.
- **Themes.** Settings, Appearance has one theme for light and one for dark: iii's own look, which
  stays the default, or Grove, Ocean, Ember and Iris. Worker pages follow without a new version. The
  console opens in the theme's colours at once. A theme is colours only, and each one is checked as
  it is painted: text, buttons and status colours stay readable, also for people who can't tell red
  from green.
- **A theme editor.** Make a theme starts from the one you use: two colours are enough, the others can
  be set, too. The page shows it while you work, with undo, and is as before if you leave without saving.
  Pointing at a theme shows it, too.
- **Your own themes from a file.** Settings, Appearance, Your themes takes theme files from iii, VS
  Code and T3 Code, and exports them. Only colours are read; own CSS is left out and no address in a
  file is opened. A broken or too big file says so and changes nothing. The ADE worker keeps them in its
  data directory, so every browser that uses this server has them; which one is used stays up to each.
- **Ask an agent for a look.** "Make iii look like a forest": the agent makes a theme and it shows in
  the browsers that have that chat open, with Undo and Keep. Undo is back at what you had, also after
  several changes and a reload. An agent sets colours and nothing else, through the same checks as a theme
  from a file, never changes a theme of yours, and at most four times a minute
  (`ade::themes::list`, `ade::themes::set`).
- **Code follows the theme.** The code editor, code in the chat and the Traces page lie on the chosen
  theme's page, in the theme's own code colours where it brings some and in iii's otherwise, made
  readable there.
- **Contrast, chat width and panel animation in Settings, Appearance.** Contrast follows the device
  (more where it asks for more) or is softer, standard or more; the chat's column is comfortable,
  wide or full; panels take 0 to 400 ms to open. Each counts for this device, like the theme, and
  has a reset. Nothing changes until something is chosen.
- **A background picture for the chat, in Settings, Appearance.** A JPEG, PNG or WebP file of your own, kept
  in this browser and nowhere else, without the place and camera a photo carries. The page's colour
  lies over it, as thick as the picture's own colours need for text to be readable, and contrast is
  More while it is there. Approvals and opened calls lie on a solid card.
- **A chat in Claude Code, Codex or another agent takes the name its agent gives it.** The first
  words stay as its title only until then (`title_by: "client"`).
- **A draft you wrote in another browser is there when you open its chat,** come back to the window,
  or type after a pause. Until now the composer stayed as it was when the page was loaded, and the
  next key saved that over the newer text.
- **A chat that only reads says so.** An investigation of Sentinel's is held to the functions it
  was opened with, whatever is typed in it. The line above its composer says "This chat only reads.
  Open a new chat to change things." (session metadata `held_to_reads`, the
  chat's own id, so a fork doesn't say it).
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
- **Undo in the chat list.** Pinning, unpinning and archiving a chat or a project can be taken back
  for five seconds, with Undo at the end of the list or Cmd+Z (Ctrl+Z).
- **Arrange the chat rows yourself.** Settings › Appearance › Chat rows › Customize puts each item, such
  as the project, the time or the harness, on the line you want, or hides it, with sample chats that
  show the result. Kept per browser; "Compact" rows stay on one line.
- **Ask an agent to arrange the chat rows.** "Show the pull request at the top of each chat": the rows
  change in the browsers that have that chat open, with Undo and Keep, also in Settings, Appearance.
  Undo is back at what you had, also after several changes, a reload and changes of your own on top.
  Nobody can move or hide a chat's status: it always stands at the end of the top line
  (`ade::chat-rows::arrange`).
- **A switch for ACP version 2 with Codex** in the acp-client settings form (`protocol_v2`, on by
  default): off makes the built-in Codex speak version 1, as every other agent does.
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
- **Light and dark change in one frame.** Buttons, fields, chosen rows and an open menu kept the old
  colours and faded for a moment on a page that had changed already. The same for the contrast, and
  when the device changes by itself.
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
- **No "1 more" that hides a single chat.** Under a project a fourth chat stood behind a line as tall as
  itself. It shows now; from the fifth on it is "2 more".
- The context pane names a sub-agent once when its title is its display name.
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
