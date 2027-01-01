/**
 * Typed `session::*` calls against the session-manager worker, via the
 * shared iii-browser-sdk client.
 *
 * Three transcript readers, for three needs. `fetchTranscript` loops
 * `session::messages` until the cursor runs out and is the FULL active path:
 * an export or a compaction hands the whole conversation on and needs every
 * byte. `fetchTranscriptTail` is one page of `session::messages-tail`, the
 * newest blocks first and then backwards from an anchor: what a chat opens
 * on and what scrolling up asks for, with the inside of long function-call runs
 * left out (`elided`). `fetchTranscriptRange` is `session::messages-range`,
 * whole entries by id or span, and brings those elided parts back when a
 * reader expands a group.
 */

import type {
  AttachmentMeta,
  GetAttachmentResponse,
  PutAttachmentResponse,
} from '@/lib/attachments/store'
import type { ChatGroup } from '@/lib/chat-groups'
import type { PinPlace } from '@/lib/chat-pins'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { whenConnected } from '@/lib/when-connected'
import { parentSessionIdOf } from './parent'
import type {
  SessionKind,
  SessionMeta,
  SessionStatus,
  TranscriptItem,
} from './types'

/** `session::messages` hard cap per page. */
const MESSAGES_PAGE_LIMIT = 500
/**
 * Blocks on the page a chat opens with. A block is a plain entry or one whole
 * activity run, so this is roughly the last fifteen conversational steps —
 * enough to fill a tall viewport, small enough that a 300-call session opens
 * as fast as a short one.
 */
export const TRANSCRIPT_TAIL_PAGE_LIMIT = 15
/** Blocks per page when scrolling up into earlier history. */
export const TRANSCRIPT_OLDER_PAGE_LIMIT = 25
/** Sessions per `session::list` read, and conversations per sidebar page. */
const LIST_PAGE_LIMIT = 200

/**
 * The list is read in two parts, a page of each at a time: what people start,
 * and what automations and test runs do. Those come by the hundred, and in one
 * list they took the places of a person's chats, also while the Type filter
 * hides them.
 */
const LIST_PARTS: readonly (readonly SessionKind[])[] = [
  ['user'],
  ['automation', 'e2e'],
]

/**
 * Where the next page of each part starts (`null`: every one is listed), and
 * how many are, so a refresh reads as far as Load more went.
 */
interface ListPosition {
  cursor: string | null
  loaded: number
}
const LIST_TOP: ListPosition = { cursor: null, loaded: LIST_PAGE_LIMIT }
let listPositions: readonly ListPosition[] = LIST_PARTS.map(() => LIST_TOP)
/** The newest read of the list's top: only that one says where Load more goes
 * on, an older one may answer after it. */
let listReads = 0

/** While older conversations are left, counts made from the list are lower
 * bounds ("12+"). */
let listHasMore = false
const listHasMoreListeners = new Set<() => void>()

function setListHasMore(next: boolean): void {
  if (next === listHasMore) return
  listHasMore = next
  for (const listener of listHasMoreListeners) listener()
}

function setListPositions(positions: readonly ListPosition[]): void {
  listPositions = positions.map(({ cursor, loaded }) => ({
    cursor,
    loaded: Math.max(loaded, LIST_PAGE_LIMIT),
  }))
  setListHasMore(listPositions.some(({ cursor }) => cursor !== null))
}

export function sessionListHasMore(): boolean {
  return listHasMore
}

export function subscribeSessionListHasMore(listener: () => void): () => void {
  listHasMoreListeners.add(listener)
  return () => {
    listHasMoreListeners.delete(listener)
  }
}

/** Tests and stories: say whether the list stopped at its page. */
export function setSessionListHasMoreForTests(next: boolean): void {
  setListHasMore(next)
}

async function readSessionPage(
  filter: {
    kinds?: readonly SessionKind[]
    roots?: true
    side_chats?: false
    cursor?: string
  } = {},
): Promise<{ sessions: SessionMeta[]; next: string | null }> {
  const client = await getIiiClient()
  const resp = await client.call<{
    sessions?: SessionMeta[]
    next_cursor?: string | null
  }>(
    'session::list',
    {
      limit: LIST_PAGE_LIMIT,
      order: 'updated_desc',
      archived: 'exclude',
      ...filter,
    },
    { timeoutMs: 10_000 },
  )
  return { sessions: resp?.sessions ?? [], next: resp?.next_cursor || null }
}

/** A top-level conversation: not a sub-agent and not a side chat. */
function isConversation(meta: SessionMeta): boolean {
  return (
    meta.metadata?.spawned_by === undefined &&
    parentSessionIdOf(meta.metadata) === undefined
  )
}

/**
 * Conversations of `kinds` from `cursor` on, read until `enough` of them came
 * or none are left. `roots` leaves out only the sub-agents marked `spawned_by`.
 * The ones a workflow runs name a parent without that mark, and one run can
 * fill whole pages, so they are dropped here and the next page makes up for
 * them.
 */
async function readConversations(
  kinds: readonly SessionKind[],
  cursor: string | null,
  enough: () => number,
): Promise<{ sessions: SessionMeta[]; next: string | null }> {
  const sessions: SessionMeta[] = []
  let next = cursor
  do {
    const page = await readSessionPage({
      kinds,
      roots: true,
      side_chats: false,
      ...(next ? { cursor: next } : {}),
    })
    sessions.push(...page.sessions.filter(isConversation))
    next = page.next
  } while (next && sessions.length < enough())
  return { sessions, next }
}

/**
 * The sidebar's list, newest first: the latest sessions of every sort, which
 * bring the recent sub-agents and side chats, then as many conversations of
 * each part as were loaded so far (one page, until Load more). Read apart
 * because sub-agents share the store with chats: a run of 200 of them would
 * fill a page on its own.
 *
 * Archived conversations (a root's `metadata.archived_at`,
 * with their sub-agents and side chats) stay out of it: `archived: 'exclude'`,
 * which a session-manager that predates `session::archive` ignores (it has no
 * archived conversations to hide). A row the list leaves out may be archived,
 * deleted or just past its end, and an archived root is never on it, so after
 * a reconnect `useConversations` reads what it left out, 50 a time and a
 * different 50 each time, rather than dropping or keeping it unread.
 */
export async function listSessions(
  options: {
    /** The caller shows only some of the rows: Load more goes on from where it
     * was, or it would skip the others. */
    keepPosition?: boolean
  } = {},
): Promise<SessionMeta[]> {
  const read = options.keepPosition ? null : ++listReads
  const place = (positions: readonly ListPosition[]) => {
    if (read === listReads) setListPositions(positions)
  }
  const recent = await readSessionPage()
  // The whole store fits on one page: there is nothing else to read.
  if (!recent.next) {
    place(LIST_PARTS.map(() => LIST_TOP))
    return recent.sessions
  }
  // Runs that fill the latest page leave no room there for the sub-agents and
  // side chats of a person's chats.
  const [people] = LIST_PARTS
  const crowded = recent.sessions.some(
    ({ kind }) => kind !== undefined && !people.includes(kind),
  )
  const [beside, ...parts] = await Promise.all([
    crowded ? readSessionPage({ kinds: people }) : null,
    ...LIST_PARTS.map((kinds, part) =>
      readConversations(kinds, null, () => listPositions[part].loaded),
    ),
  ])
  // Load more may have finished during this, also for a part that was read by
  // then: that one is read on as far.
  const isBehind = ({ next, sessions }: (typeof parts)[number], part: number) =>
    next !== null && sessions.length < listPositions[part].loaded
  for (
    let part = parts.findIndex(isBehind);
    part !== -1;
    part = parts.findIndex(isBehind)
  ) {
    const { sessions, next } = parts[part]
    const more = await readConversations(
      LIST_PARTS[part],
      next,
      () => listPositions[part].loaded - sessions.length,
    )
    parts[part] = {
      sessions: [...sessions, ...more.sessions],
      next: more.next,
    }
  }
  place(
    parts.map(({ next, sessions }) => ({
      cursor: next,
      loaded: sessions.length,
    })),
  )
  return eachOnce([recent, ...(beside ? [beside] : []), ...parts])
}

/** The next page of older conversations, for the sidebar's Load more. */
export async function loadMoreSessions(): Promise<SessionMeta[]> {
  const from = listPositions
  if (from.every(({ cursor }) => cursor === null)) return []
  const pages = await Promise.all(
    LIST_PARTS.map((kinds, part) => {
      const { cursor } = from[part]
      return cursor === null
        ? { sessions: [], next: null }
        : readConversations(kinds, cursor, () => LIST_PAGE_LIMIT)
    }),
  )
  // The list was read from its top meanwhile: Load more goes on from there. This
  // page may hold what is gone by now, and going on after it would skip what is
  // new.
  if (from !== listPositions) return []
  setListPositions(
    pages.map(({ next, sessions }, part) => ({
      cursor: next,
      loaded: from[part].loaded + sessions.length,
    })),
  )
  return eachOnce(pages)
}

/** A session-manager from before kinds answers every part with all of them. */
function eachOnce(
  pages: readonly { sessions: readonly SessionMeta[] }[],
): SessionMeta[] {
  const byId = new Map<string, SessionMeta>()
  for (const { sessions } of pages)
    for (const meta of sessions) byId.set(meta.session_id, meta)
  return [...byId.values()]
}

const ARCHIVE_PAGE_LIMIT = 50

/**
 * A page of the archived conversations, the one archived last first. Ask only
 * an engine with `session::archive`: one from before it ignores `archived`
 * and answers with every chat.
 */
export async function listArchivedSessions(
  cursor?: string,
): Promise<{ sessions: SessionMeta[]; end: string | null }> {
  const client = await getIiiClient()
  const resp = await client.call<{
    sessions?: SessionMeta[]
    next_cursor?: string | null
  }>(
    'session::list',
    {
      limit: ARCHIVE_PAGE_LIMIT,
      order: 'archived_desc',
      archived: 'only',
      roots: true,
      side_chats: false,
      ...(cursor ? { cursor } : {}),
    },
    { timeoutMs: 10_000 },
  )
  return { sessions: resp?.sessions ?? [], end: resp?.next_cursor || null }
}

/** Archive a conversation for every device, or bring it back. */
export async function setSessionArchived(
  sessionId: string,
  archived: boolean,
): Promise<void> {
  const client = await getIiiClient()
  await client.call(
    archived ? 'session::archive' : 'session::unarchive',
    { session_id: sessionId },
    { timeoutMs: 10_000 },
  )
}

/** A reader of what a filter leaves takes this many pages at most. */
const PLACED_PAGES = 20

/**
 * The main chats a person put aside, wherever they stand in the list: the
 * snoozed ones, the first to wake first. Ask only an engine with
 * `session::snooze`: another ignores the filter and answers with every chat.
 */
export function listSnoozedSessions(): Promise<PlacedSessions> {
  return listPlaced({ snoozed: 'only', order: 'snoozed_asc' })
}

/** The settled ones, the last settled first. Only for an engine with
 *  `session::settle`, for the same reason. */
export function listSettledSessions(): Promise<PlacedSessions> {
  return listPlaced({ settled: 'only', order: 'settled_desc' })
}

/** The main chats that are in a group. Only for an engine with
 *  `session::groups`, for the same reason. */
export function listGroupedSessions(): Promise<PlacedSessions> {
  return listPlaced({ grouped: true, order: 'updated_desc' })
}

/** The pinned main chats, however old. Only for an engine with
 *  `session::pin`, for the same reason. */
export function listPinnedSessions(): Promise<PlacedSessions> {
  return listPlaced({ pinned: true, order: 'updated_desc' })
}

export interface PlacedSessions {
  sessions: SessionMeta[]
  /** Every one of them is here: what is missing isn't one any more. */
  complete: boolean
}

async function listPlaced(
  filter: Record<string, unknown>,
): Promise<PlacedSessions> {
  const client = await getIiiClient()
  const sessions: SessionMeta[] = []
  let cursor: string | null = null
  for (let page = 0; page < PLACED_PAGES; page++) {
    const resp: {
      sessions?: SessionMeta[]
      next_cursor?: string | null
    } | null = await client.call(
      'session::list',
      {
        limit: LIST_PAGE_LIMIT,
        archived: 'exclude',
        roots: true,
        side_chats: false,
        ...filter,
        ...(cursor ? { cursor } : {}),
      },
      { timeoutMs: 10_000 },
    )
    sessions.push(...(resp?.sessions ?? []))
    cursor = resp?.next_cursor || null
    if (cursor === null) return { sessions, complete: true }
  }
  return { sessions, complete: false }
}

/** Pin a main chat, or move its pin: on top, or beside another pinned one. */
export async function pinSession(
  sessionId: string,
  place: PinPlace,
): Promise<SessionMeta> {
  const client = await getIiiClient()
  const { meta } = await client.call<{ meta: SessionMeta }>(
    'session::pin',
    { session_id: sessionId, ...place },
    { timeoutMs: 10_000 },
  )
  return meta
}

/** Take its pin off. Nothing happens to one that has none. */
export async function unpinSession(sessionId: string): Promise<SessionMeta> {
  const client = await getIiiClient()
  const { meta } = await client.call<{ meta: SessionMeta }>(
    'session::unpin',
    { session_id: sessionId },
    { timeoutMs: 10_000 },
  )
  return meta
}

/** Settle a main chat, or open it again. Nothing happens to one that is
 *  settled, or open, already. */
export async function setSessionSettled(
  sessionId: string,
  settled: boolean,
): Promise<SessionMeta> {
  const client = await getIiiClient()
  const { meta } = await client.call<{ meta: SessionMeta }>(
    settled ? 'session::settle' : 'session::reopen',
    { session_id: sessionId, ...(settled ? { by: 'person' } : {}) },
    { timeoutMs: 10_000 },
  )
  return meta
}

/** Put a main chat to sleep until `until` (epoch ms), or for good without. */
export async function snoozeSession(
  sessionId: string,
  until?: number,
): Promise<SessionMeta> {
  const client = await getIiiClient()
  const { meta } = await client.call<{ meta: SessionMeta }>(
    'session::snooze',
    { session_id: sessionId, ...(until === undefined ? {} : { until }) },
    { timeoutMs: 10_000 },
  )
  return meta
}

/** Wake it. Nothing happens to one that is awake. */
export async function unsnoozeSession(sessionId: string): Promise<SessionMeta> {
  const client = await getIiiClient()
  const { meta } = await client.call<{ meta: SessionMeta }>(
    'session::unsnooze',
    { session_id: sessionId },
    { timeoutMs: 10_000 },
  )
  return meta
}

/** The person has seen a main chat up to `at` (epoch ms), on every device. */
export async function markSessionRead(
  sessionId: string,
  at: number,
): Promise<SessionMeta> {
  const client = await getIiiClient()
  const { meta } = await client.call<{ meta: SessionMeta }>(
    'session::mark-read',
    { session_id: sessionId, at },
    { timeoutMs: 10_000 },
  )
  return meta
}

/** Keep its last result for later. Refused without a finished turn. */
export async function markSessionUnread(
  sessionId: string,
): Promise<SessionMeta> {
  const client = await getIiiClient()
  const { meta } = await client.call<{ meta: SessionMeta }>(
    'session::mark-unread',
    { session_id: sessionId },
    { timeoutMs: 10_000 },
  )
  return meta
}

/** A group with its members, archived and snoozed ones too. */
export type ChatGroupMembers = ChatGroup & { session_ids: string[] }

export async function listChatGroups(): Promise<ChatGroupMembers[]> {
  const client = await getIiiClient()
  const resp = await client.call<{ groups?: ChatGroupMembers[] }>(
    'session::groups::list',
    {},
    { timeoutMs: 10_000 },
  )
  return resp?.groups ?? []
}

/**
 * Make a group or change it, for all its members in one call. `revision` is the
 * one the change was made on: another is refused (`session/conflict`), so
 * nobody writes over what they have not seen.
 */
export async function saveChatGroup(input: {
  group_id: string
  name: string
  icon?: string
  color?: string
  position?: number
  revision?: number
  session_ids?: readonly string[]
}): Promise<{ group: ChatGroup; missing: string[] }> {
  const client = await getIiiClient()
  return client.call('session::groups::save', input, { timeoutMs: 10_000 })
}

/** Move main chats into a group, or out of theirs without one. */
export async function assignChatGroup(
  sessionIds: readonly string[],
  groupId?: string,
): Promise<{ moved: string[]; missing: string[] }> {
  const client = await getIiiClient()
  return client.call(
    'session::groups::assign',
    { session_ids: sessionIds, ...(groupId ? { group_id: groupId } : {}) },
    { timeoutMs: 10_000 },
  )
}

/** Take the group off all its members; the chats stay. */
export async function deleteChatGroup(
  groupId: string,
): Promise<{ group: ChatGroup; session_ids: string[] }> {
  const client = await getIiiClient()
  return client.call(
    'session::groups::delete',
    { group_id: groupId },
    { timeoutMs: 10_000 },
  )
}

/** A half-open `[start, end)` slice of a string, in UTF-16 code units. */
export type TextRange = readonly [number, number]

/** One `session::search` hit: a chat and why it matched. */
export interface SessionSearchHit {
  session_id: string
  title: string
  updated_at: number
  matched_in: 'title' | 'content' | 'pull_request' | 'branch'
  title_ranges: TextRange[]
  /** The best-matching message, when the messages answered. */
  snippet?: {
    entry_id: string
    role: 'user' | 'assistant'
    text: string
    ranges: TextRange[]
  }
  /** The conversation this session was spawned in or is a side chat of. */
  parent_session_id?: string | null
  /** The conversation at the top of its tree; its own id for a root. */
  root_session_id?: string
  /** Absent without `spawned_by` and `side_chat_of` metadata. */
  relation?: 'subagent' | 'side_chat'
  /** The pull request the query named, when the chat has it. */
  pull_request?: {
    /** `owner/name`. */
    repo: string
    number: number
    url: string
    source: 'created' | 'mentioned'
  }
  /** The chat's branch, when the query found it by that. */
  branch?: string
}

/**
 * Find chats by what was said in them: fuzzy (word starts and typos match)
 * over titles and message text, best first, whatever their age. Archived
 * conversations stay out, as they do in the sidebar. A session-manager that predates
 * `session::search` answers with an empty list rather than an error, so the
 * palette falls back to its title match.
 */
export async function searchSessions(
  query: string,
  options: { limit?: number; timeoutMs?: number } = {},
): Promise<SessionSearchHit[]> {
  const client = await getIiiClient()
  try {
    const resp = await client.call<{ results?: SessionSearchHit[] }>(
      'session::search',
      { query, limit: options.limit ?? 20, archived: 'exclude' },
      { timeoutMs: options.timeoutMs ?? 5_000 },
    )
    return resp?.results ?? []
  } catch (err) {
    if (isMissingFunctionError(err)) return []
    throw err
  }
}

export async function getSession(
  sessionId: string,
): Promise<SessionMeta | null> {
  const client = await getIiiClient()
  const resp = await client.call<{ meta: SessionMeta } | null>(
    'session::get',
    { session_id: sessionId },
    { timeoutMs: 10_000 },
  )
  return resp?.meta ?? null
}

/**
 * Idempotently materialise a caller-chosen session id. Creation applies
 * title/metadata; for an existing id this is a pure read.
 */
export async function ensureSession(input: {
  session_id: string
  title?: string
  metadata?: Record<string, unknown>
  /** Applied on creation only; the store defaults it to `user`. */
  kind?: SessionKind
  /**
   * The harness that runs the session, applied on creation only (chat
   * harnesses D14). Sent only to an engine with the harness catalogue.
   */
  harness?: string
}): Promise<{ meta: SessionMeta; created: boolean }> {
  const client = await getIiiClient()
  return client.call('session::ensure', input)
}

/**
 * Update title/description/metadata. `metadata` replaces WHOLESALE — always
 * send the full object, never a delta.
 */
export async function setSessionMeta(input: {
  session_id: string
  title?: string
  description?: string
  metadata?: Record<string, unknown>
}): Promise<{ meta: SessionMeta }> {
  const client = await getIiiClient()
  return client.call('session::set-meta', input)
}

/**
 * Merge metadata keys on the server (`session::patch-meta`, chat-projects
 * D9): each key in `set` is replaced whole, each key in `unset` removed, and
 * every other key is left as it is, so two writers never lose each other's
 * keys. A key in both is refused (`bad_request`). Only on engines that list
 * the function (`ChatCapabilities.patchMeta`); `setSessionMeta` otherwise.
 */
export async function patchSessionMeta(input: {
  session_id: string
  title?: string
  description?: string
  set?: Record<string, unknown>
  unset?: string[]
}): Promise<{ meta: SessionMeta }> {
  const client = await getIiiClient()
  return client.call('session::patch-meta', input)
}

/** `session::set-draft`'s answer: what is parked after the write. */
export interface SetDraftResponse {
  draft: string | null
  attachments: AttachmentMeta[]
}

/** The saves of one draft go out one after the other: one whose answer a
 *  broken connection swallowed must not hold up the next for the usual five
 *  minutes. */
const SET_DRAFT_TIMEOUT_MS = 5_000

/**
 * Park (or clear, with `null`/empty text) the session's unsent composer
 * input. Event-silent and `updated_at`-neutral server-side, so it is safe
 * at keystroke cadence; reads back as `SessionMeta.draft`.
 *
 * `attachmentIds` is the parked attachment list (`SessionMeta.draft_attachments`),
 * in chip order. It is sent only when given: a text-only keystroke save
 * leaves the server's list alone, `[]` clears it (the post-send clear), and
 * an id the store does not know is refused with `session/invalid_request`.
 */
export async function setSessionDraft(
  sessionId: string,
  draft: string | null,
  attachmentIds?: string[],
): Promise<SetDraftResponse> {
  const client = await getIiiClient()
  // Only then the time runs: during an outage the save waits, it is not lost.
  await whenConnected(client)
  return client.call<SetDraftResponse>(
    'session::set-draft',
    {
      session_id: sessionId,
      ...(draft ? { draft } : {}),
      ...(attachmentIds !== undefined ? { attachment_ids: attachmentIds } : {}),
    },
    { timeoutMs: SET_DRAFT_TIMEOUT_MS },
  )
}

export async function deleteSession(
  sessionId: string,
): Promise<{ deleted: boolean }> {
  const client = await getIiiClient()
  return client.call('session::delete', { session_id: sessionId })
}

export async function setSessionStatus(
  sessionId: string,
  status: SessionStatus,
  reason?: string,
): Promise<void> {
  const client = await getIiiClient()
  await client.call('session::set-status', {
    session_id: sessionId,
    status,
    ...(reason ? { reason } : {}),
  })
}

/**
 * Append a `kind: "custom"` bookkeeping entry (e.g. the `/compact` marker).
 * Idempotent on `entry_id`. Mirrors how the harness persists its own
 * compaction record, so the entry renders identically and future turns can
 * anchor on it. The `data` surfaces back as `custom.data` on reads/events.
 */
export async function appendCustomEntry(input: {
  session_id: string
  custom_type: string
  data: unknown
  entry_id?: string
}): Promise<{ entry_id: string; parent_id: string | null; timestamp: number }> {
  const client = await getIiiClient()
  return client.call<{
    entry_id: string
    parent_id: string | null
    timestamp: number
  }>('session::append', {
    session_id: input.session_id,
    custom: { custom_type: input.custom_type, data: input.data },
    ...(input.entry_id ? { entry_id: input.entry_id } : {}),
  })
}

/**
 * Store an attachment's original bytes against a session. `data` is standard
 * (padded) base64 of the raw file. The answer carries the `file` content
 * block to put on the outgoing message, so a caller never assembles one by
 * hand. Rejects with `session/not_found`, `session/attachment_too_large` or
 * `session/invalid_request` ahead of the colon in the error message.
 */
export async function putAttachment(input: {
  session_id: string
  name: string
  mime: string
  data: string
}): Promise<PutAttachmentResponse> {
  const client = await getIiiClient()
  return client.call('session::put-attachment', input)
}

/**
 * Read a stored attachment back. `null` when the session or the attachment
 * is unknown. `include_data: false` answers with the metadata alone, for a
 * caller that only needs to know the bytes are still there.
 */
export async function getAttachment(input: {
  session_id: string
  attachment_id: string
  include_data?: boolean
}): Promise<GetAttachmentResponse | null> {
  const client = await getIiiClient()
  const resp = await client.call<GetAttachmentResponse | null>(
    'session::get-attachment',
    input,
  )
  return resp ?? null
}

/**
 * Drop a stored attachment nothing sent references any more — a chip the
 * user removed from the composer after it was parked with the draft. The
 * store refuses (`session/attachment_in_use`) when a sent message still
 * points at it, which a draft chip never does.
 */
export async function deleteAttachment(input: {
  session_id: string
  attachment_id: string
}): Promise<{ deleted: boolean }> {
  const client = await getIiiClient()
  return client.call('session::delete-attachment', input)
}

/**
 * Full active path (oldest first), custom entries interleaved at their path
 * position, looping `cursor` until exhausted.
 *
 * Image bytes are left out unless `includeImageData` says otherwise. Every
 * picture ever sent in a session rides inline on its user message, and
 * opening a long conversation used to pull all of them at once, most for
 * messages far above the fold. Blocks that name a stored original come back
 * with `data: ""` and the chip fetches the picture when it scrolls into view;
 * blocks without one (sent before the store existed) keep their bytes, since
 * there is nowhere else to get them. A session-manager that predates the
 * option ignores it and answers with everything, which renders as before.
 * Readers that hand the transcript to a model or write it to disk need the
 * bytes and ask for them.
 */
export async function fetchTranscript(
  sessionId: string,
  opts?: { timeoutMs?: number; includeImageData?: boolean },
): Promise<TranscriptItem[]> {
  const client = await getIiiClient()
  const items: TranscriptItem[] = []
  let cursor: string | undefined
  for (;;) {
    const resp = await client.call<{
      messages?: TranscriptItem[]
      next_cursor?: string | null
    }>(
      'session::messages',
      {
        session_id: sessionId,
        limit: MESSAGES_PAGE_LIMIT,
        include_custom: true,
        // Omitted, not `true`, when the bytes are wanted: that is the
        // server's default, and the payload stays what older workers expect.
        ...(opts?.includeImageData ? {} : { include_image_data: false }),
        ...(cursor ? { cursor } : {}),
      },
      opts?.timeoutMs ? { timeoutMs: opts.timeoutMs } : undefined,
    )
    const page = resp?.messages ?? []
    for (const item of page) {
      if (item && typeof item.entry_id === 'string') items.push(item)
    }
    const next = resp?.next_cursor
    if (!next || page.length === 0) return items
    cursor = next
  }
}

/** One page of `session::messages-tail`, oldest first. */
export interface TranscriptTailPage {
  items: TranscriptItem[]
  /** Older blocks exist above `items[0]`. */
  hasMore: boolean
  /**
   * The first entry on the page — the `beforeEntryId` for the next page up.
   * Absent when the page is empty.
   */
  oldestEntryId?: string
}

/**
 * One page of the active path counted in BLOCKS (a plain entry, or one whole
 * activity run with its results and observer notification entries), newest first and then
 * backwards from `beforeEntryId` (exclusive — pass the oldest entry held).
 * A page never splits a run, so a call and its result always land together.
 *
 * `untilEntryId` widens the page backwards until that entry's block is on
 * it, for a deep link into history: the server decides how far back that is,
 * and the caller does not cap it. An anchor that is not on the active path
 * rejects with `session/invalid_cursor` — the leaf moved, reload from the
 * top.
 *
 * Inside a run, only the last function-calling assistant entry, the results
 * answering its calls, and observer notification entries arrive whole; every other entry is
 * `elided` (see `TranscriptItem`). Image bytes are always left out here, as
 * `fetchTranscript` does for the chat: the chips fetch them on view.
 */
export async function fetchTranscriptTail(
  sessionId: string,
  opts: {
    limit: number
    beforeEntryId?: string
    untilEntryId?: string
    timeoutMs?: number
  },
): Promise<TranscriptTailPage> {
  const client = await getIiiClient()
  const resp = await client.call<{
    messages?: TranscriptItem[]
    has_more?: boolean
    oldest_entry_id?: string | null
  }>(
    'session::messages-tail',
    {
      session_id: sessionId,
      limit: opts.limit,
      include_custom: true,
      include_image_data: false,
      ...(opts.beforeEntryId ? { before_entry_id: opts.beforeEntryId } : {}),
      ...(opts.untilEntryId ? { until_entry_id: opts.untilEntryId } : {}),
    },
    opts.timeoutMs ? { timeoutMs: opts.timeoutMs } : undefined,
  )
  const items: TranscriptItem[] = []
  for (const item of resp?.messages ?? []) {
    if (item && typeof item.entry_id === 'string') items.push(item)
  }
  return {
    items,
    hasMore: resp?.has_more === true,
    ...(resp?.oldest_entry_id ? { oldestEntryId: resp.oldest_entry_id } : {}),
  }
}

/** Exactly one of: a span of the active path, or a list of specific ids. */
export type TranscriptRangeSelector =
  | { fromEntryId: string; toEntryId: string }
  | { entryIds: string[] }

/**
 * Whole entries (never elided) for a span of the active path or a list of
 * ids, in path order, looping `next_cursor` like `fetchTranscript`. This is
 * how the placeholders a tail page left behind get their arguments and
 * results back: "show all" on a group names the entries it holds. Rejects
 * with `session/entry_not_found` for an id nobody wrote,
 * `session/invalid_cursor` for one on another branch, and
 * `session/invalid_request` for a reversed span.
 */
export async function fetchTranscriptRange(
  sessionId: string,
  selector: TranscriptRangeSelector,
  opts?: { timeoutMs?: number },
): Promise<TranscriptItem[]> {
  const client = await getIiiClient()
  const items: TranscriptItem[] = []
  const selection =
    'entryIds' in selector
      ? { entry_ids: selector.entryIds }
      : { from_entry_id: selector.fromEntryId, to_entry_id: selector.toEntryId }
  let cursor: string | undefined
  for (;;) {
    const resp = await client.call<{
      messages?: TranscriptItem[]
      next_cursor?: string | null
    }>(
      'session::messages-range',
      {
        session_id: sessionId,
        ...selection,
        include_image_data: false,
        ...(cursor ? { cursor } : {}),
      },
      opts?.timeoutMs ? { timeoutMs: opts.timeoutMs } : undefined,
    )
    const page = resp?.messages ?? []
    for (const item of page) {
      if (item && typeof item.entry_id === 'string') items.push(item)
    }
    const next = resp?.next_cursor
    if (!next || page.length === 0) return items
    cursor = next
  }
}

/**
 * The worker predates the function. The engine answers a call to an
 * unregistered id with `function_not_found`; older engines phrased it as
 * "not registered". Paging readers fall back to the full read on this, so a
 * console shipped ahead of its session-manager keeps working.
 */
export function isMissingFunctionError(err: unknown): boolean {
  return /function_not_found|function .*not (?:found|registered)|not registered/i.test(
    errText(err),
  )
}

/**
 * The paging anchor is no longer on the active path (`session/invalid_cursor`):
 * the leaf moved under us. The only recovery is to reload from the top.
 */
export function isInvalidCursorError(err: unknown): boolean {
  return /session\/invalid_cursor|session\/entry_not_found/.test(errText(err))
}
