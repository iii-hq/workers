/**
 * Whether a snoozed chat is asleep, what keeps one from being snoozed, and
 * where an undo leads back to.
 *
 * The rules are from T3 Code (`effectiveSnoozed`, `canSnooze`, `threadWokeAt`
 * and `isThreadWokeUnseen` of packages/client-runtime/src/state/
 * threadSettled.ts, `planThreadUndo` of state/threadUndo.ts, at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the engine keeps the snooze (`session::snooze`) and ends it
 * itself when a chat needs the person. What is here only saves the wait for
 * that, so nothing that asks is ever hidden.
 */
import { isAwaitingAnswer } from '@/lib/chat-activity'
import { sideChatOf } from '@/lib/chat-aside'
import { chatStance } from '@/lib/chat-row-activity'
import { isLimited } from '@/lib/status-failure'
import type { Conversation } from '@/types/chat'

/** `metadata.snoozed` of a main chat (epoch ms). */
export interface ChatSnooze {
  /** When it was put to sleep. */
  readonly at: number
  /** When it wakes; absent: not by itself. */
  readonly until?: number
}

export function snoozeIn(
  metadata: Readonly<Record<string, unknown>> | undefined,
): ChatSnooze | undefined {
  const value = metadata?.snoozed as Partial<ChatSnooze> | null | undefined
  if (typeof value !== 'object' || value === null) return undefined
  const { at, until } = value
  if (typeof at !== 'number') return undefined
  if (until === undefined || until === null) return { at }
  return typeof until === 'number' ? { at, until } : undefined
}

export function snoozeHolds(
  snooze: ChatSnooze | undefined,
  now: number,
): snooze is ChatSnooze {
  return (
    snooze !== undefined && (snooze.until === undefined || snooze.until > now)
  )
}

type Asking = Pick<
  Conversation,
  | 'needsYou'
  | 'needsYouSince'
  | 'status'
  | 'statusReason'
  | 'statusSince'
  | 'serverStatusUpdatedAt'
  | 'asksBelow'
>

/** When the chat got the status it has, by the engine's clock. */
const statusAt = (chat: Asking): number | undefined =>
  chat.statusSince?.status === chat.status ? chat.statusSince?.at : undefined

/**
 * Whether the chat asks for something the person did not put off with it. An
 * approval always does. A question that was open already was what "later"
 * meant; one that can't be dated is shown.
 */
function asksSince(chat: Asking, at: number): boolean {
  if (chat.needsYou === 'approval' || (chat.asksBelow ?? 0) > at) return true
  const since =
    chat.needsYou !== undefined
      ? chat.needsYouSince
      : // Its turn ended on a question that the harness's list doesn't have.
        isAwaitingAnswer(chat)
        ? (statusAt(chat) ?? chat.serverStatusUpdatedAt)
        : at
  return since === undefined || since > at
}

/** Its own turn failed after `at`, as this tab heard it. */
function failedSince(chat: Conversation, at: number): boolean {
  return chatStance(chat) === 'failed' && (statusAt(chat) ?? 0) > at
}

/** The chat a sub-agent or a side chat belongs to. */
export function chatAbove(
  chat: Pick<Conversation, 'parentId' | 'sessionMetadata'>,
): string | undefined {
  const metadata = chat.sessionMetadata
  return (
    chat.parentId ??
    sideChatOf(chat) ??
    (typeof metadata?.parent_session_id === 'string'
      ? metadata.parent_session_id
      : undefined)
  )
}

/** The main chat at the top, as far as the list holds the way there. */
export function mainChatOf(
  chat: Conversation,
  byId: ReadonlyMap<string, Conversation>,
): Conversation {
  const seen = new Set<string>()
  let at = chat
  for (;;) {
    seen.add(at.id)
    const above = chatAbove(at)
    const next = above && !seen.has(above) ? byId.get(above) : undefined
    if (!next) return at
    at = next
  }
}

/**
 * The main chats that are asleep now, with their snooze. One whose sub-agent
 * or side chat asks for something new is awake, as if it asked itself.
 */
export function asleepChats(
  conversations: readonly Conversation[],
  now: number,
): ReadonlyMap<string, ChatSnooze> {
  const asleep = new Map<string, ChatSnooze>()
  for (const chat of conversations)
    if (snoozeHolds(chat.snoozed, now) && !failedSince(chat, chat.snoozed.at))
      asleep.set(chat.id, chat.snoozed)
  if (asleep.size === 0) return asleep
  const byId = new Map(conversations.map((c) => [c.id, c]))
  for (const chat of conversations) {
    if (!needsPerson(chat) && chat.asksBelow === undefined) continue
    const main = mainChatOf(chat, byId)
    const snooze = asleep.get(main.id)
    if (snooze && asksSince(chat, snooze.at)) asleep.delete(main.id)
  }
  return asleep
}

/** Whether a main chat, or one below it, asks for something that came after
 *  `at`, or failed since. */
export function asksAfter(
  conversations: readonly Conversation[],
  id: string,
  at: number,
): boolean {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  return conversations.some(
    (chat) =>
      (asksSince(chat, at) && mainChatOf(chat, byId).id === id) ||
      (chat.id === id && failedSince(chat, at)),
  )
}

/**
 * A turn that ends like this wakes the chat; any other lets it sleep on. One at
 * its usage limit sleeps on where chats carry on by themselves (`carryOn`): the
 * harness's record of that comes later than the end of the turn.
 */
export const endWakes = (
  chat: Pick<Conversation, 'status' | 'statusReason' | 'statusFailure'>,
  carryOn = false,
) =>
  chat.status === 'error'
    ? !(carryOn && isLimited(chat))
    : isAwaitingAnswer(chat)

/**
 * The snooze of every main row that is out of the way: its own, or for a side
 * chat or a sub-agent that stands alone, the one of its main chat.
 */
export function asleepRows(
  roots: readonly { conversation: Conversation }[],
  asleep: ReadonlyMap<string, ChatSnooze>,
  byId: ReadonlyMap<string, Conversation>,
): ReadonlyMap<string, ChatSnooze> {
  if (asleep.size === 0) return asleep
  const rows = new Map<string, ChatSnooze>()
  for (const { conversation } of roots) {
    const snooze = asleep.get(mainChatOf(conversation, byId).id)
    if (snooze) rows.set(conversation.id, snooze)
  }
  return rows
}

/**
 * The chats that wait for an approval, each with the ones it belongs to. An
 * open question holds nothing back: snoozing it means "ask me later".
 */
export function approvalHolds(
  conversations: readonly Conversation[],
): ReadonlySet<string> {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  const held = new Set<string>()
  for (const chat of conversations) {
    if (chat.needsYou !== 'approval' && chat.asksBelow !== Infinity) continue
    let at: Conversation | undefined = chat
    while (at && !held.has(at.id)) {
      held.add(at.id)
      const above: string | undefined = chatAbove(at)
      at = above ? byId.get(above) : undefined
    }
  }
  return held
}

/**
 * Where undoing a snooze or a wake leads: the snooze that held before, or
 * `null` for awake. One whose time has come meanwhile is over.
 */
export function snoozeBefore(
  before: ChatSnooze | undefined,
  now: number,
): { until?: number } | null {
  if (!snoozeHolds(before, now)) return null
  return before.until === undefined ? {} : { until: before.until }
}

/** When the chat woke by itself, if it did (epoch ms). */
export function wokeAt(
  chat: Pick<Conversation, 'snoozed'>,
  now: number,
): number | undefined {
  const until = chat.snoozed?.until
  return until !== undefined && until <= now ? until : undefined
}

/** Whether a chat waits on the person at all, however long. */
export function needsPerson(
  chat: Pick<Conversation, 'needsYou' | 'status' | 'statusReason'>,
): boolean {
  return chat.needsYou !== undefined || isAwaitingAnswer(chat)
}
