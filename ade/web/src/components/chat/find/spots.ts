import { countIn, folded } from '@/lib/find-text'
import { markdownRuns } from '@/lib/markdown'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import type { Message } from '@/types/chat'

/**
 * An entry of the chat that holds what is looked for, in the order of the
 * chat. A reply with a call in its middle is one entry and two rows, and the
 * rows' ids can change when it is loaded; its words don't. So a hit is counted
 * through the entry.
 */
export interface FindSpot {
  entryId: string
  rows: readonly { messageId: string; count: number }[]
  count: number
  /** False while it is above what is loaded. */
  loaded: boolean
}

/** One hit: the how-manyth in which entry. */
export interface FindPlace {
  entryId: string
  occurrence: number
}

/** What a message shows as its own words; null for one that shows none. */
export type WordsOf = (message: Message) => string | null

interface Read {
  wordsOf: WordsOf
  runs: string[]
  needle: string
  count: number
}
const read = new WeakMap<Message, Read>()

/** How often `needle` stands in a message. A message is read once, and
 *  counted once for each needle: only what changed costs anything. */
function countInMessage(
  message: Message,
  wordsOf: WordsOf,
  needle: string,
): number {
  let known = read.get(message)
  if (known?.wordsOf !== wordsOf) {
    const words = wordsOf(message)
    const runs = words ? markdownRuns(words).map(folded) : []
    known = { wordsOf, runs, needle: '', count: 0 }
    read.set(message, known)
  }
  if (known.needle !== needle) {
    known.needle = needle
    known.count = countIn(known.runs, needle)
  }
  return known.count
}

export function spotsIn(
  messages: readonly Message[],
  wordsOf: WordsOf,
  needle: string,
  loaded: boolean,
): FindSpot[] {
  const spots = new Map<string, FindSpot>()
  for (const message of messages) {
    const count = countInMessage(message, wordsOf, needle)
    if (count === 0) continue
    const entryId = entryIdOfMessage(message.id)
    const spot = spots.get(entryId)
    spots.set(entryId, {
      entryId,
      loaded,
      rows: [...(spot?.rows ?? []), { messageId: message.id, count }],
      count: (spot?.count ?? 0) + count,
    })
  }
  return [...spots.values()]
}

export function totalOf(spots: readonly FindSpot[]): number {
  return spots.reduce((sum, spot) => sum + spot.count, 0)
}

/** Which hit of all this is, from 0; -1 when it is gone. */
export function indexOfPlace(
  spots: readonly FindSpot[],
  place: FindPlace,
): number {
  let before = 0
  for (const spot of spots) {
    if (spot.entryId === place.entryId) {
      return place.occurrence < spot.count ? before + place.occurrence : -1
    }
    before += spot.count
  }
  return -1
}

export function placeAt(
  spots: readonly FindSpot[],
  index: number,
): FindPlace | null {
  let left = index
  for (const { entryId, count } of spots) {
    if (left < count) return { entryId, occurrence: left }
    left -= count
  }
  return null
}

/** A hit that is gone, for one near it: a half-written link closed around the
 *  word, or the message was taken back. */
export function nearestPlace(
  spots: readonly FindSpot[],
  messages: readonly Message[],
  gone: FindPlace,
): FindPlace | null {
  const same = spots.find((spot) => spot.entryId === gone.entryId)
  if (same) return { entryId: same.entryId, occurrence: same.count - 1 }
  return firstPlace(spots, messages, [gone.entryId])
}

/** The row of a hit, and the how-manyth it is in there. */
export function rowOfPlace(
  spot: FindSpot,
  place: FindPlace,
): { messageId: string; occurrence: number } | null {
  let left = place.occurrence
  for (const { messageId, count } of spot.rows) {
    if (left < count) return { messageId, occurrence: left }
    left -= count
  }
  return null
}

/**
 * Where a search begins: at the first hit from the top of the view on, else
 * at the nearest one above. `inView` are the entries from there down; the
 * first can be one that isn't searched, a call in a batch.
 */
export function firstPlace(
  spots: readonly FindSpot[],
  messages: readonly Message[],
  inView: readonly string[],
): FindPlace | null {
  const at = new Map<string, number>()
  for (const [index, message] of messages.entries()) {
    const entryId = entryIdOfMessage(message.id)
    if (!at.has(entryId)) at.set(entryId, index)
  }
  const top = inView.find((entryId) => at.has(entryId))
  const from = top === undefined ? Number.POSITIVE_INFINITY : (at.get(top) ?? 0)
  const next = spots.find((spot) => (at.get(spot.entryId) ?? -1) >= from)
  if (next) return { entryId: next.entryId, occurrence: 0 }
  const above = spots.at(-1)
  return above ? { entryId: above.entryId, occurrence: above.count - 1 } : null
}

/** The entries of a chat's drawn rows, from the top of the view down. */
export function entriesInView(chat: HTMLElement | null): string[] {
  const list = chat?.querySelector('[data-message-list]')
  if (!list) return []
  const { top } = list.getBoundingClientRect()
  return Array.from(list.querySelectorAll<HTMLElement>('[data-message-row]'))
    .filter((row) => row.getBoundingClientRect().bottom > top)
    .flatMap((row) => row.dataset.messageRow?.split(' ') ?? [])
    .map(entryIdOfMessage)
}
