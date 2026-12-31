/**
 * What an empty new chat offers somebody who has used iii before: what waits
 * for them, then where they left off. Only facts the page already has; when
 * there are none, there are no rows.
 */
import { basename } from '@/components/chat/FolderBrowser'
import type { NeedItem } from '@/lib/backend/needs-you'
import { isAwaitingAnswer } from '@/lib/chat-activity'
import { type GitSummary, isSideChat } from '@/lib/chat-aside'
import { rowActivity } from '@/lib/chat-row-activity'
import { isLimited } from '@/lib/status-failure'
import type { Conversation } from '@/types/chat'

type WaitingKind =
  | 'approval'
  | 'question'
  | 'run-failed'
  | 'failed'
  | 'finished'

export interface WaitingRow {
  group: 'waiting'
  kind: WaitingKind
  /** Names what happened, not only where: something new is another row. */
  key: string
  /** The chat a click opens: where the person can do it. */
  chatId: string
  /** The chat at the top of its tree; it has one row at a time. */
  rootId: string
  /** Somebody else's words: shown as text, never as markup or in a prompt. */
  title: string
  /** Since when, for its age. */
  at: number
}

export interface LeftOffRow {
  group: 'left-off'
  kind: 'changes' | 'unsent'
  key: string
  title: string
  at: number
  /** `unsent`: the chat a click opens. */
  chatId?: string
  /** `changes`: how many files. */
  count?: number
}

/** A pull request of the project that waits for the person. */
export interface PullRow {
  group: 'waiting'
  kind: 'pull-checks' | 'pull-changes' | 'pull-reply' | 'pull-review'
  key: string
  title: string
  at: number
  /** Its page, opened when no chat is linked to it. */
  url: string
  chatId?: string
  /** How many more wait for the same reason, as `2` or, when not all were
   *  read, `2+`. */
  others?: string
}

/** How iii can help, from what the person really does. */
export interface SuggestedRow {
  group: 'suggested'
  kind: 'go-on' | 'schedule'
  key: string
  title: string
  at: number
  /** `go-on`: the chat, where Resume stands. */
  chatId?: string
  /** `schedule`: the person's own words, and on how many days. */
  words?: string
  days?: number
}

export type NewChatRow = WaitingRow | PullRow | LeftOffRow | SuggestedRow

/**
 * The keys of what was put away, and when, so the ones put away longest ago
 * can be forgotten. A key is only ever added: two devices cannot disagree.
 */
export type PutAway = Readonly<Record<string, number>>

const MAX_ROWS = 4

/** The order of the kinds: what holds an agent up comes first. */
const WAITING_ORDER: readonly WaitingKind[] = [
  'approval',
  'question',
  'run-failed',
  'failed',
  'finished',
]

const PULL_ORDER: readonly PullRow['kind'][] = [
  'pull-checks',
  'pull-changes',
  'pull-reply',
  'pull-review',
]

/** When its status changed, as far as the session says: a rename is no news. */
const changedAt = (chat: Conversation) =>
  chat.statusChangedAt ?? chat.serverStatusUpdatedAt ?? chat.updatedAt

/**
 * Everything that waits, one row for each thing: a chat can be in it more than
 * once, and what is put away hides nothing else of the same chat.
 */
export function waitingRows({
  conversations,
  needs,
  finishedUnseen,
  seenFailures,
  inSight,
}: {
  conversations: readonly Conversation[]
  /** What the harness says waits; absent until it was asked. */
  needs: readonly NeedItem[] | undefined
  finishedUnseen: ReadonlySet<string>
  seenFailures: ReadonlySet<string>
  /** Chats on screen, in this pane and the others. */
  inSight: ReadonlySet<string>
}): WaitingRow[] {
  const byId = new Map(conversations.map((chat) => [chat.id, chat]))
  const rootOf = (id: string): Conversation | null => {
    const seen = new Set<string>()
    let at = byId.get(id)
    while (at?.parentId) {
      if (seen.has(at.id)) return null
      seen.add(at.id)
      at = byId.get(at.parentId)
    }
    return at ?? null
  }
  const found: WaitingRow[] = []
  const add = (
    kind: WaitingKind,
    root: Conversation | null,
    what: string,
    at: number,
    chatId = root?.id,
  ) => {
    if (!root || !chatId) return
    if (root.draft || root.kind === 'e2e' || isSideChat(root)) return
    if (inSight.has(chatId)) return
    found.push({
      group: 'waiting',
      kind,
      // Hashed: an id can be of any length.
      key: `${kind}:${shortHash(what)}:${at}`,
      chatId,
      rootId: root.id,
      title: root.title,
      at,
    })
  }
  const named = new Set<string>()
  for (const { id, sessionId, rootId, need, inRoot, since } of needs ?? []) {
    named.add(sessionId)
    const kind = need === 'approval' ? 'approval' : 'question'
    // The list may not have the sub-agent, or not say whose it is.
    const root = rootOf(sessionId) ?? rootOf(rootId)
    if (!inRoot) {
      // Answered only in the chat that asks.
      const asks = byId.has(sessionId) ? sessionId : undefined
      add(kind, root, id, since, asks)
    } else if (!inSight.has(sessionId)) add(kind, root, id, since)
  }
  for (const chat of conversations) {
    const at = changedAt(chat)
    // Only once the harness was asked: it knows the question by its name.
    if (needs && isAwaitingAnswer(chat) && !named.has(chat.id)) {
      add('question', rootOf(chat.id), chat.id, at, chat.id)
    }
    // How a sub-agent ended is its parent's matter.
    if (chat.parentId) continue
    const automation = chat.kind === 'automation'
    // What it needs has its own rows; here it is about how it ended.
    const activity = rowActivity(
      { ...chat, needsYou: undefined },
      { finishedUnseen: finishedUnseen.has(chat.id) },
    )
    if (activity === 'error' && !seenFailures.has(chat.id)) {
      add(automation ? 'run-failed' : 'failed', chat, chat.id, at)
    }
    // Nobody waits for an automation that went well.
    if (activity === 'finished' && !automation && !named.has(chat.id)) {
      add('finished', chat, chat.id, at)
    }
  }
  return found.sort(compareWaiting)
}

/** A limit that goes on by itself does so right away; this is for the rest. */
const GOES_ON_BY_ITSELF_MS = 5 * 60_000
/** After a week nobody means to go on. */
const TOO_LATE_MS = 7 * 86_400_000

/** Chats that stopped at a usage limit which is over: they can go on. */
export function goOnRows(
  conversations: readonly Conversation[],
  inSight: ReadonlySet<string>,
  now: number,
): SuggestedRow[] {
  return conversations
    .flatMap((chat): SuggestedRow[] => {
      const over = chat.statusFailure?.resetsAtMs
      if (!isLimited(chat) || over === undefined) return []
      if (chat.parentId || chat.draft || chat.kind === 'e2e') return []
      if (chat.kind === 'automation' || isSideChat(chat)) return []
      if (inSight.has(chat.id)) return []
      const since = now - over
      if (since < GOES_ON_BY_ITSELF_MS || since > TOO_LATE_MS) return []
      return [
        {
          group: 'suggested',
          kind: 'go-on',
          key: `go-on:${shortHash(chat.id)}:${over}`,
          chatId: chat.id,
          title: chat.title,
          at: over,
        },
      ]
    })
    .sort((a, b) => b.at - a.at || a.key.localeCompare(b.key))
}

/** By kind, then the newest first; the id keeps equal ones in one order. */
function compareWaiting(a: WaitingRow, b: WaitingRow): number {
  return (
    WAITING_ORDER.indexOf(a.kind) - WAITING_ORDER.indexOf(b.kind) ||
    b.at - a.at ||
    a.key.localeCompare(b.key)
  )
}

/**
 * The rows that show: what waits before what was left off, `limit` in all, a
 * chat once, for its first reason that was not put away. `more`: how many
 * that wait found no room.
 */
export function newChatRows(
  waiting: readonly WaitingRow[],
  leftOff: readonly LeftOffRow[],
  putAway: PutAway,
  limit = MAX_ROWS,
  pulls: { rows: readonly PullRow[]; hasMore: boolean } = {
    rows: [],
    hasMore: false,
  },
  suggested: readonly SuggestedRow[] = [],
): { rows: NewChatRow[]; more: number } {
  const chats = new Set<string>()
  const open = waiting.filter((row) => {
    if (row.key in putAway || chats.has(row.rootId)) return false
    chats.add(row.rootId)
    return true
  })
  // One for each reason, the newest: somebody can have a hundred of them.
  const asked = PULL_ORDER.flatMap((kind) => {
    const [first, ...others] = pulls.rows.filter(
      (pull) => pull.kind === kind && !(pull.key in putAway),
    )
    if (!first) return []
    if (others.length === 0) return [first]
    const count = `${others.length}${pulls.hasMore ? '+' : ''}`
    return [{ ...first, others: count }]
  })
  // What a chat waits for goes first, but an unread answer can wait.
  const at = open.findIndex((row) => row.kind === 'finished')
  const waits: NewChatRow[] =
    at < 0
      ? [...open, ...asked]
      : [...open.slice(0, at), ...asked, ...open.slice(at)]
  const left = leftOff.filter((row) => !(row.key in putAway))
  // One at most, and only where the others leave room.
  const help = suggested
    .filter((row) => !(row.key in putAway) && !chats.has(row.chatId ?? ''))
    .slice(0, 1)
  return {
    rows: [...waits, ...left, ...help].slice(0, limit),
    // Chats alone: the list has them, and has no pull requests.
    more: waits.slice(limit).filter((row) => 'rootId' in row).length,
  }
}

/** So that what is put away for years never fills the store. */
const MAX_PUT_AWAY = 200
const MAX_KEY = 200

/** Two devices' lists as one, the ones put away longest ago left out. */
export function joinPutAway(a: PutAway, b: PutAway): PutAway {
  // No time is later than now, or it would push out every new entry.
  const now = Date.now()
  const entries = Object.entries({ ...a, ...b }).map(
    ([key, when]) => [key, Math.min(when, now)] as const,
  )
  const all = Object.fromEntries(entries)
  if (entries.length <= MAX_PUT_AWAY) return all
  entries.sort(([, x], [, y]) => x - y)
  return Object.fromEntries(entries.slice(-MAX_PUT_AWAY))
}

/** A stored list, without what is not an entry of one. */
export function parsePutAway(raw: unknown): PutAway {
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return {}
  return Object.fromEntries(
    Object.entries(raw).filter(
      ([key, when]) => key.length <= MAX_KEY && Number.isFinite(when),
    ),
  )
}

/**
 * The project's uncommitted changes. The key names what they are, so the row
 * comes back once they are others.
 */
export function changesRow(
  folder: string,
  git: Pick<GitSummary, 'branch' | 'changed' | 'files'> | null,
): LeftOffRow | null {
  if (!git || git.changed === 0) return null
  const print = (git.files ?? [])
    .map(({ path, status, added, removed }) =>
      [status, path, added, removed].join(' '),
    )
    .join('\n')
  const name = basename(folder)
  return {
    group: 'left-off',
    kind: 'changes',
    // Hashed: a path is long, and nobody else's to read.
    key: `changes:${shortHash(folder)}:${git.changed}:${shortHash(print)}`,
    title: git.branch ? `${name} · ${git.branch}` : name,
    at: 0,
    count: git.changed,
  }
}

/** Tells two texts apart; nothing depends on it being hard to match. */
export function shortHash(text: string): string {
  let hash = 5381
  for (let i = 0; i < text.length; i++) {
    hash = (Math.imul(hash, 33) ^ text.charCodeAt(i)) >>> 0
  }
  return hash.toString(36)
}

/** Whether somebody has used iii: a chat of theirs has begun. */
export const hasUsedChats = (conversations: readonly Conversation[]) =>
  conversations.some(
    (chat) =>
      !chat.draft &&
      !chat.parentId &&
      chat.kind !== 'automation' &&
      chat.kind !== 'e2e',
  )
