/** The conversations of the view "Unreads": what is read goes on standing where it stood while one looks. */

import type { Mark, Message, UnreadItem, Unreads } from './api'
import { merge } from './order'

export interface Unread extends Omit<UnreadItem, 'messages'> {
  messages: readonly Message[]
  /** It was read. With the mark of before, it can be undone here. */
  read: { before: Mark | null } | null
  /** All of its messages were asked for, not only the first. */
  whole: boolean
}

const asNew = (it: UnreadItem): Unread => ({ ...it, read: null, whole: false })

/** What was read again, in the order in which it stood. */
export function follow(before: readonly Unread[], now: Unreads): Unread[] {
  const found = new Map(now.conversations.map((it) => [it.conversation.id, it]))
  const stood = before.map((old): Unread => {
    const it = found.get(old.conversation.id)
    if (!it) return old.read ? old : { ...old, read: { before: null } }
    // More was read here than the answer has.
    const kept = old.whole && !old.read && it.messages.length < old.messages.length
    const messages = kept ? merge(old.messages, it.messages, []) : it.messages
    const fresh = messages.filter((m) => m.seq > it.conversation.seen)
    return { ...it, messages: fresh, more: Math.max(0, it.conversation.unread - fresh.length), read: null, whole: kept }
  })
  const here = new Set(before.map((it) => it.conversation.id))
  return [...stood, ...now.conversations.filter((it) => !here.has(it.conversation.id)).map(asNew)]
}

/** The read marks that were moved, with where they were. */
export function marked(all: readonly Unread[], ids: ReadonlySet<string>, before: readonly Mark[]): Unread[] {
  const marks = new Map(before.map((mark) => [mark.conversation, mark]))
  return all.map((it) =>
    ids.has(it.conversation.id) ? { ...it, read: { before: marks.get(it.conversation.id) ?? null } } : it,
  )
}

/** A message in it was changed: a reaction, another text, deleted. */
export function changed(
  all: readonly Unread[],
  messages: readonly Message[],
  gone: readonly string[],
): readonly Unread[] {
  let some = false
  const next = all.map((it) => {
    const here = new Set(it.messages.map((m) => m.id))
    const kept = merge(
      it.messages,
      messages.filter((m) => here.has(m.id)),
      gone,
    )
    if (kept === it.messages) return it
    some = true
    return { ...it, messages: kept }
  })
  return some ? next : all
}

/** "6 new messages in 3 conversations" */
export function summary(messages: number, conversations: number): string {
  return `${messages} new ${messages === 1 ? 'message' : 'messages'} in ${conversations} ${
    conversations === 1 ? 'conversation' : 'conversations'
  }`
}
