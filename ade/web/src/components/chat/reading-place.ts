import type { FlatTimelineRow } from './transcript-window'

/**
 * Where a person left a chat: a row, and how far into it. Kept in this browser
 * tab (it survives a reload) and never sent anywhere. A chat left at its end
 * has no entry: it opens at its end, as every chat does.
 */
export interface ReadingPlace {
  /** A transcript entry of the row at the top of the view. */
  entry: string
  /** When that entry was written: finds a later one if it is gone. */
  at: number
  /** Pixels of the row above the top of the view; negative in a gap. */
  offset: number
}

const STORAGE_KEY = 'console:chat:reading-places'
const MOST_CHATS = 100

type Saved = [chat: string, entry: string, at: number, offset: number]

function isSaved(value: unknown): value is Saved {
  return (
    Array.isArray(value) &&
    typeof value[0] === 'string' &&
    typeof value[1] === 'string' &&
    Number.isFinite(value[2]) &&
    Number.isFinite(value[3])
  )
}

function readAll(): Saved[] {
  try {
    const all: unknown = JSON.parse(sessionStorage.getItem(STORAGE_KEY) ?? '[]')
    return Array.isArray(all) ? all.filter(isSaved) : []
  } catch {
    // Storage blocked, or not ours: every chat opens at its end.
    return []
  }
}

export function readReadingPlace(chat: string): ReadingPlace | null {
  const saved = readAll().find(([id]) => id === chat)
  return saved ? { entry: saved[1], at: saved[2], offset: saved[3] } : null
}

/** `null`: left at the end. The chats left longest ago go first. */
export function saveReadingPlace(
  chat: string,
  place: ReadingPlace | null,
): void {
  const all = readAll()
  const others = all.filter(([id]) => id !== chat)
  if (!place && others.length === all.length) return
  if (place) others.push([chat, place.entry, place.at, place.offset])
  try {
    sessionStorage.setItem(
      STORAGE_KEY,
      JSON.stringify(others.slice(-MOST_CHATS)),
    )
  } catch {
    // Storage blocked or full: this chat opens at its end next time.
  }
}

const firstMessage = (flat: FlatTimelineRow) =>
  flat.kind === 'activity-group' ? flat.row.items[0]?.message : flat.message

/** The row at the top of the view. Reads the layout. */
export function currentReadingPlace(
  container: HTMLElement,
  content: HTMLElement,
  flatRows: readonly FlatTimelineRow[],
): ReadingPlace | null {
  const top = container.getBoundingClientRect().top
  for (const node of content.children) {
    if (!(node instanceof HTMLElement) || !node.dataset.messageRow) continue
    const rect = node.getBoundingClientRect()
    if (rect.bottom <= top) continue
    const flat = flatRows[Number(node.dataset.index)]
    const message = flat && firstMessage(flat)
    return message
      ? {
          entry: message.id,
          at: message.createdAt,
          // Not rounded: landing does that, and twice is a pixel with each visit.
          offset: top - rect.top,
        }
      : null
  }
  return null
}

/**
 * Where that is in the rows now. A row that is gone, or above the pages that
 * are loaded, gives way to the nearest later one (not `exact`); `null` is the
 * end.
 */
export function findReadingPlace(
  place: ReadingPlace,
  flatRows: readonly FlatTimelineRow[],
  rowIndexById: ReadonlyMap<string, number>,
): { index: number; offset: number; exact: boolean } | null {
  const index = rowIndexById.get(place.entry)
  if (index !== undefined) return { index, offset: place.offset, exact: true }
  const later = flatRows.findIndex(
    (flat) => (firstMessage(flat)?.createdAt ?? 0) >= place.at,
  )
  return later === -1 ? null : { index: later, offset: 0, exact: false }
}
