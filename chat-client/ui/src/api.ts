/** What the `chat-client` worker gives, as in its `src/view.rs`, `src/chat.rs` and `src/events.rs`. */

export interface PersonRef {
  name: string
  display_name: string
}

export interface Person extends PersonRef {
  avatar_url: string | null
  me: boolean
  admin: boolean
  /** False once they left the team. */
  active: boolean
  /** They opened the chat once; private messages need that. */
  in_chat: boolean
  key_changed: boolean
  verified: boolean
}

export interface FileInfo {
  id: string
  name: string
  mime: string
  size: number
  width: number | null
  height: number | null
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
  replies: { count: number; unread: number; last_at: number; people: PersonRef[] } | null
  sending: 'waiting' | 'failed' | null
  error: string | null
  outbox_id: string | null
  doubt: 'removed_machine' | 'changed_key' | null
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

export type ChatEvent =
  | { type: 'status'; status: Status }
  | { type: 'lists' }
  | { type: 'messages'; conversation: string; messages: Message[]; gone: string[] }
  | { type: 'reload'; conversation: string }
  | { type: 'machine'; name: string; waiting: boolean }
  | { type: 'typing'; conversation: string; thread: string | null; person: PersonRef }
  | { type: 'arrived'; conversation: string; title: string; message: Message }

/** The id `chat-client::status` gives a team whose chat is on this very engine. */
export const THIS_ENGINE = 'this-engine'
