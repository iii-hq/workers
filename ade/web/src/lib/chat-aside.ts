import { errorCode, unwrapEnvelope } from '@iii-dev/console-ui/format'
import { createContext, type RefObject, useEffect } from 'react'
import { CHECKOUT_FLAGS, parseCheckout } from '@/lib/git-worktree'
import type { IiiClient } from '@/lib/iii-client'
import { findMentions } from '@/lib/mentions/token'
import type { MergeFacts } from '@/lib/pull-request-button'
import {
  type CheckBucket,
  type CheckCounts,
  type ChecksState,
  checksState,
  countChecks,
} from '@/lib/pull-request-checks'
import { belongsToEntry } from '@/lib/sessions/entry-mapper'
import type {
  Attachment,
  Conversation,
  FunctionCallMessage,
  Message,
} from '@/types/chat'

/**
 * Data behind the chat's side panel: which sessions are side chats, the
 * caps on long sections, links and pull requests named in the transcript,
 * and the git and GitHub reads for the Context tab. Pure parsing is
 * exported for tests; the reads go through `shell::exec` (argv `git`, as the
 * IDE does) and the optional `github` worker.
 */

/** Session metadata key naming the conversation a side chat forked from. */
export const SIDE_CHAT_KEY = 'side_chat_of'
export const SIDE_CHAT_QUESTION_KEY = 'side_chat_question'
export const SIDE_CHAT_KEEP_KEY = 'side_chat_keep'

/** A passage of a main-chat message asked about in the side chat. */
export interface SideChatQuote {
  /** The main-chat message it came from (the transcript row id). */
  messageId: string
  text: string
  /** Who wrote the message, for the card's label. */
  agent?: string
  /** Decision seeds keep the whole question and its options. */
  full?: boolean
}

/**
 * Set by a chat that has a side panel: asks about a quote in its side chat,
 * and names the messages the side chat holds quotes of. Messages read it to
 * offer "Ask in side chat" and to mark themselves; absent, they do neither.
 */
export const AskInSideChatContext = createContext<{
  ask: (quote: SideChatQuote) => void
  quotedIds: ReadonlySet<string>
  /** "Side chat" on a reply: fork at its entry (engine side chats). */
  fork?: (entryId: string) => void
  /** The side chats forked at each message, by message id: the marks. */
  marks?: ReadonlyMap<string, readonly SideChatMark[]>
  /** Open a side chat from its mark. */
  open?: (sideChatId: string) => void
} | null>(null)

/** "Sidechat from here · <title>" under the message a side chat forked at. */
export interface SideChatMark {
  id: string
  title: string
}

/**
 * Set by an engine side chat's transcript: its summary replies (entry ids)
 * and "Bring back", which hands a reply to the conversation's composer.
 */
export const SideChatRepliesContext = createContext<{
  summaries: ReadonlySet<string>
  bringBack: (text: string) => void
  /** "Bring back", or "Bring back to <title>" on a phone. */
  bringBackLabel: string
} | null>(null)

/** Set by a side chat: the quotes it sent, and the way back to their source. */
export const SideChatQuotesContext = createContext<{
  quotes: readonly SideChatQuote[]
  jump: (quote: SideChatQuote) => void
} | null>(null)

/** Session metadata key holding the quotes a side chat sent. */
export const SIDE_CHAT_QUOTES_KEY = 'side_chat_quotes'
const QUOTES_KEPT = 20

/** The quotes recorded on a side chat (malformed entries are skipped). */
export function sideChatQuotes(
  conversation: Pick<Conversation, 'sessionMetadata'> | null | undefined,
): SideChatQuote[] {
  const raw = conversation?.sessionMetadata?.[SIDE_CHAT_QUOTES_KEY]
  if (!Array.isArray(raw)) return []
  const quotes: SideChatQuote[] = []
  for (const entry of raw) {
    if (!entry || typeof entry !== 'object') continue
    const { message_id, text, agent, full } = entry as Record<string, unknown>
    if (typeof message_id !== 'string' || typeof text !== 'string') continue
    quotes.push({
      messageId: message_id,
      text,
      ...(typeof agent === 'string' ? { agent } : {}),
      ...(full === true ? { full: true } : {}),
    })
  }
  return quotes
}

/**
 * The metadata value after recording `quote`, newest last, bounded. A quote
 * already there (the engine's `open` records the one it opened with) is not
 * added twice.
 */
export function withSideChatQuote(
  quotes: readonly SideChatQuote[],
  quote: SideChatQuote,
): Record<string, string | boolean>[] {
  const known = quotes.some(
    (q) => q.messageId === quote.messageId && q.text === quote.text,
  )
  return (known ? [...quotes] : [...quotes, quote])
    .slice(-QUOTES_KEPT)
    .map((q) => ({
      message_id: q.messageId,
      text: q.text,
      ...(q.agent ? { agent: q.agent } : {}),
      ...(q.full ? { full: true } : {}),
    }))
}

/**
 * A user message the side chat sent with a quote: the quote (its card) and
 * the question under it. Matches the exact blockquote `sideChatQuote` built.
 */
export function splitQuotedMessage(
  content: string,
  quotes: readonly SideChatQuote[],
): { quote: SideChatQuote; rest: string } | null {
  for (let index = quotes.length - 1; index >= 0; index -= 1) {
    const prefix = sideChatQuote(quotes[index].text, quotes[index].full)
    if (content.startsWith(prefix)) {
      return { quote: quotes[index], rest: content.slice(prefix.length) }
    }
  }
  return null
}

/**
 * The range of `text` inside `root`'s rendered text, ignoring whitespace (a
 * selection joins blocks with newlines the DOM does not have), or null.
 */
export function findTextRange(root: Node, text: string): Range | null {
  const wanted = text.replace(/\s+/g, '')
  if (!wanted) return null
  const chars: string[] = []
  const at: Array<{ node: Text; offset: number }> = []
  const walker = root.ownerDocument?.createTreeWalker(
    root,
    NodeFilter.SHOW_TEXT,
  )
  for (let node = walker?.nextNode(); node; node = walker?.nextNode()) {
    const value = (node as Text).data
    for (let offset = 0; offset < value.length; offset += 1) {
      if (/\s/.test(value[offset])) continue
      chars.push(value[offset])
      at.push({ node: node as Text, offset })
    }
  }
  const start = chars.join('').indexOf(wanted)
  if (start < 0 || !root.ownerDocument) return null
  const first = at[start]
  const last = at[start + wanted.length - 1]
  const range = root.ownerDocument.createRange()
  range.setStart(first.node, first.offset)
  range.setEnd(last.node, last.offset + 1)
  return range
}

export function sideChatOf(
  conversation: Pick<Conversation, 'sessionMetadata'>,
): string | null {
  const value = conversation.sessionMetadata?.[SIDE_CHAT_KEY]
  return typeof value === 'string' && value !== '' ? value : null
}

export function isSideChat(
  conversation: Pick<Conversation, 'sessionMetadata'>,
): boolean {
  return sideChatOf(conversation) !== null
}

const MADE_KEY = 'iii-side-chats'

function readMade(): string[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(MADE_KEY) ?? '[]')
    return Array.isArray(ids)
      ? ids.filter((id): id is string => typeof id === 'string')
      : []
  } catch {
    return []
  }
}

function writeMade(ids: readonly string[]): void {
  try {
    if (ids.length) localStorage.setItem(MADE_KEY, JSON.stringify(ids))
    else localStorage.removeItem(MADE_KEY)
  } catch {}
}

/**
 * Side chats this browser made and has not kept or discarded yet, in
 * localStorage: they end when every ADE tab of the browser is closed (see
 * `sideChatsLeftByClosedTabs`).
 */
export const sideChatsMadeHere = {
  has(id: string): boolean {
    return readMade().includes(id)
  },
  add(id: string): void {
    const made = readMade()
    // ponytail: capped, so ids that never show up again cannot pile up.
    if (!made.includes(id)) writeMade([...made, id].slice(-50))
  },
  delete(id: string): void {
    writeMade(readMade().filter((made) => made !== id))
  },
  clear(): void {
    writeMade([])
  },
}

const TAB_KEY = 'iii-ade-tab'
const INSTANCE_LOCK = 'iii-ade-instance'
let leftByClosedTabs: Promise<string[]> | null = null

/**
 * The side chats this browser made that outlived every ADE tab, asked once
 * per tab: non-empty only in the first tab opened after all were closed,
 * which ends them as the server's list shows them (each leaves the record
 * as it ends).
 * Each tab holds a shared Web Lock the browser drops when it closes, so the
 * lock list says whether another tab is open; a reload keeps the tab's
 * sessionStorage, so it is no new start. Nothing can be deleted reliably
 * while a tab closes, hence at the next start.
 */
export function sideChatsLeftByClosedTabs(): Promise<string[]> {
  leftByClosedTabs ??= (async () => {
    let reloaded = true
    try {
      reloaded = sessionStorage.getItem(TAB_KEY) !== null
      sessionStorage.setItem(TAB_KEY, '1')
    } catch {}
    const locks = typeof navigator === 'undefined' ? undefined : navigator.locks
    if (!locks) return []
    const { held = [] } = await locks.query()
    const others = held.some((lock) => lock.name === INSTANCE_LOCK)
    void locks.request(
      INSTANCE_LOCK,
      { mode: 'shared' },
      () => new Promise<void>(() => {}),
    )
    return reloaded || others ? [] : readMade()
  })().catch(() => [])
  return leftByClosedTabs
}

const ending = new Set<string>()

/** Delete a side chat once per tab, whichever panel asks first. */
export function endSideChat(
  id: string,
  remove: (id: string) => Promise<void>,
): void {
  if (ending.has(id)) return
  ending.add(id)
  sideChatsMadeHere.delete(id)
  void remove(id).catch(() => {
    ending.delete(id)
  })
}

/** How many of this tab's chat panels show each conversation. */
const displayedHere = new Map<string, number>()
/** Release of the shared lock that tells other tabs this one shows an id. */
const shownLocks = new Map<string, () => void>()
const SHOWN_LOCK = 'iii-ade-shown:'

/**
 * Count `id` as shown by one more panel; the returned function undoes it.
 * While any panel of the tab shows it, the tab holds a shared Web Lock on
 * it, which other tabs read (see `shownInAnyTab`) and the browser drops if
 * the tab dies.
 */
export function markDisplayed(id: string): () => void {
  displayedHere.set(id, (displayedHere.get(id) ?? 0) + 1)
  const locks = typeof navigator === 'undefined' ? undefined : navigator.locks
  if (locks && !shownLocks.has(id)) {
    let release: () => void = () => {}
    shownLocks.set(id, () => release())
    void locks
      .request(
        `${SHOWN_LOCK}${id}`,
        { mode: 'shared' },
        () =>
          new Promise<void>((resolve) => {
            release = resolve
          }),
      )
      .catch(() => {})
  }
  return () => {
    const left = (displayedHere.get(id) ?? 1) - 1
    if (left > 0) {
      displayedHere.set(id, left)
      return
    }
    displayedHere.delete(id)
    shownLocks.get(id)?.()
    shownLocks.delete(id)
  }
}

/** The ids some ADE tab of this browser shows now, this one included. */
export async function shownInAnyTab(): Promise<Set<string>> {
  const shown = new Set(displayedHere.keys())
  const locks = typeof navigator === 'undefined' ? undefined : navigator.locks
  if (!locks) return shown
  const { held = [] } = await locks.query().catch(() => ({ held: [] }))
  for (const lock of held) {
    if (lock.name?.startsWith(SHOWN_LOCK)) {
      shown.add(lock.name.slice(SHOWN_LOCK.length))
    }
  }
  return shown
}

/** Whether a panel of this tab still shows `id`. */
export function isDisplayedHere(id: string): boolean {
  return displayedHere.has(id)
}

/**
 * Keys the harness writes on a spawned session. A fork copies them, and a
 * side chat must not keep them: deleting it would then notify the parent
 * (starting a turn of the orchestrator), and its approvals would route to the parent.
 */
const SPAWN_LINK_KEYS = [
  'parent_session_id',
  'parent_turn_id',
  'function_call_id',
  'parent_function_call_id',
  'depth',
  'spawned_by',
  'root_session_id',
]

/** Session metadata key naming the fork's copy of the entry it was cut at. */
export const SIDE_CHAT_FROM_KEY = 'side_chat_from'

/**
 * The fork's metadata as a side chat of `mainId`: tagged, unlinked from any
 * parent, and anchored on `fromEntry`, its last copied entry.
 */
export function sideChatMetadata(
  source: Record<string, unknown> | undefined,
  mainId: string,
  fromEntry?: string,
): Record<string, unknown> {
  const metadata: Record<string, unknown> = { ...(source ?? {}) }
  for (const key of SPAWN_LINK_KEYS) delete metadata[key]
  metadata[SIDE_CHAT_KEY] = mainId
  if (fromEntry) metadata[SIDE_CHAT_FROM_KEY] = fromEntry
  else delete metadata[SIDE_CHAT_FROM_KEY]
  return metadata
}

export function sideChatFrom(
  conversation: Pick<Conversation, 'sessionMetadata'> | null | undefined,
): string | null {
  const value = conversation?.sessionMetadata?.[SIDE_CHAT_FROM_KEY]
  return typeof value === 'string' && value !== '' ? value : null
}

/**
 * Where to cut a side chat: the last user or assistant entry of a
 * `session::messages-tail` page. Its copy is the fork's last entry, and a
 * spoken row always renders, so the side chat can anchor on it.
 */
export function lastSpokenEntry(
  items: readonly { entry_id: string; message?: { role?: string } }[],
): string | null {
  for (let index = items.length - 1; index >= 0; index -= 1) {
    const role = items[index].message?.role
    if (role === 'user' || role === 'assistant') return items[index].entry_id
  }
  return null
}

/** Conversations to list: no side chats, and nothing spawned inside one. */
export function hideSideChats<T extends Conversation>(
  conversations: readonly T[],
): T[] {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  const hidden = (conversation: T): boolean => {
    const seen = new Set<string>()
    let current: T | undefined = conversation
    while (current && !seen.has(current.id)) {
      if (
        isSideChat(current) &&
        current.sessionMetadata?.[SIDE_CHAT_KEEP_KEY] !== true
      )
        return true
      seen.add(current.id)
      current = current.parentId ? byId.get(current.parentId) : undefined
    }
    return false
  }
  return conversations.filter((c) => !hidden(c))
}

/**
 * The text selected inside one transcript row under `root`, as a side chat
 * quote with where it sits on screen; null for no selection, a selection
 * spanning rows, or one outside the transcript (the composer, a dialog).
 */
export function selectionQuote(
  root: HTMLElement | null,
  messages: readonly Message[],
  agentName?: string,
): { quote: SideChatQuote; rect: DOMRect } | null {
  const selection = root?.ownerDocument.getSelection()
  if (!root || !selection || selection.isCollapsed || !selection.rangeCount) {
    return null
  }
  const text = selection.toString()
  if (!text.trim()) return null
  const range = selection.getRangeAt(0)
  const rowOf = (node: Node) =>
    (node instanceof Element ? node : node.parentElement)?.closest(
      '[data-message-row]',
    ) ?? null
  const row = rowOf(range.startContainer)
  if (!row || row !== rowOf(range.endContainer) || !root.contains(row)) {
    return null
  }
  // A row that took in a notification names both: `"<message> <notice>"`.
  const ids = (row.getAttribute('data-message-row') ?? '').split(/\s+/)
  const source = messages.find((message) => ids.includes(message.id))
  const messageId = source?.id ?? ids[0] ?? ''
  return {
    quote: {
      messageId,
      text,
      agent:
        source?.role === 'assistant' ? source.agent || agentName : undefined,
    },
    rect: range.getBoundingClientRect(),
  }
}

const QUOTE_HIGHLIGHT = 'side-chat-quote'

/**
 * Mark each quoted passage inside its message row under `root`, through the
 * CSS Custom Highlight API: no DOM is touched, so React and the markdown
 * renderer never see it. Without the API the message's own marker remains.
 * `version` re-runs the search when the transcript re-renders.
 */
export function useQuoteHighlights(
  rootRef: RefObject<HTMLElement | null>,
  quotes: readonly SideChatQuote[],
  version: unknown,
): void {
  // biome-ignore lint/correctness/useExhaustiveDependencies: version is a re-run token for a re-rendered transcript
  useEffect(() => {
    const root = rootRef.current
    if (
      !root ||
      quotes.length === 0 ||
      typeof Highlight === 'undefined' ||
      typeof CSS === 'undefined' ||
      !CSS.highlights
    ) {
      return
    }
    let highlight = CSS.highlights.get(QUOTE_HIGHLIGHT)
    if (!highlight) {
      highlight = new Highlight()
      CSS.highlights.set(QUOTE_HIGHLIGHT, highlight)
    }
    let added: Range[] = []
    const clear = () => {
      for (const range of added) highlight?.delete(range)
      added = []
    }
    const apply = () => {
      clear()
      for (const quote of quotes) {
        const row = root.querySelector(
          `[data-message-row="${CSS.escape(quote.messageId)}"]`,
        )
        const range = row ? findTextRange(row, quote.text) : null
        if (!range) continue
        highlight?.add(range)
        added.push(range)
      }
    }
    apply()
    // Rows come and go with the transcript's window, with no re-render here.
    const stack = root.querySelector('.chat-message-stack')
    const observer = stack ? new MutationObserver(apply) : null
    if (stack) observer?.observe(stack, { childList: true })
    return () => {
      observer?.disconnect()
      clear()
    }
  }, [rootRef, quotes, version])
}

/**
 * The side chats still attached to `mainId`, newest first (by when they were
 * made; the client-side fork shows the first one).
 */
export function findSideChat(
  conversations: readonly Conversation[],
  mainId: string,
): Conversation[] {
  // A decision side chat (`side_chat_question`) belongs to its decision,
  // not to the conversation's Sidechats.
  return conversations
    .filter(
      (conversation) =>
        sideChatOf(conversation) === mainId &&
        !(SIDE_CHAT_QUESTION_KEY in (conversation.sessionMetadata ?? {})),
    )
    .sort((a, b) => (b.createdAt ?? 0) - (a.createdAt ?? 0))
}

/** Session metadata key: the lock the engine shows for display (§0.4). */
export const SIDE_CHAT_LOCK_KEY = 'side_chat_lock'
/** Session metadata key: the conversation's entry and copied count (D79). */
export const SIDE_CHAT_FORK_POINT_KEY = 'side_chat_fork_point'
/** Session metadata key: entry ids of the summary replies, newest last. */
export const SIDE_CHAT_SUMMARIES_KEY = 'side_chat_summaries'

/** The fixed prompt `harness::side-chat::summarize` sends (§2.2). */
export const SIDE_CHAT_SUMMARY_PROMPT =
  'Summarize what we concluded in this side conversation for the main conversation, in at most five short lines. Plain text, no preamble.'

/** What a tap on the locked model label says (§2.3.2). */
export const SIDE_CHAT_LOCK_HINT =
  "A side chat keeps its conversation's model and effort, to reuse its cache."

/** The model, provider and effort a side chat runs on (`side_chat_lock`). */
export interface SideChatLock {
  model: string
  provider?: string
  thinkingLevel?: string
  account?: string
}

function metaRecord(
  conversation: Pick<Conversation, 'sessionMetadata'> | null | undefined,
  key: string,
): Record<string, unknown> | null {
  const value = conversation?.sessionMetadata?.[key]
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null
}

function nonEmpty(value: unknown): string | undefined {
  return typeof value === 'string' && value !== '' ? value : undefined
}

/** The side chat's lock, as the engine wrote it for display; null before. */
export function sideChatLock(
  conversation: Pick<Conversation, 'sessionMetadata'> | null | undefined,
): SideChatLock | null {
  const lock = metaRecord(conversation, SIDE_CHAT_LOCK_KEY)
  const model = nonEmpty(lock?.model)
  if (!lock || !model) return null
  const provider = nonEmpty(lock.provider)
  const thinkingLevel = nonEmpty(lock.thinking_level)
  const account = nonEmpty(lock.account)
  return {
    model,
    ...(provider ? { provider } : {}),
    ...(thinkingLevel ? { thinkingLevel } : {}),
    ...(account ? { account } : {}),
  }
}

/** Where in its conversation the side chat was forked (D79). */
export function sideChatForkPoint(
  conversation: Pick<Conversation, 'sessionMetadata'> | null | undefined,
): { entryId: string; messageCount?: number } | null {
  const point = metaRecord(conversation, SIDE_CHAT_FORK_POINT_KEY)
  const entryId = nonEmpty(point?.entry_id)
  if (!point || !entryId) return null
  const count = point.message_count
  return {
    entryId,
    ...(typeof count === 'number' && Number.isFinite(count)
      ? { messageCount: count }
      : {}),
  }
}

/** The entry ids of the side chat's summary replies (`side_chat_summaries`). */
export function sideChatSummaries(
  conversation: Pick<Conversation, 'sessionMetadata'> | null | undefined,
): string[] {
  const raw = conversation?.sessionMetadata?.[SIDE_CHAT_SUMMARIES_KEY]
  return Array.isArray(raw)
    ? raw.filter((id): id is string => typeof id === 'string' && id !== '')
    : []
}

/** Whether a user message is the summary prompt (drawn as one line). */
export function isSummaryPrompt(content: string): boolean {
  return content.trim() === SIDE_CHAT_SUMMARY_PROMPT
}

/** What "Bring back" adds to the conversation's draft (§2.3.2). */
export function bringBackBlock(title: string, reply: string): string {
  return `From side chat “${title}”:\n\n${reply.trim()}`
}

/** The draft with `block` after it, past a blank line when it has text. */
export function appendToDraft(
  draft: string | null | undefined,
  block: string,
): string {
  const kept = (draft ?? '').trimEnd()
  return kept.trim() ? `${kept}\n\n${block}` : block
}

/** One row of the pane's Sidechats section. */
export interface SideChatRow {
  id: string
  title: string
  /** Its own messages, after the fork; null while unknown. */
  messageCount: number | null
  createdAt: number
  updatedAt: number
  /** The conversation's entry it was forked at. */
  fromEntryId?: string
  running: boolean
}

/** The engine's row, as `harness::context-items` lists it (D81). */
export interface SideChatItem {
  session_id: string
  title: string
  message_count: number
  created_at_ms: number
  updated_at_ms: number
  from_entry_id?: string
  running: boolean
}

/**
 * The Sidechats section's rows: the engine's list, kept live by the session
 * list this tab holds (title, a running turn, the last activity), plus the
 * ones the list has that the engine has not listed yet (just opened). A
 * side chat kept as a conversation, or being deleted (`hidden`), is left
 * out. Most recently active first.
 */
export function sideChatRows(
  items: readonly SideChatItem[] | null | undefined,
  conversations: readonly Conversation[],
  mainId: string,
  hidden: ReadonlySet<string> = new Set(),
): SideChatRow[] {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  const rows = new Map<string, SideChatRow>()
  for (const item of items ?? []) {
    if (hidden.has(item.session_id)) continue
    const live = byId.get(item.session_id)
    if (live && sideChatOf(live) !== mainId) continue
    rows.set(item.session_id, {
      id: item.session_id,
      title: live?.title || item.title,
      messageCount: item.message_count,
      createdAt: item.created_at_ms,
      updatedAt: Math.max(item.updated_at_ms, live?.updatedAt ?? 0),
      ...(item.from_entry_id ? { fromEntryId: item.from_entry_id } : {}),
      running: item.running || live?.status === 'working',
    })
  }
  for (const conversation of findSideChat(conversations, mainId)) {
    if (rows.has(conversation.id) || hidden.has(conversation.id)) continue
    const point = sideChatForkPoint(conversation)
    const own =
      conversation.hydrated !== false
        ? sideChatMessages(
            conversation.messages,
            conversation.createdAt ?? 0,
            sideChatFrom(conversation),
          ).filter((m) => m.role === 'user' || m.role === 'assistant').length
        : null
    rows.set(conversation.id, {
      id: conversation.id,
      title: conversation.title,
      messageCount: own,
      createdAt: conversation.createdAt ?? 0,
      updatedAt: conversation.updatedAt,
      ...(point ? { fromEntryId: point.entryId } : {}),
      running: conversation.status === 'working',
    })
  }
  return [...rows.values()].sort((a, b) => b.updatedAt - a.updatedAt)
}

/** "6 messages · 10m": what was said in the side chat, and when last. */
export function sideChatRowMeta(
  row: Pick<SideChatRow, 'messageCount' | 'updatedAt'>,
  age: (at: number) => string,
): string {
  const when = age(row.updatedAt)
  if (row.messageCount === null) return when
  const count = `${row.messageCount} ${row.messageCount === 1 ? 'message' : 'messages'}`
  return `${count} · ${when}`
}

/**
 * The side chat's own messages: what comes after `fromEntry`, the copy of
 * the entry the fork was cut at. Copied history renders before it, notes and
 * markers included: a transcript page gives those no time of their own (they
 * are stamped at load), so a time filter alone lets them through. With no
 * anchor in the loaded window (the side chat outgrew it, or a fork from
 * before anchors), fall back to the fork time, which every echoed message
 * carries.
 */
export function sideChatMessages(
  messages: readonly Message[],
  since: number,
  fromEntry?: string | null,
): Message[] {
  if (fromEntry) {
    for (let index = messages.length - 1; index >= 0; index -= 1) {
      if (belongsToEntry(messages[index].id, fromEntry)) {
        return messages.slice(index + 1)
      }
    }
  }
  return messages.filter((message) => message.createdAt >= since)
}

const QUOTE_LIMIT = 600

/** A markdown blockquote of `text`, ready for a question under it. */
export function sideChatQuote(text: string, full = false): string {
  const trimmed = text.trim()
  const cut =
    !full && trimmed.length > QUOTE_LIMIT
      ? `${trimmed.slice(0, QUOTE_LIMIT).trimEnd()}…`
      : trimmed
  const quoted = cut
    .split('\n')
    .map((line) => `> ${line}`.trimEnd())
    .join('\n')
  return `${quoted}\n\n`
}

/**
 * The rows a section shows: `cap` of them, or all when expanded, or when the
 * only row left would be the one a "Show 1 more" button would cost.
 */
export function capRows<T>(
  rows: readonly T[],
  cap: number,
  expanded: boolean,
): { shown: readonly T[]; hidden: number } {
  if (expanded || rows.length <= cap + 1) return { shown: rows, hidden: 0 }
  return { shown: rows.slice(0, cap), hidden: rows.length - cap }
}

export interface PullRequestRef {
  /** `owner/name`. */
  repo: string
  number: number
  url: string
}

export interface ChatLink {
  url: string
  host: string
  /** The path without its leading slash, or the host for a bare origin. */
  label: string
}

const PR_URL = /^https:\/\/github\.com\/([\w.-]+\/[\w.-]+)\/pull\/(\d+)/
const URL_IN_TEXT = /https?:\/\/[^\s<>()[\]{}"'`|\\]+/g
const TRAILING_PUNCTUATION = /[.,;:!?*_~]+$/

export function parsePullRequestUrl(url: string): PullRequestRef | null {
  const match = PR_URL.exec(url)
  if (!match) return null
  const number = Number(match[2])
  if (!Number.isSafeInteger(number)) return null
  // GitHub names are case-insensitive; one spelling keeps one row.
  const repo = match[1].toLowerCase()
  return { repo, number, url: `https://github.com/${repo}/pull/${number}` }
}

function decodePath(path: string): string {
  try {
    return decodeURIComponent(path)
  } catch {
    // `%s` in a format string is not an escape; show the path as written.
    return path
  }
}

/** URLs found in one message, cached by message: a stream only rescans its own. */
const urlsByMessage = new WeakMap<Message, string[]>()

function messageUrls(message: Message): string[] {
  const cached = urlsByMessage.get(message)
  if (cached) return cached
  const urls = (messageText(message).match(URL_IN_TEXT) ?? []).map((raw) =>
    raw.replace(TRAILING_PUNCTUATION, ''),
  )
  urlsByMessage.set(message, urls)
  return urls
}

function messageText(message: Message): string {
  if (message.role === 'user' || message.role === 'assistant') {
    return message.content
  }
  // A PR the agent opened is in the call's result, not in its prose.
  if (
    message.role === 'function-call' &&
    message.functionId === 'github::pr::create'
  ) {
    try {
      return JSON.stringify(message.output ?? '')
    } catch {
      return ''
    }
  }
  return ''
}

/** URLs the conversation names, newest first: pull requests apart from the rest. */
export function collectChatLinks(messages: readonly Message[]): {
  links: ChatLink[]
  pullRequests: PullRequestRef[]
} {
  const links: ChatLink[] = []
  const pullRequests: PullRequestRef[] = []
  const seen = new Set<string>()
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    for (const url of messageUrls(messages[index])) {
      const pr = parsePullRequestUrl(url)
      const key = pr ? `${pr.repo}#${pr.number}` : url
      if (seen.has(key)) continue
      seen.add(key)
      if (pr) {
        pullRequests.push(pr)
        continue
      }
      let parsed: URL
      try {
        parsed = new URL(url)
      } catch {
        continue
      }
      const path = decodePath(parsed.pathname).replace(/^\/+|\/+$/g, '')
      links.push({ url, host: parsed.host, label: path || parsed.host })
    }
  }
  return { links, pullRequests }
}

export interface GitSummary {
  branch: string | null
  /** Commits ahead of the upstream; 0 without one. */
  ahead: number
  /** Files `git status` lists, untracked included. */
  changed: number
  /** Lines added and removed against HEAD (tracked files). */
  added: number
  removed: number
  /** `owner/name` of the GitHub `origin`, when there is one. */
  repo: string | null
  /** The repository's top folder: the key two folders of one repository share. */
  root: string | null
  /** The main checkout, when the folder is in a linked worktree of it. */
  worktreeOf: string | null
  /** Each file `git status` lists, with what happened to it. */
  files: GitFileChange[]
}

/** What happened to a file since HEAD, as the Context panel words it. */
export type GitFileStatus = 'created' | 'modified' | 'deleted' | 'renamed'

export interface GitFileChange {
  /** Relative to the repository's top folder. */
  path: string
  /** A rename's old path. */
  from?: string
  status: GitFileStatus
  /** Lines against HEAD; null for an untracked or binary file. */
  added: number | null
  removed: number | null
}

/** A path as porcelain prints it: quoted (C-style) when it has odd characters. */
function unquotePath(path: string): string {
  if (!(path.startsWith('"') && path.endsWith('"'))) return path
  try {
    return JSON.parse(path) as string
  } catch {
    return path.slice(1, -1)
  }
}

/** The file lines of `git status --porcelain=v1` (no `## ` header). */
export function parseStatusFiles(lines: readonly string[]): GitFileChange[] {
  const files: GitFileChange[] = []
  for (const line of lines) {
    if (line.length < 4 || line.startsWith('## ')) continue
    const code = line.slice(0, 2)
    const rest = line.slice(3)
    const arrow = rest.indexOf(' -> ')
    const path = unquotePath(arrow === -1 ? rest : rest.slice(arrow + 4))
    const from = arrow === -1 ? undefined : unquotePath(rest.slice(0, arrow))
    const status: GitFileStatus =
      code === '??' || code.includes('A')
        ? 'created'
        : code.includes('D')
          ? 'deleted'
          : code.includes('R') || code.includes('C')
            ? 'renamed'
            : 'modified'
    files.push({
      path,
      ...(from ? { from } : {}),
      status,
      added: null,
      removed: null,
    })
  }
  return files
}

/** `git diff --numstat` per path; a rename's line (`a => b`) is skipped. */
export function parseNumstatFiles(
  stdout: string,
): Map<string, { added: number; removed: number }> {
  const byPath = new Map<string, { added: number; removed: number }>()
  for (const line of stdout.split('\n')) {
    const [plus, minus, ...pathParts] = line.split('\t')
    const path = pathParts.join('\t')
    if (!path || path.includes(' => ')) continue
    if (!/^\d+$/.test(plus ?? '') || !/^\d+$/.test(minus ?? '')) continue
    byPath.set(path, { added: Number(plus), removed: Number(minus) })
  }
  return byPath
}

/** Branch and ahead count from `git status --branch`'s `## ` header. */
export function parseStatusHeader(header: string): {
  branch: string | null
  ahead: number
} {
  const body = header.replace(/^## /, '')
  if (body.startsWith('HEAD (no branch)')) return { branch: null, ahead: 0 }
  const name = body
    .replace(/^(No commits yet|Initial commit) on /, '')
    .split(/\.\.\.| /)[0]
  const ahead = /\[ahead (\d+)/.exec(body)
  return { branch: name || null, ahead: ahead ? Number(ahead[1]) : 0 }
}

export function parseNumstat(stdout: string): {
  added: number
  removed: number
} {
  let added = 0
  let removed = 0
  for (const line of stdout.split('\n')) {
    const [plus, minus] = line.split('\t')
    // Binary files report `-`; they change no lines.
    if (/^\d+$/.test(plus ?? '')) added += Number(plus)
    if (/^\d+$/.test(minus ?? '')) removed += Number(minus)
  }
  return { added, removed }
}

interface ExecResult {
  exit_code: number | null
  stdout: string
}

type Call = IiiClient['call']

/** `owner/name` of the folder's repository on GitHub. The `ide` worker says
 *  which it is, so the page never has the remote's own address; an older one
 *  can't, and then no repository is shown. */
async function githubRepository(
  call: Call,
  cwd: string,
): Promise<string | null> {
  const origin = await call<{
    repository: string | null
    host?: string | null
  }>('shell::scm::repository', { path: cwd }, { timeoutMs: 5_000 })
  return origin.host === 'github.com'
    ? (origin.repository?.toLowerCase() ?? null)
    : null
}

/** One read of the folder's git state; `null` when it is not a repository. */
export async function readGitSummary(
  call: Call,
  cwd: string,
): Promise<GitSummary | null> {
  const git = (args: string[]) =>
    call<ExecResult>('shell::exec', {
      command: 'git',
      // fsmonitor off: a repository's own config must not run a hook here.
      args: ['--no-optional-locks', '-c', 'core.fsmonitor=false', ...args],
      cwd,
      timeout_ms: 15_000,
    })
  const [status, diff, repo, top] = await Promise.allSettled([
    // Files one by one, as the IDE's Source control (where the row leads)
    // counts them.
    git(['status', '--porcelain=v1', '--branch', '--untracked-files=all']),
    git(['diff', 'HEAD', '--numstat']),
    githubRepository(call, cwd),
    git(['rev-parse', ...CHECKOUT_FLAGS]),
  ])
  if (status.status !== 'fulfilled' || status.value.exit_code !== 0) return null
  const lines = status.value.stdout.split('\n').filter(Boolean)
  const header = lines[0]?.startsWith('## ') ? lines[0] : ''
  const { branch, ahead } = parseStatusHeader(header)
  const diffOut =
    diff.status === 'fulfilled' && diff.value.exit_code === 0
      ? diff.value.stdout
      : ''
  const lineCounts = parseNumstat(diffOut)
  const perFile = parseNumstatFiles(diffOut)
  const files = parseStatusFiles(lines).map((file) => {
    const counts = perFile.get(file.path)
    return counts ? { ...file, ...counts } : file
  })
  return {
    branch,
    ahead,
    changed: lines.length - (header ? 1 : 0),
    ...lineCounts,
    repo: repo.status === 'fulfilled' ? repo.value : null,
    ...parseCheckout(
      top.status === 'fulfilled' && top.value?.exit_code === 0
        ? top.value.stdout
        : '',
    ),
    files,
  }
}

export type PullRequestState = 'open' | 'draft' | 'merged' | 'closed'

export interface PullRequestRow extends PullRequestRef {
  title: string
  state: PullRequestState
  checks: ChecksState | null
  /** How many checks run, passed and failed; null when they were not read. */
  counts: CheckCounts | null
  /** False when the last read asked for the checks and got no answer: what is
   * shown may be old. */
  checksRead?: false
  /** Nobody answers for the checks any more: these are the last known. */
  checksOld?: true
  /** Which read of the list this is from, and a later one without an answer
   * (`use-read-on-open` counts them). */
  readAt?: number
  failedAt?: number
  /** A newer read is under way or got no answer, and then why. */
  isOld?: true
  problem?: string
  additions: number | null
  deletions: number | null
  /** GitHub merges it once its checks pass. */
  autoMerge: boolean
  headRefName: string | null
  /** Its branch is in another repository, a fork, whatever its name. */
  isFork?: true
  /** How it stands for a merge; absent when nobody read it. */
  merge?: MergeFacts
  /** Named in the conversation rather than found by the branch. */
  mentioned: boolean
}

export interface GhPullRequest {
  number: number
  title: string
  url: string
  state: string
  isDraft?: boolean
  headRefName?: string
  additions?: number
  deletions?: number
  autoMergeRequest?: unknown
  mergeable?: string
  mergeStateStatus?: string
  reviewDecision?: string
  baseRefName?: string
  headRefOid?: string
  isCrossRepository?: boolean
}

/**
 * Branches whose `head:` search only finds strangers' PRs (forks opened from
 * their own default branch). ponytail: a name list; read `origin/HEAD` if a
 * repository's default is something else.
 */
const DEFAULT_BRANCHES = new Set(['main', 'master'])

export function isDefaultBranch(branch: string): boolean {
  return DEFAULT_BRANCHES.has(branch)
}

export function prState(pr: GhPullRequest): PullRequestState {
  const state = pr.state.toUpperCase()
  if (state === 'MERGED') return 'merged'
  if (state === 'CLOSED') return 'closed'
  return pr.isDraft ? 'draft' : 'open'
}

/** One word for a PR's checks, from `gh pr checks`' buckets. */
export function summarizeChecks(
  checks: readonly CheckBucket[],
): ChecksState | null {
  return checks.length === 0 ? null : checksState(countChecks(checks))
}

const MENTIONED_PR_LIMIT = 3

/** `gh` run somewhere; null when it could not run at all. */
export type GhRunner = (
  args: string[],
) => Promise<{ exitCode: number | null; stdout: string; stderr: string } | null>

interface GhOutcome {
  exit_code?: number | null
  stdout?: string
  stderr?: string
}

/**
 * What a failed call to run `gh` came to. Where the function or `gh` itself
 * isn't there, nothing ran. Any other failure, the SDK's timeout above all, can
 * come after GitHub has done it: that is cut off, not refused.
 */
const failedCall = (
  error: unknown,
): (GhOutcome & { value?: undefined }) | null =>
  ['function_not_found', 'gh_not_found'].includes(
    errorCode(error)?.toLowerCase() ?? '',
  )
    ? null
    : { exit_code: null }

/** `gh` through the optional `github` worker (`github::exec`). */
export function githubWorkerGh(call: Call): GhRunner {
  return async (args) => {
    const out = await call<GhOutcome & { value?: GhOutcome }>('github::exec', {
      args,
      timeout_ms: 20_000,
    }).catch(failedCall)
    const outcome = out?.value ?? out
    return outcome
      ? {
          exitCode: outcome.exit_code ?? null,
          stdout: outcome.stdout ?? '',
          stderr: outcome.stderr ?? '',
        }
      : null
  }
}

/**
 * `gh` in the folder over `shell::exec`, for a stack without the `github`
 * worker; `gh` keeps its own login.
 */
export function folderGh(call: Call, cwd: string): GhRunner {
  return async (args) => {
    const out = await call<GhOutcome>('shell::exec', {
      command: 'gh',
      args,
      cwd,
      timeout_ms: 20_000,
    }).catch(failedCall)
    return out
      ? {
          exitCode: out.exit_code ?? null,
          stdout: out.stdout ?? '',
          stderr: out.stderr ?? '',
        }
      : null
  }
}

/** Where pull requests are read. */
export interface PullRequestSource {
  list(repo: string, branch: string): Promise<GhPullRequest[] | null>
  view(repo: string, number: number): Promise<GhPullRequest | null>
  checks(repo: string, number: number): Promise<CheckBucket[] | null>
}

const PR_FIELDS =
  'number,title,url,state,isDraft,headRefName,additions,deletions,autoMergeRequest,mergeable,mergeStateStatus,reviewDecision,baseRefName,headRefOid,isCrossRepository'

/**
 * Pull requests read with `gh`, through either runner. A failure (no `gh`,
 * no login) reads as no pull requests.
 */
export function ghSource(gh: GhRunner): PullRequestSource {
  const parsed = <T>(out: Awaited<ReturnType<GhRunner>>): T | null => {
    // `gh pr checks` exits 1 or 8 on failing or pending checks: the JSON on
    // stdout is the answer either way.
    if (!out?.stdout.trim()) return null
    try {
      return JSON.parse(out.stdout) as T
    } catch {
      return null
    }
  }
  const json = async <T>(args: string[]) => parsed<T>(await gh(args))
  return {
    list: (repo, branch) =>
      json<GhPullRequest[]>([
        'pr',
        'list',
        '-R',
        repo,
        '--head',
        branch,
        '--state',
        'all',
        '--limit',
        '5',
        '--json',
        PR_FIELDS,
      ]),
    view: (repo, number) =>
      json<GhPullRequest>([
        'pr',
        'view',
        String(number),
        '-R',
        repo,
        '--json',
        PR_FIELDS,
      ]),
    checks: async (repo, number) => {
      const out = await gh([
        'pr',
        'checks',
        String(number),
        '-R',
        repo,
        '--json',
        'bucket',
      ])
      // Without any check `gh` fails and says so: that is an answer.
      if (/no checks reported/i.test(out?.stderr ?? '')) return []
      return parsed<CheckBucket[]>(out)
    },
  }
}

/** Actions that ask nothing first. Merging does: `lib/merge-when-ready`. */
export type PullRequestAction = 'cancel-merge-when-ready' | 'draft' | 'ready'

/** The `gh` argv of an action on a PR. */
export function pullRequestCommand(
  pr: PullRequestRef,
  action: PullRequestAction,
): string[] {
  const target = [String(pr.number), '-R', pr.repo]
  switch (action) {
    case 'cancel-merge-when-ready':
      return ['pr', 'merge', ...target, '--disable-auto']
    case 'draft':
      return ['pr', 'ready', ...target, '--undo']
    case 'ready':
      return ['pr', 'ready', ...target]
  }
}

/** Run an action on a PR; its error text, or null when it went through. */
export const runPullRequestAction = (
  gh: GhRunner,
  pr: PullRequestRef,
  action: PullRequestAction,
): Promise<string | null> => runGh(gh, pullRequestCommand(pr, action))

/** `gh` was cut off before it was done: nobody refused anything. */
export const NO_ANSWER =
  "GitHub didn't answer in time. It may have gone through."

/** GitHub took a merge, and the pull request is still open. */
export const NOT_YET =
  'GitHub took it, but it is still open. It may be waiting in a merge queue: look on GitHub.'

/** Run `gh` for its effect; its error text, or null when it went through. */
export async function runGh(
  gh: GhRunner,
  args: string[],
): Promise<string | null> {
  const out = await gh(args)
  if (!out) return 'gh could not run.'
  if (out.exitCode === 0) return null
  if (out.exitCode === null) return NO_ANSWER
  return out.stderr.trim() || out.stdout.trim() || 'gh failed.'
}

/** What a merge needs to know of a pull request. */
export type PullRequestStanding = Pick<
  PullRequestRow,
  'state' | 'autoMerge' | 'headRefName' | 'isFork' | 'merge'
>

function standing(pr: GhPullRequest): PullRequestStanding {
  return {
    state: prState(pr),
    autoMerge: Boolean(pr.autoMergeRequest),
    headRefName: pr.headRefName ?? null,
    ...(pr.isCrossRepository ? { isFork: true } : {}),
    ...(pr.mergeable && pr.headRefOid
      ? {
          merge: {
            mergeable: pr.mergeable,
            status: pr.mergeStateStatus ?? '',
            review: pr.reviewDecision ?? '',
            base: pr.baseRefName ?? '',
            head: pr.headRefOid,
          },
        }
      : {}),
  }
}

/** One pull request as GitHub has it now, or why nobody can say. */
export async function readPullRequest(
  gh: GhRunner,
  pr: PullRequestRef,
): Promise<PullRequestStanding | { problem: string }> {
  const out = await gh([
    'pr',
    'view',
    String(pr.number),
    '-R',
    pr.repo,
    '--json',
    PR_FIELDS,
  ])
  try {
    const now = JSON.parse(out?.stdout ?? '') as GhPullRequest
    if (now.state) return standing(now)
  } catch {
    // `gh` says why, in its own words.
  }
  const why = out ? out.stderr.trim().split('\n')[0] : 'gh could not run.'
  return { problem: why || 'GitHub gave no answer.' }
}

/** Session metadata key: the PRs this chat's panel no longer lists. */
export const DISMISSED_PRS_KEY = 'context_dismissed_prs'

export function pullRequestKey(pr: PullRequestRef): string {
  return `${pr.repo.toLowerCase()}#${pr.number}`
}

export function dismissedPullRequests(
  conversation: Pick<Conversation, 'sessionMetadata'> | null | undefined,
): string[] {
  const list = conversation?.sessionMetadata?.[DISMISSED_PRS_KEY]
  return Array.isArray(list)
    ? list.filter((key): key is string => typeof key === 'string')
    : []
}

/** What the agent is asked to open a pull request for the folder's branch. */
export function createPullRequestPrompt(opts: {
  folder: string
  branch: string
  repo: string
}): string {
  return `Commit the changes in ${opts.folder} on \`${opts.branch}\`, push the branch to ${opts.repo} and open a pull request for it. Write the title and the description from what changed.`
}

export const isOver = ({ state }: Pick<PullRequestRow, 'state'>) =>
  state === 'merged' || state === 'closed'

/** What one that is over no longer has. */
export const OVER = {
  autoMerge: false,
  checks: null,
  counts: null,
  checksRead: undefined,
  checksOld: undefined,
} as const

/** A row whose read got no answer. One that is over stays over. */
export const keptRow = (row: PullRequestRow, failedAt: number) =>
  isOver(row) ? row : { ...row, checksRead: false as const, failedAt }

/**
 * The rows, with what the engine knows: a merge is final, and one it saw
 * closed counts where the last read got no answer. `at` numbers this like a
 * read. The engine forgets it when it can't read either, so it is kept here.
 */
export function overByNow(
  rows: PullRequestRow[],
  engine: readonly PullRequestRow[],
  at: number,
): PullRequestRow[] {
  const states = new Map(engine.map((row) => [pullRequestKey(row), row.state]))
  const next = rows.map((row) => {
    const state = states.get(pullRequestKey(row))
    // One that was closed can be reopened and merged; a merge is the end.
    if (row.state === 'merged') return row
    return state === 'merged' ||
      (state === 'closed' && !isOver(row) && row.failedAt)
      ? { ...row, ...OVER, state, failedAt: at }
      : row
  })
  return next.some((row, index) => row !== rows[index]) ? next : rows
}

function openFirst(rows: readonly PullRequestRow[]): PullRequestRow[] {
  const rank = ({ state }: PullRequestRow) =>
    state === 'open' || state === 'draft' ? 0 : 1
  return [...rows].sort((a, b) => rank(a) - rank(b))
}

/**
 * A new read of the pull requests over the rows shown: one that was asked for
 * and not answered (no network, GitHub's limit) stays as it was, and so do
 * checks that could not be read.
 */
export function keepUnread(
  read: Awaited<ReturnType<typeof readPullRequests>>,
  shown: readonly PullRequestRow[],
  sameBranch: boolean,
  /** The number of this read. */
  at: number,
): PullRequestRow[] {
  const before = new Map(shown.map((row) => [pullRequestKey(row), row]))
  const rows = read.rows.map((row) => {
    const old = before.get(pullRequestKey(row))
    before.delete(pullRequestKey(row))
    return row.checksRead === false && old
      ? {
          ...row,
          readAt: at,
          checks: old.checks,
          counts: old.counts,
          checksOld: old.checksOld,
        }
      : { ...row, readAt: at }
  })
  const kept = [...before].filter(
    ([key, row]) =>
      read.unread.has(key) ||
      (!row.mentioned && read.branchUnread && sameBranch),
  )
  return openFirst([...rows, ...kept.map(([, row]) => keptRow(row, at))])
}

/** Without an answer for a row's checks here, those the engine read count. */
export function withEngineChecks(
  rows: readonly PullRequestRow[],
  engineRows: readonly PullRequestRow[],
): PullRequestRow[] {
  const engine = new Map(engineRows.map((row) => [pullRequestKey(row), row]))
  return rows.map((row) => {
    const known = engine.get(pullRequestKey(row))
    return row.checksRead === false && !row.checks && known
      ? { ...row, checks: known.checks, counts: known.counts }
      : row
  })
}

/**
 * The rows with the counts a later read of their checks brought. That says
 * nothing about a merge: `readAt` and `failedAt` stay as they are.
 */
export function withCounts(
  rows: PullRequestRow[],
  counts: Readonly<Record<string, CheckCounts | null | 'old'>>,
): PullRequestRow[] {
  return rows.map((row) => {
    const fresh = counts[pullRequestKey(row)]
    if (fresh === undefined || isOver(row)) return row
    // One without checks has none that could be old.
    if (fresh === 'old') return row.checks ? { ...row, checksOld: true } : row
    return {
      ...row,
      counts: fresh,
      checks: fresh && checksState(fresh),
      checksRead: undefined,
      checksOld: undefined,
    }
  })
}

/**
 * The branch's pull requests and up to three the conversation names, open
 * ones first, each with its checks while open.
 */
export async function readPullRequests(
  source: PullRequestSource,
  opts: {
    repo: string | null
    branch: string | null
    mentioned: readonly PullRequestRef[]
    /** How many of `mentioned` are linked: they come first and are all read. */
    linked?: number
  },
): Promise<{
  rows: PullRequestRow[]
  /** The branch's own PRs were read: none found means it has none. */
  branchListed: boolean
  /** The branch's own PRs were asked for and not answered. */
  branchUnread: boolean
  /** The mentioned ones that were asked for and not answered. */
  unread: ReadonlySet<string>
}> {
  const rows: PullRequestRow[] = []
  let branchListed = false
  let branchUnread = false
  const unread = new Set<string>()
  const add = (repo: string, pr: GhPullRequest, mentioned: boolean) => {
    if (rows.some((row) => row.repo === repo && row.number === pr.number))
      return
    rows.push({
      repo,
      number: pr.number,
      url: pr.url,
      title: pr.title,
      ...standing(pr),
      checks: null,
      counts: null,
      additions: typeof pr.additions === 'number' ? pr.additions : null,
      deletions: typeof pr.deletions === 'number' ? pr.deletions : null,
      mentioned,
    })
  }
  const branch = opts.branch
  if (opts.repo && branch && !DEFAULT_BRANCHES.has(branch)) {
    const listed = await source.list(opts.repo, branch)
    branchListed = Array.isArray(listed)
    branchUnread = !branchListed
    // Keep the branch's own PRs only.
    for (const pr of listed ?? []) {
      if (pr.headRefName === undefined || pr.headRefName === branch) {
        add(opts.repo, pr, false)
      }
    }
  }
  const mentioned = opts.mentioned
    .filter(
      (ref) =>
        !rows.some((row) => row.repo === ref.repo && row.number === ref.number),
    )
    .slice(0, Math.max(MENTIONED_PR_LIMIT, opts.linked ?? 0))
  const viewed = await Promise.all(
    mentioned.map((ref) => source.view(ref.repo, ref.number)),
  )
  viewed.forEach((view, index) => {
    if (view) add(mentioned[index].repo, view, true)
    else unread.add(pullRequestKey(mentioned[index]))
  })
  await Promise.all(
    rows
      .filter((row) => row.state === 'open' || row.state === 'draft')
      .map(async (row) => {
        const checks = await source.checks(row.repo, row.number)
        if (!Array.isArray(checks)) row.checksRead = false
        if (!Array.isArray(checks) || checks.length === 0) return
        row.checks = summarizeChecks(checks)
        row.counts = countChecks(checks)
      }),
  )
  return {
    rows: openFirst(rows),
    branchListed,
    branchUnread,
    unread,
  }
}

/** Images found in one message, cached by message like its links. */
const imagesByMessage = new WeakMap<Message, Attachment[]>()
const IMAGE_SCAN_NODES = 400

/**
 * Image blocks a call returned (`{ type: 'image', data, mime }`, any
 * `mimeType`/`media_type` spelling) and `data:image/…` strings, as
 * attachments the viewer can show. A bounded walk: outputs can be large.
 */
function outputImages(message: FunctionCallMessage): Attachment[] {
  const found: Attachment[] = []
  let budget = IMAGE_SCAN_NODES
  const push = (dataUrl: string, type: string) =>
    found.push({
      id: `${message.id}:image-${found.length + 1}`,
      name: `${message.functionId} image ${found.length + 1}`,
      size: Math.floor(dataUrl.length * 0.75),
      type,
      dataUrl,
    })
  const walk = (value: unknown, depth: number) => {
    if (budget-- <= 0 || depth > 6 || value === null) return
    if (typeof value === 'string') {
      const match = /^data:(image\/[\w.+-]+);base64,/.exec(value)
      if (match) push(value, match[1])
      return
    }
    if (typeof value !== 'object') return
    if (Array.isArray(value)) {
      for (const item of value) walk(item, depth + 1)
      return
    }
    const record = value as Record<string, unknown>
    if (record.type === 'image' && typeof record.data === 'string') {
      const mime = [record.mime, record.mimeType, record.media_type].find(
        (candidate): candidate is string => typeof candidate === 'string',
      )
      const type = mime ?? 'image/png'
      push(
        record.data.startsWith('data:')
          ? record.data
          : `data:${type};base64,${record.data}`,
        type,
      )
      return
    }
    for (const item of Object.values(record)) walk(item, depth + 1)
  }
  walk(message.output, 0)
  return found
}

/** Pictures in the conversation, newest first: attached ones and function output. */
export function collectChatImages(messages: readonly Message[]): Attachment[] {
  const images: Attachment[] = []
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index]
    let found = imagesByMessage.get(message)
    if (!found) {
      found =
        message.role === 'user'
          ? (message.attachments ?? []).filter((a) =>
              a.type.startsWith('image/'),
            )
          : message.role === 'function-call'
            ? outputImages(message)
            : []
      imagesByMessage.set(message, found)
    }
    images.push(...found)
  }
  return images
}

/** A picture of the conversation with where it came from (the local parse). */
export interface ChatImageSource {
  image: Attachment
  /** The transcript row that holds it, for "Show in conversation". */
  messageId: string
  /** Sent with a user message, or received from a function or the agent. */
  direction: 'sent' | 'received'
}

/**
 * `collectChatImages` with each picture's row and direction, newest first:
 * the pane's fallback when the engine has no `harness::context-items`.
 */
export function collectChatImageSources(
  messages: readonly Message[],
): ChatImageSource[] {
  const out: ChatImageSource[] = []
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index]
    const images = collectChatImages([message])
    for (const image of images) {
      out.push({
        image,
        messageId: message.id,
        direction: message.role === 'user' ? 'sent' : 'received',
      })
    }
  }
  return out
}

/** The newest row that mentions each URL (the local parse's "Show in conversation"). */
export function linkSourceMessages(
  messages: readonly Message[],
): ReadonlyMap<string, string> {
  const sources = new Map<string, string>()
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    for (const url of messageUrls(messages[index])) {
      const pr = parsePullRequestUrl(url)
      const key = pr ? `${pr.repo}#${pr.number}` : url
      if (!sources.has(key)) sources.set(key, messages[index].id)
    }
  }
  return sources
}

// ── files ──

/** A file the chat holds: attached by the person or written by the agent. */
export interface ChatFile {
  /** Absolute for a written file; the file name for an attachment. */
  path: string
  name: string
  /** Bytes, when the call or the attachment says. */
  size: number | null
  at: number
  /** Set for an attachment: its stored original downloads. */
  attachment?: Attachment
}

/** Host writes only: a sandbox's paths do not open in the IDE. */
const WRITE_CALL = /^(shell::)?fs::write$/

function writes(message: FunctionCallMessage): ChatFile[] {
  const output = message.output
  if (
    !WRITE_CALL.test(message.functionId) ||
    output === undefined ||
    (output !== null && typeof output === 'object' && 'error' in output)
  ) {
    return []
  }
  const input = (message.input ?? {}) as {
    path?: unknown
    content?: unknown
    files?: unknown
  }
  const entries = Array.isArray(input.files) ? input.files : [input]
  const files: ChatFile[] = []
  for (const entry of entries as { path?: unknown; content?: unknown }[]) {
    if (typeof entry?.path !== 'string' || !entry.path.startsWith('/')) continue
    files.push({
      path: entry.path,
      name: entry.path.slice(entry.path.lastIndexOf('/') + 1),
      size:
        typeof entry.content === 'string'
          ? new TextEncoder().encode(entry.content).length
          : null,
      at: message.createdAt,
    })
  }
  return files
}

/**
 * Files in the conversation, newest first: what the person attached (images
 * aside, they have their own strip) and what the agent wrote outside the
 * project folder. A write inside it is already among the folder's changes.
 */
export function collectChatFiles(
  messages: readonly Message[],
  workingDir: string | null,
): ChatFile[] {
  const inside = workingDir ? `${workingDir.replace(/\/+$/, '')}/` : null
  const files: ChatFile[] = []
  const seen = new Set<string>()
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index]
    const found =
      message.role === 'user'
        ? (message.attachments ?? [])
            .filter((a) => !a.type.startsWith('image/'))
            .map((a) => ({
              path: a.name,
              name: a.name,
              size: a.size,
              at: message.createdAt,
              attachment: a,
            }))
        : message.role === 'function-call'
          ? writes(message).filter((f) => !inside || !f.path.startsWith(inside))
          : []
    for (const file of found) {
      const key = file.attachment ? `a:${file.attachment.id}` : file.path
      if (seen.has(key)) continue
      seen.add(key)
      files.push(file)
    }
  }
  return files
}

// ── tickets ──

/** What this chat did to a ticket, read off its own kanban calls. */
export type TicketAction =
  | 'created'
  | 'updated'
  | 'moved'
  | 'commented'
  | 'deleted'
  | 'restored'

/** A ticket the chat touched: worked here, by a sub-agent, or mentioned. */
export interface TicketTouch {
  /** As the chat named it: a key (KAN-12) or the ticket's uuid. */
  ref: string
  /** This chat's own call on it, the latest. */
  action?: TicketAction
  /** The sub-agent that works it, by name. */
  by?: string
  at: number
}

/** Worked here beats by a sub-agent beats mentioned. */
const touchRank = (touch: TicketTouch) => (touch.action ? 2 : touch.by ? 1 : 0)

/** The call's argument naming the ticket (its output, for a create). */
const KANBAN_CALLS: Record<
  string,
  { action: TicketAction; ref: (input: unknown, output: unknown) => unknown }
> = {
  'kanban::ticket::create': {
    action: 'created',
    ref: (_, output) => field(output, 'key') ?? field(output, 'id'),
  },
  'kanban::ticket::update': { action: 'updated', ref: (i) => field(i, 'id') },
  'kanban::ticket::move': { action: 'moved', ref: (i) => field(i, 'id') },
  'kanban::comment::create': {
    action: 'commented',
    ref: (i) => field(i, 'ticket_id'),
  },
  'kanban::ticket::delete': { action: 'deleted', ref: (i) => field(i, 'id') },
  'kanban::ticket::restore': {
    action: 'restored',
    ref: (i) => field(i, 'id'),
  },
}

/** Ticket keys as people write them; the board drops look-alikes (UTF-8). */
const TICKET_KEY = /\b[A-Z][A-Z0-9]{0,9}-\d{1,6}\b/g

function asRecord(value: unknown): Record<string, unknown> | null {
  let parsed = value
  if (typeof parsed === 'string') {
    try {
      parsed = JSON.parse(parsed)
    } catch {
      return null
    }
  }
  parsed = unwrapEnvelope(parsed)
  return parsed && typeof parsed === 'object' && !Array.isArray(parsed)
    ? (parsed as Record<string, unknown>)
    : null
}

function field(value: unknown, key: string): string | undefined {
  const found = asRecord(value)?.[key]
  return typeof found === 'string' && found ? found : undefined
}

function keysIn(text: string): string[] {
  return [...new Set(text.match(TICKET_KEY) ?? [])]
}

/** Tickets one message touches, cached by message like its links. */
const ticketsByMessage = new WeakMap<Message, TicketTouch[]>()

function messageTickets(message: Message): TicketTouch[] {
  const cached = ticketsByMessage.get(message)
  if (cached) return cached
  const at = message.createdAt
  const found: TicketTouch[] = []
  if (message.role === 'function-call') {
    const call = KANBAN_CALLS[message.functionId]
    const ref = call?.ref(message.input, message.output)
    if (call && typeof ref === 'string' && ref) {
      found.push({ ref, action: call.action, at })
    } else if (message.functionId === 'harness::spawn') {
      const input = asRecord(message.input)
      const by = field(input?.display, 'name') ?? 'Sub-agent'
      const task = input?.task
      const text = typeof task === 'string' ? task : JSON.stringify(task ?? '')
      for (const ref of keysIn(text)) found.push({ ref, by, at })
    }
  } else if (message.role === 'user' || message.role === 'assistant') {
    for (const ref of keysIn(message.content)) found.push({ ref, at })
    for (const mention of findMentions(message.content)) {
      if (mention.name === 'kanban') found.push({ ref: mention.id, at })
    }
  }
  ticketsByMessage.set(message, found)
  return found
}

/**
 * The tickets a chat touched, one per ref: its own kanban calls (the latest
 * wins), then sub-agents whose instruction or title names a ticket, then
 * keys and `@kanban` mentions in what was said. Which refs are tickets at
 * all is the board's call (see `ticketRows`).
 */
export function collectChatTickets(
  messages: readonly Message[],
  subagents: readonly { name: string; title: string; at: number }[] = [],
): TicketTouch[] {
  const touches = new Map<string, TicketTouch>()
  const add = (touch: TicketTouch) => {
    const known = touches.get(touch.ref)
    if (
      !known ||
      touchRank(touch) > touchRank(known) ||
      (touchRank(touch) === touchRank(known) && touch.at >= known.at)
    ) {
      touches.set(touch.ref, touch)
    }
  }
  for (const message of messages) messageTickets(message).forEach(add)
  for (const subagent of subagents) {
    for (const ref of keysIn(subagent.title)) {
      add({ ref, by: subagent.name, at: subagent.at })
    }
  }
  return [...touches.values()]
}

/** One ticket as the board lists it. */
export interface KanbanTicket {
  id: string
  key: string
  title: string
  status: string
  priority: string
  deletedAt: string | null
}

/** The board, enough to name what a chat touched. */
export interface KanbanBoard {
  /** Column id → its label. */
  columns: ReadonlyMap<string, string>
  /** By key and by uuid. */
  tickets: ReadonlyMap<string, KanbanTicket>
}

/** Two calls, whatever the chat touched: the columns and every ticket. */
export async function readKanbanBoard(
  call: IiiClient['call'],
): Promise<KanbanBoard> {
  const [info, list] = await Promise.all([
    call<{ columns?: { id: string; label: string }[] }>(
      'kanban::config::info',
      {},
    ),
    call<{ tickets?: Record<string, unknown>[] }>('kanban::ticket::list', {
      include_deleted: true,
    }),
  ])
  const columns = new Map(
    (info?.columns ?? []).map((column) => [column.id, column.label]),
  )
  const tickets = new Map<string, KanbanTicket>()
  for (const row of list?.tickets ?? []) {
    const ticket: KanbanTicket = {
      id: String(row.id ?? ''),
      key: String(row.key ?? ''),
      title: String(row.title ?? ''),
      status: String(row.status ?? ''),
      priority: String(row.priority ?? ''),
      deletedAt: typeof row.deleted_at === 'string' ? row.deleted_at : null,
    }
    if (!ticket.key) continue
    tickets.set(ticket.key, ticket)
    if (ticket.id) tickets.set(ticket.id, ticket)
  }
  return { columns, tickets }
}

/** A touched ticket the board knows, ready to list. */
export interface TicketRow extends TicketTouch {
  ticket: KanbanTicket
  /** The column's label. */
  status: string
}

/**
 * The touched tickets the board knows, in list order: worked ones (here or
 * by a sub-agent) newest first, then the mentioned, then the deleted.
 */
export function ticketRows(
  touches: readonly TicketTouch[],
  board: KanbanBoard,
): TicketRow[] {
  const rows = new Map<string, TicketRow>()
  for (const touch of touches) {
    const ticket = board.tickets.get(touch.ref)
    if (!ticket) continue
    const row: TicketRow = {
      ...touch,
      ticket,
      status: board.columns.get(ticket.status) ?? ticket.status,
    }
    // A uuid and a key can name the same ticket: keep the stronger touch.
    const known = rows.get(ticket.key)
    if (
      !known ||
      touchRank(row) > touchRank(known) ||
      (touchRank(row) === touchRank(known) && row.at > known.at)
    ) {
      rows.set(ticket.key, row)
    }
  }
  const group = (row: TicketRow) =>
    row.ticket.deletedAt ? 2 : touchRank(row) > 0 ? 0 : 1
  return [...rows.values()].sort((a, b) => group(a) - group(b) || b.at - a.at)
}
