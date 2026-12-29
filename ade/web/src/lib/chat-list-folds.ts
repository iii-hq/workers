import { useSyncExternalStore } from 'react'

/** The sections folded by the person, or opened where they start folded. */
const KEY = 'iii-chat-list-folds'
const listeners = new Set<() => void>()
let read: { raw: string | null; turned: ReadonlySet<string> } | undefined
/** What this visit turned, only where the browser keeps nothing. */
let unsaved: ReadonlySet<string> | undefined

function turnedSections(): ReadonlySet<string> {
  if (unsaved) return unsaved
  let raw: string | null = null
  try {
    raw = localStorage.getItem(KEY)
  } catch {
    // No storage: nothing was turned yet.
  }
  if (read?.raw === raw) return read.turned
  let turned: unknown
  try {
    turned = JSON.parse(raw ?? '[]')
  } catch {
    turned = []
  }
  read = {
    raw,
    turned: new Set(
      Array.isArray(turned)
        ? turned.filter((entry): entry is string => typeof entry === 'string')
        : [],
    ),
  }
  return read.turned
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

function turn(name: string): void {
  const next = new Set(turnedSections())
  if (!next.delete(name)) next.add(name)
  try {
    localStorage.setItem(KEY, JSON.stringify([...next]))
    unsaved = undefined
  } catch {
    unsaved = next
  }
  for (const listener of [...listeners]) listener()
}

/** Whether a section of a list is folded, in this browser, and the turn. */
export function useFold(
  list: string,
  section: string,
  startsFolded: boolean,
): [folded: boolean, toggle: () => void] {
  const name = JSON.stringify([list, section])
  const turned = useSyncExternalStore(
    subscribe,
    () => turnedSections().has(name),
    () => false,
  )
  return [turned !== startsFolded, () => turn(name)]
}
