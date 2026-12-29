# Changelog

## Unreleased

### Changed

- Switching a conversation to a model the router no longer lists is refused while
  `context-manager` only remembers its limits, as it is for one it knows nothing about.
- **One set of logos.** A harness, the service behind it and its models show the same logo in the
  same colours in the composer, the chat, the sidebar, the pickers, Settings and setup. Codex was a
  blue cloud in one place and OpenAI's mark in another. The logos are T3 Code's, and the ACP
  registry's for other agents; they ship with the console, which never loads one from the internet.
  In the sidebar an agent the console doesn't know shows the logo it brings instead of a letter.
  In a reply's header the model's logo now stands beside the model's name. The console serves
  their notices at `/NOTICE.txt`.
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
  a draft there, so that a click on its middle always opens the chat.
  Under a project's header the project is not repeated; sub-agents keep one line. "Rows" in the
  list's view options goes back to one line per chat ("Compact"): the status is its sign there, and
  the word stands in what opens on hover, so that the title keeps the room. The words replace the dot glyph.
- **The Console proves it changes secrets for the person.** The `/ws` proxy adds the `secrets`
  worker's manager token to the page's `secrets::set`, `access`, `import` and `delete` calls. A
  `secrets` worker from before the token gets the calls unchanged. Update the ADE before
  `secrets`: with an older ADE, a newer `secrets` refuses to store a key from the Console.
- **Archive in the chat list archives the chat, on every device.** It only filed the chat in that
  browser. Archive, Unarchive and Undo now go through `session::archive` and `session::unarchive`, and
  the Archived section shows what any device archived, the last one first. A chat that works, or whose
  sub-agent does, can't be archived; one that waits for you asks first, and the folded section says
  when a chat in it waits. Writing in an archived chat brings it back. What a browser had filed by
  itself stays there: a line in the section counts it and offers to archive it everywhere. Archived
  projects are still per browser. A session-manager without the two functions: as before.
- Opening the console no longer installs `voice` in the background. Click the
  microphone in the composer to install it and start dictation.

### Added

- **A chat at its usage limit says so at its end, with what you can do.** "Usage limit reached. Carries
  on at 23:00" with "Don't wait" and "Try now", or "Back at 23:00" with "Carry on at 23:00" where it
  doesn't go on by itself. The card of the failure asks for nothing while the chat waits, once the
  limit is back, or after the chat has tried again. For a Claude Code account the card above the
  composer keeps to the other accounts, and the time stands in one place. "Carry on after a usage
  limit" in Settings › Chat turns waiting on or off; it is off at first. Needs a harness with
  `harness::usage-limits::list`.
- **A schedule's chat says that it waits for its provider.** Where the harness runs a message again by
  itself because no answer came through, the chat's end says so and when, with "Don't wait" and
  "Try now", and the failure's card asks for nothing. Where a new sign-in is needed it says that. Needs
  a harness with `options.carry_on`, and a message sent with it.
- **A chat in Claude Code, Codex or another agent takes the name its agent gives it.** The first
  words stay as its title only until then (`title_by: "client"`).
- **A Working section, if you want one.** "Working section" in the list's view options moves the chats
  at work into a folded section below the others, the one you wrote to last on top. A chat comes back
  two seconds after its turn, so the list stays still between two turns, and at once when it needs you
  or failed. Pinned and snoozed chats stay where they are, and a chat that only waits for an observer
  is not at work. Off at first; needs a harness with the Needs-you index.
- **A chat with something unsent in its composer says so in the list,** with a pen and a light
  yellow tint. The open chat isn't marked. The X on its row empties the composer, files too, with
  five seconds to undo.
- **A chat that only reads says so.** An investigation of Sentinel's is held to the functions it
  was opened with, whatever is typed in it. The line above its composer says "This chat only reads.
  Open a new chat to change things." (session metadata `held_to_reads`, the
  chat's own id, so a fork doesn't say it).
- **A chat at its usage limit says when it carries on.** Where it goes on by itself once the limit is
  back, its row says "Waits until 23:00" in grey instead of "Limited", and resting on the row says it in
  full. It counts as a chat at work for the Working section, and a snooze holds, since nobody is needed.
  Until the time is known it says "Waiting". A sleeping chat that stops at its limit does not ring.
  "Carry on after a usage limit" in Settings › Chat turns that on or off. Needs a harness with
  `harness::usage-limits::list`; with an older one the row says "Limited", or "Failed", as before.
- **A chat that is tried again because its provider was away doesn't look failed in the list.** Its row
  says "Waits until 12:15" in grey, and resting on it "No answer came through. Tries again at 12:15".
  It doesn't turn to "Failed" between two tries, a sleeping chat doesn't ring for them, and once the
  last one is over the row says "Failed" also if you had opened the chat before. Where a new sign-in is
  needed it says so at once, since that is yours to do. Needs a harness whose `harness::usage-limits::list` answers `provider_waits`.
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
- **Groups of chats, made by you.** "Add to group…" in a chat's menu puts it under a heading of your
  own, whatever its project; a chat is in one group at most, and neither its folder nor its account
  changes. Drag a chat onto a heading or between the chats of a group to add it, anywhere else to take
  it out; with a finger the menu does it. A group has a name, letters or an emoji, and a colour. Groups
  lead the list in the order you give them, by drag or in their menu, on every device, and don't move
  when their chats work. Folded, a heading shows what is most urgent inside. Its menu starts a new chat
  in the group, pins, snoozes or archives the chats under it, and ungroups them. One pinned chat brings
  its group under Pinned, and its heading stays in sight there while one of its chats needs you.
  Leaving, ungrouping and the last chat's leaving can be undone; a chat that another device put
  elsewhere since stays there. Two devices never write over each other: the second one sees what
  changed first, or that the group is gone. Needs a session-manager with `session::groups`.
- **Arrange the chat rows yourself.** Settings › Appearance › Chat rows › Customize puts each item, such
  as the project, the time or the harness, on the line you want, or hides it, with sample chats that
  show the result. Kept per browser; "Compact" rows stay on one line.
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
- **A chat you wrote but never sent stays in the list.** It leads the list in yellow, with its first
  words, and survives a reload with its text, files and settings. New chat always gives a fresh one.
  The X on its row discards it, with five seconds to undo.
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

- **A reply no longer loads a picture from another site by itself.** `![x](https://…)` in any text the
  ADE draws as Markdown (a reply, a tool's result, a diagnosis, a Markdown file's preview, a worker's
  page) became an `<img>`, so an agent talked into writing one sent whatever the address spelled out
  to that site. The picture is now the file chip with its host beside it and, once the reply is
  written, a "Show picture" button; nothing is asked of the host before the tap, on hover neither, and
  the tap loads that picture only.
  A picture of the ADE's own origin, `data:` and `blob:` show as before. The address decides, as the
  browser reads it: `//host`, `https:/host`, `name@host` and another port are other origins. A signed
  storage link is one too.
- **A Mermaid diagram no longer loads anything from another site.** A node's `img`, an actor's `icon`
  and `url()` in a style or in `themeCSS` were fetched while the diagram was drawn, though the
  finished one never shows them. Mermaid now draws in a document of its own, whose policy lets only
  its script and `data:` through; a diagram with a remote `img` shows its source instead.
- **A pinned chat stays in the list, however old it is.** Pinned was built from the sessions the list
  had read, so a pinned chat left it once 200 newer ones were there.
- The ADE's pages tell the browser not to look up the hosts of their links at rest
  (`X-DNS-Prefetch-Control: off`); Firefox still does on hover.
- One Mermaid diagram with a theme colour Mermaid can't read no longer makes every later diagram show
  its source until a reload.
- **A chat that finishes while you are elsewhere no longer misses its mark.** With another change on
  the way at the same moment the list overlooked it, and the chat looked as if its reply had been read.
- **The chat list goes on past the newest 200 sessions.** It ended there, sub-agents and side chats
  counted, and nothing said that there were more. Scrolling down near its end now reads the next 200,
  and "Show older chats" does where the list is too short to scroll. A project whose chats are all
  older says "No recent conversations" until they are read.
- **The composer's harness picker no longer draws over the buttons beside it.** In a narrow chat
  pane the group of controls on the left shrank under its own buttons, and the harness picker
  and the model sat on top of them. That group now keeps the width of its buttons, the harness
  picker folds to its mark in a narrow row as the other pickers do, and the model's name is what
  gives way.
- The sign-in window of an ACP agent says that the agent's own command can close by itself once the
  agent is signed in, and to quit the command if it stays open after that. With acp-client's change that stops
  such a command, a person no longer has to quit one that stays open, as pi's terminal does after
  `/login`; an older acp-client, or a command whose screen does not change, still needs it.
- **A chat let go right after it was dragged stays where it was dropped.** Without a last move of the
  pointer it went back to its old place.
- A message with only a picture or a file is sent without an empty text block, which made
  Anthropic refuse every later turn of the conversation.
- **Search finds a chat however old it is.** The palette asked session-manager, which reads every
  conversation, and then dropped each answer that was not among the 200 sessions the sidebar had
  loaded: "No results" for a chat that is there. An older chat now shows with its matched line and
  opens like any other, among the best 100 matches (30 before). Conversations archived with
  `session::archive` and side chats stay out, as before. A search also no longer starts over with
  every token another chat streams.
- The context pane names a sub-agent once when its title is its display name.
- In a conversation opened again, the row of an ACP agent's tool call or sub-agent has its name
  while its result is not fetched yet. It showed the function id and the raw arguments until it was
  opened. A row whose arguments are not fetched either still shows the function id.
- A sub-agent renamed after it started, by itself or by you, shows its new title in the chips
  above the composer, on its card and on its task. They kept the name it was spawned with.
- **The setup wizard no longer blames the key when listing the provider's models fails.** A provider
  rejects a key by answering with no models; when its `refresh_models` fails instead
  (`provider/upstream_unavailable`), the Connect a model step said "returned no models for this key"
  all the same, and sent the person to paste a key that was fine. With no HTTP answer
  (`models fetch failed: …`: no network, a proxy, TLS) it now says "Could not reach <provider> to list
  its models: <the provider's error>" and to check the machine's connection; when the API answered with
  an error (`models fetch http 429 …`), "<provider> did not list its models: <the error>" and to try
  again in a moment.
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
- **A chat picked in the palette opens in the workspace the palette switches to**, and so does "New
  chat". A chat page there went back to the chat it had shown last. "New chat" also stays while a
  chat picked before is still being read.
- **Chat lines written almost together no longer swap places.** Two entries stored a few milliseconds
  apart (an agent's notice and the empty-turn line, a burst of imported messages) could show in the
  wrong order until a reload, because the chat listed them as their events arrived. It now follows
  the stored order.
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
