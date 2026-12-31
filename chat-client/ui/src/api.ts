/** What the `chat-client` worker gives, as in its `src/view.rs`, `src/chat.rs` and `src/events.rs`. */

export interface PersonRef {
  name: string
  display_name: string
}

export interface Person extends PersonRef {
  avatar_url: string | null
  me: boolean
  admin: boolean
  /** When they joined the team. Null for its host, who was there before anybody. */
  joined_at: string | null
  /** False once they left the team. */
  active: boolean
  /** They opened the chat once; private messages need that. */
  in_chat: boolean
  key_changed: boolean
  verified: boolean
  /** They are at one of their machines now. */
  active_now: boolean
  status: PersonStatus | null
  /** What they do on the team. */
  title: string | null
  /** Where they are, such as `Europe/Lisbon`. */
  zone: string | null
  /** They take no notices now. */
  paused: boolean
  /** Until when, if the worker knows. */
  paused_until: number | null
}

export interface PersonStatus {
  emoji: string
  text: string
  /** When it goes away by itself. */
  until: number | null
}

export interface FileInfo {
  id: string
  name: string
  mime: string
  size: number
  width: number | null
  height: number | null
}

/** What a page behind a link says of itself. */
export interface Preview {
  url: string
  title: string
  text: string
  site: string
  /** Read like a file of the message. */
  image: FileInfo | null
}

/** The message that was passed on, and where it comes from. */
export interface Forward {
  /** What was said when it was passed on. The `text` of the message has it, too, and the words as a quote. */
  note: string
  /** The words that were passed on. Empty once the message itself was deleted. */
  text: string
  /** Empty when it is private and this person is not in it. */
  conversation: string
  message: string
  /** The conversation, as it is named here. Null when this person can not read it. */
  title: string | null
  person: PersonRef
  at: number
  /** The message itself is on this machine. */
  can_open: boolean
  deleted: boolean
}

/** Where a link leads, as this person may see it. */
export interface Linked {
  link: string
  conversation: string
  /** `#general`, or the other people of a direct message. */
  title: string
  kind: Conversation['kind']
  /** Null, with the three that follow, when it leads to a conversation. */
  message: string | null
  /** The message it answers, when only its thread has it. */
  thread: string | null
  person: PersonRef | null
  at: number | null
  /** `at` in words, where a `zone` was given. */
  when: string | null
}

/** What `message::forward` answers. */
export interface Forwarded {
  sent: Message[]
  failed: { to: string; error: string }[]
}

export interface Bookmark {
  title: string
  url: string
}

export interface Reaction {
  emoji: string
  people: PersonRef[]
  mine: boolean
}

export interface Message {
  id: string
  conversation: string
  /** Its place in the conversation; 0 while it waits to be sent. */
  seq: number
  person: PersonRef
  mine: boolean
  at: number
  text: string
  thread: string | null
  files: FileInfo[]
  mentions_me: boolean
  agent: boolean
  edited: boolean
  deleted: boolean
  happened: string | null
  reactions: Reaction[]
  replies: {
    count: number
    unread: number
    last_at: number
    people: PersonRef[]
  } | null
  sending: 'waiting' | 'failed' | null
  error: string | null
  outbox_id: string | null
  doubt: 'removed_machine' | 'changed_key' | null
  /** An answer in a thread that is shown in the conversation, too. */
  also: boolean
  /** With `also`, the first words of what it answers. Empty when that was deleted. */
  about?: string | null
  /** What the person does, not what they say: it stands after their name. */
  me: boolean
  previews: Preview[]
  forward: Forward | null
  /** The program that posted it for the person. */
  app: { name: string; icon: string } | null
  /** Who pinned it, while it is. */
  pinned: PersonRef | null
  /** This person keeps it for later. Nobody else sees that. */
  saved: boolean
  /** When this person is reminded of it. */
  reminder: number | null
}

/** Of which new messages a person is told. */
export type Level = 'all' | 'mentions' | 'nothing'

export interface Quiet {
  /** 1 is Monday, 7 is Sunday. */
  days: number[]
  /** `22:00`; `to` can be on the next day. */
  from: string
  to: string
  zone: string
  /** Not now: the days and hours are kept for when they are wanted again. */
  off?: boolean
}

/** What this person set for themselves: the same on all of their machines, and read by nobody else. */
export interface Prefs {
  level: Level
  keywords: string[]
  /** Null until it was set once. */
  quiet: Quiet | null
  paused_until: number | null
  /** Shown as away whatever they do. */
  away: boolean
  sound: boolean
  previews: boolean
  /** How they sort their list. */
  sort: string | null
  unread_only: boolean
}

/** What is said of somebody in words, where the person who looks is. */
export interface AboutPerson {
  /** The time where they are: "14:20". */
  there: string | null
  /** "15:30", "tomorrow at 9:00". */
  status_until: string | null
  paused_until: string | null
}

export interface Conversation {
  id: string
  kind: 'open' | 'private' | 'direct'
  title: string
  topic: string
  people: PersonRef[]
  member: boolean
  main: boolean
  archived: boolean
  muted: boolean
  unread: number
  mentions: number
  last: { person: PersonRef; mine: boolean; text: string; at: number } | null
  at: number
  seen: number
  locked: number
  blocked: string | null
  starred: boolean
  /** The section of the person's list it is in, by its id. */
  section: string | null
  /** Null: as the person's preferences say. */
  level: Level | null
  bookmarks: Bookmark[]
  /** The person's last change to them, when it went out later and was not taken. `links`: those that are not there. */
  bookmarks_refused: { reason: string; links: Bookmark[] } | null
  /** How many messages are pinned. */
  pins: number
  /** Something was begun here, or in a thread of it, and not sent. */
  draft: boolean
  created_by: PersonRef
  created_at: number
}

/** A part of the person's list, with a name they gave it. The lowest `order` stands first. */
export interface Section {
  id: string
  name: string
  order: number
}

/** A channel of the team, for who looks for one. */
export interface Channel {
  id: string
  name: string
  kind: 'open' | 'private'
  topic: string
  people: number
  /** When somebody last wrote in it, or when it was made. */
  at: number
  joined: boolean
  archived: boolean
}

export interface TeamRef {
  id: string
  name: string
  host: string | null
}

export type Stage =
  | 'starting'
  | 'no_team'
  | 'choose_team'
  | 'blocked'
  | 'connecting'
  | 'new_person'
  | 'new_machine'
  | 'refused'
  | 'started_over'
  | 'removed'
  | 'ready'

export interface Status {
  stage: Stage
  online: boolean
  error: { code: string; message: string } | null
  team: TeamRef | null
  teams: TeamRef[]
  me: PersonRef | null
  machine: string
  pairing_code: string | null
  max_file_bytes: number
  /** This machine made a recovery code and nobody said that they kept it. */
  code_not_kept: boolean
  /**
   * Set while this machine waits to be let in and reads the open channels meanwhile: how many private conversations
   * wait for it, too.
   */
  locked: number | null
  can: Can
}

/** What the team's server takes. What it does not is not offered. */
export interface Can {
  pins: boolean
  bookmarks: boolean
  /** The team's own emoji. */
  emoji: boolean
  /** Who is active, and what people say of themselves. */
  people: boolean
}

/** This machine waits to be let in, and shows the open channels meanwhile. */
export const onlyLooks = (status: Status | null) => status?.stage === 'new_machine' && status.locked != null

/** There is a chat to show. */
export const inside = (status: Status | null) => status?.stage === 'ready' || onlyLooks(status)

/** What opens once this machine is let in. Empty when nothing private waits. */
export const lockedWords = (status: Status) =>
  !status.locked ? '' : status.locked === 1 ? '1 private conversation' : `${status.locked} private conversations`

/** A team that this person's account leads to. */
export interface FoundTeam {
  id: string
  address: string
  computer: string
  host: string | null
  /** What the team calls them, on one they are on from another machine and left on this one. */
  name: string | null
}

export interface Found {
  teams: FoundTeam[]
  /** How many teams they are on from another machine, which opened here by themselves. */
  opened: number
  /** Nobody is signed in on this machine with an account that could lead to a team. */
  sign_in: boolean
}

export interface Machine {
  id: string
  name: string
  this: boolean
  recovery: boolean
  added_at: number
  /** It came in since the person looked at the list last, and not from this machine. */
  new: boolean
}

export interface Ask {
  id: string
  name: string
  code: string
  at: number
}

export interface MessagePage {
  messages: Message[]
  more_before: boolean
  more_after: boolean
}

export interface Hit {
  message: Message
  title: string
  kind: Conversation['kind']
}

/** A filter of a search, as the worker understood it. */
export interface Filter {
  is: 'from' | 'in' | 'has' | 'before' | 'after' | 'on' | 'is'
  /** As it was typed: `from:@bia`. */
  text: string
  /** "Bia", "#general", "file", "today" */
  label: string
  /** As in a sentence: "from Bia", "with a file". */
  says: string
  start: number
  end: number
  /** Why nothing is found by it. */
  problem: string | null
}

export interface Hits {
  hits: Hit[]
  /** For the ones after these. */
  next: string | null
  /** Counted up to 100; null for a page after the first. */
  total: number | null
  filters: Filter[]
  /** Some messages are not on this machine. */
  incomplete: boolean
}

export type FileKind = 'images' | 'documents' | 'links'

/** A file or a link that somebody sent. */
export interface SentItem {
  kind: FileKind
  name: string
  message: string
  conversation: string
  thread: string | null
  title: string
  conversation_kind: Conversation['kind']
  person: PersonRef
  at: number
  /** Null for a link. */
  file: FileInfo | null
  url: string | null
  /** Whose page a link leads to. */
  host: string | null
}

export interface Sent {
  files: SentItem[]
  next: string | null
  total: number | null
}

/** Something to come back to: a message that was saved, a reminder, or both. */
export interface LaterItem {
  /** The message's, or that of a reminder without one. */
  id: string
  message: Message | null
  /** Why there is no message. */
  gone: 'deleted' | 'left' | null
  person: PersonRef | null
  conversation: string | null
  title: string | null
  kind: Conversation['kind'] | null
  /** What a reminder without a message says. */
  text: string | null
  saved: number | null
  reminder: number | null
  due: boolean
  done: boolean
  /** "Due 9:30", "Tomorrow at 9:00", "Saved yesterday" */
  says: string
}

export interface Later {
  items: LaterItem[]
  next: string | null
  todo: number
  due: number
}

export interface ActivityItem {
  kind: 'mention' | 'everyone' | 'answer' | 'keyword' | 'reaction'
  message: Message
  title: string
  conversation_kind: Conversation['kind']
  at: number
  new: boolean
  people: PersonRef[]
  emoji: string[]
  word: string | null
  /** The person began the thread. */
  own_thread: boolean
}

export interface Activity {
  items: ActivityItem[]
  next: number | null
  new: number
}

/** What is new in a conversation. */
export interface UnreadItem {
  conversation: Conversation
  messages: Message[]
  /** How many there are after these. */
  more: number
  /** The last message there is: up to it `unread::mark` marks. */
  last: number
}

export interface Unreads {
  conversations: UnreadItem[]
  more: number
  messages: number
}

/** How far a conversation is read. */
export interface Mark {
  conversation: string
  seq: number
}

/** A thread this person is in: what it is about and its last answer. */
export interface ThreadItem {
  conversation: string
  title: string
  kind: Conversation['kind']
  muted: boolean
  message: Message
  last: Message
}

export interface Invite {
  id: string
  name: string
  invite: string
  expires_at: string
}

/** Where something is that is no message yet, or not on its page. */
export interface Place {
  conversation: string
  title: string
  kind: Conversation['kind']
  /** The message whose thread it is in. */
  thread: string | null
}

/** What was begun and not sent, on any of the person's machines. */
export interface DraftItem extends Place {
  text: string
  at: number
  /** The person is not in the conversation any more: it can be copied, not sent. */
  gone?: boolean
}

/** A message that waits for its time, or did not go. */
export interface Scheduled {
  /** The one the message will have. */
  id: string
  /** Null when it is not to be read here any more. */
  place: Place | null
  text: string
  at: number
  local: string
  /** As in a sentence: "tomorrow at 9:00". */
  words: string
  /** Why it did not go. It waits for the person then. */
  problem: string | null
}

/** An emoji that the team added. */
export interface TeamEmoji {
  name: string
  /** Its picture: read like a file, without a message. */
  file: FileInfo
  person: PersonRef
  mine: boolean
  /** This person may take it away. */
  can_remove: boolean
}

/** Those that everybody has, as a picker groups them. */
export interface EmojiGroup {
  /** "Smileys", "People". */
  name: string
  emoji: {
    emoji: string
    /** What stands between the colons, the usual name first: `thumbsup` for `:thumbsup:`. */
    names: string[]
    /** What it is: "thumbs up". */
    label: string
  }[]
}

/** What can be typed after a `/`. */
export interface Command {
  name: string
  /** With what may come after it, as an example: "/msg @ana". */
  shown: string
  about: string
  /** How many words come after the name at least. */
  least: number
  /** It does something where the person writes. */
  here: boolean
}

/** What came of a command. */
export interface Ran {
  say: string | null
  open: string | null
  message: string | null
  /** The person wants to leave: the page asks first. */
  leave: boolean
}

/** What a moment is for: each has its usual ones. */
export type Purpose = 'send' | 'remind' | 'pause' | 'status'

/** One day where the person is, up to the first moment of the next. */
export interface Day {
  from: number
  to: number
  /** `Today`, `Thursday 14 January`. */
  label: string
}

export interface Moment {
  at: number
  /** The same as a date and time field takes it, `2027-01-14T08:30`. */
  local: string
  /** As in a sentence: "tomorrow at 9:00". */
  words: string
}

export interface Choices {
  /** `moment` is null for "Don't clear". */
  choices: { label: string; moment: Moment | null }[]
  start: Moment
  soonest: Moment
}

export type ChatEvent =
  | { type: 'status'; status: Status }
  | { type: 'lists' }
  | {
      type: 'messages'
      conversation: string
      messages: Message[]
      gone: string[]
    }
  | { type: 'reload'; conversation: string }
  | { type: 'machine'; name: string; waiting: boolean }
  /** The team's emoji are others. */
  | { type: 'emoji' }
  /** What the person keeps for themselves changed under these keys; without keys, under many. See [`touches`]. */
  | { type: 'personal'; keys: string[] }
  | {
      type: 'typing'
      conversation: string
      thread: string | null
      person: PersonRef
    }
  /** `sound`: it is heard, too, as the person wants it. */
  | { type: 'arrived'; conversation: string; title: string; message: Message; sound: boolean }
  /** These are as they are here now: who is active, their statuses and titles. Nobody comes or goes by it. */
  | { type: 'people'; people: Person[] }
  /** A reminder is due. */
  | { type: 'reminded'; item: LaterItem; sound: boolean }

/** Something under one of these prefixes, such as `saved:`, may be another now. */
export const touches = (keys: readonly string[], ...prefixes: string[]) =>
  keys.length === 0 || keys.some((key) => prefixes.some((prefix) => key.startsWith(prefix)))

/** What changes how the list of conversations looks, with the counts over it. */
export const inTheList = (keys: readonly string[]) =>
  touches(keys, 'star:', 'section:', 'level:', 'draft:', 'remind:', 'activity_seen', 'prefs')

/** The id `chat-client::status` gives a team whose chat is on this very engine. */
export const THIS_ENGINE = 'this-engine'
