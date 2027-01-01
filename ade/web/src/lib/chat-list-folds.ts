import { useSyncExternalStore } from 'react'

/** The sections the person folded (true) or opened (false). */
type Folds = Readonly<Record<string, boolean>>
const KEY = 'iii-chat-list-folds'
const listeners = new Set<() => void>()
let read: { raw: string | null; folds: Folds } | undefined
/** What this visit folded, only where the browser keeps nothing. */
let unsaved: Folds | undefined

function savedFolds(): Folds {
  if (unsaved) return unsaved
  let raw: string | null = null
  try {
    raw = localStorage.getItem(KEY)
  } catch {
    // No storage: nothing was folded yet.
  }
  if (read?.raw === raw) return read.folds
  let saved: unknown
  try {
    saved = JSON.parse(raw ?? '{}')
  } catch {
    saved = {}
  }
  read = {
    raw,
    folds: Object.fromEntries(
      Object.entries(saved ?? {}).filter(
        (entry): entry is [string, boolean] => typeof entry[1] === 'boolean',
      ),
    ),
  }
  return read.folds
}

function subscribe(listener: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key !== KEY && event.key !== null) return
    unsaved = undefined
    listener()
  }
  listeners.add(listener)
  window.addEventListener('storage', onStorage)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
  }
}

function fold(name: string, folded: boolean): void {
  const next = { ...savedFolds(), [name]: folded }
  try {
    localStorage.setItem(KEY, JSON.stringify(next))
    unsaved = undefined
  } catch {
    unsaved = next
  }
  for (const listener of [...listeners]) listener()
}

/** Whether a section of a list is folded, in this browser, and the turn. What
 *  the person chose counts, whatever the list starts with. */
export function useFold(
  list: string,
  section: string,
  startsFolded: boolean,
): [folded: boolean, toggle: () => void] {
  const name = JSON.stringify([list, section])
  const saved = useSyncExternalStore(
    subscribe,
    () => savedFolds()[name],
    () => undefined,
  )
  const folded = saved ?? startsFolded
  return [folded, () => fold(name, !folded)]
}
