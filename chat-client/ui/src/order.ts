import type { ChatEvent, Conversation, Message } from './api'

/** Oldest first; what waits to be sent is last, in the order it was written. */
const compare = (a: Message, b: Message) => (a.seq && b.seq ? a.seq - b.seq : a.seq ? -1 : b.seq ? 1 : a.at - b.at)

/** `messages` with the new or changed ones in place and the gone ones out; the same array when nothing changed. */
export function merge(
  messages: readonly Message[],
  changed: readonly Message[],
  gone: readonly string[],
): readonly Message[] {
  if (changed.length === 0 && !messages.some((m) => gone.includes(m.id))) return messages
  const by = new Map(messages.map((m) => [m.id, m]))
  for (const id of gone) by.delete(id)
  for (const m of changed) by.set(m.id, m)
  return [...by.values()].sort(compare)
}

/** A page that was read, with what came into the list while it was on its way: it does not know of that. */
export function withNewer(
  page: readonly Message[],
  before: readonly Message[],
  now: readonly Message[],
): readonly Message[] {
  const last = page[page.length - 1]?.seq ?? 0
  const known = new Map(before.map((m) => [m.id, m.seq]))
  return merge(
    page,
    now.filter((m) => m.seq > last && known.get(m.id) !== m.seq),
    [],
  )
}

/** A conversation on screen after an event. Later messages than its last page are left for when it is read on. */
export function withEvent<T extends { messages: readonly Message[]; moreAfter: boolean }>(
  talk: T,
  event: Extract<ChatEvent, { type: 'messages' }>,
): T {
  const here = new Set(talk.messages.map((m) => m.id))
  const first = talk.messages.find((m) => m.seq > 0)?.seq ?? 0
  const fits = event.messages.filter(
    (m) => (!m.thread || m.also) && (here.has(m.id) || (!talk.moreAfter && (m.seq === 0 || m.seq > first))),
  )
  const messages = merge(talk.messages, fits, event.gone)
  return messages === talk.messages ? talk : { ...talk, messages }
}

/** It says something beside its name, or has none beside it: it does not go under the one before. */
const stands = (m: Message) => m.also || m.me || m.saved || m.pinned !== null || m.reminder !== null

/** Written by the same person within a few minutes: shown under one name. */
export function follows(before: Message | undefined, m: Message): boolean {
  return (
    !!before &&
    before.person.name === m.person.name &&
    before.agent === m.agent &&
    before.app?.name === m.app?.name &&
    !before.happened &&
    !m.happened &&
    !before.deleted &&
    !before.me &&
    !stands(m) &&
    m.at - before.at < 5 * 60_000 &&
    sameDay(before.at, m.at)
  )
}

export const sameDay = (a: number, b: number) => new Date(a).toDateString() === new Date(b).toDateString()

/** The conversations as the list shows them. */
export function listed(all: readonly Conversation[], selected: string | null) {
  const channels = all.filter((c) => c.kind !== 'direct')
  return {
    channels: channels.filter((c) => c.member && !c.archived),
    others: channels.filter((c) => !c.member && !c.archived),
    archived: channels.filter((c) => c.archived),
    directs: all
      .filter((c) => c.kind === 'direct' && (c.last || c.id === selected || c.unread > 0))
      .sort((a, b) => b.at - a.at),
  }
}

/** The first moment of the day so many days ago. */
export function daysAgo(days: number, now = new Date()): number {
  return new Date(now.getFullYear(), now.getMonth(), now.getDate() - days).getTime()
}
