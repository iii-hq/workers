/**
 * What the engine's machine runs out of, as the `system` worker judges it
 * (`system::on-trouble`), in words, and what the person hid on this device.
 */

import { useMemo, useSyncExternalStore } from 'react'

export type TroubleKind = 'memory' | 'disk' | 'cpu'

export interface TroubleUser {
  kind: 'chat' | 'worker' | 'engine' | 'process'
  /** The worker's or the program's name; empty for a chat. */
  name: string
  session_id?: string
  processes: number
  /** Percent of one core. */
  cpu: number
  /** Bytes. */
  mem: number
}

export interface Trouble {
  kind: TroubleKind
  /** When it began: another time is another trouble. */
  since: number
  mount?: string
  available?: number
  total?: number
  /** What uses the most of it now, the largest first; not the cause. */
  users: TroubleUser[]
}

export interface TroubleEvent {
  at: number
  troubles: Trouble[]
}

const KINDS: ReadonlySet<unknown> = new Set(['memory', 'disk', 'cpu'])

/** The troubles of an event; a kind this page has no words for is left out. */
export function troublesOf(event: unknown): Trouble[] {
  const list = (event as Partial<TroubleEvent> | null)?.troubles
  if (!Array.isArray(list)) return []
  return list
    .filter((item) => KINDS.has(item?.kind) && typeof item.since === 'number')
    .map((item) => ({ ...item, users: item.users ?? [] }))
}

export function troubleTitle(trouble: Trouble): string {
  switch (trouble.kind) {
    case 'memory':
      return 'The machine is low on memory'
    case 'disk':
      return 'The disk is almost full'
    case 'cpu':
      return 'The machine is overloaded'
  }
}

/** Decimal units, as disks are sold and the System page counts. */
export function byteSize(bytes: number): string {
  const units = ['B', 'kB', 'MB', 'GB', 'TB']
  let value = Math.max(0, bytes)
  let unit = 0
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000
    unit += 1
  }
  const digits = unit > 0 && value < 10 ? 1 : 0
  return `${value.toFixed(digits)} ${units[unit]}`
}

export function troubleExplanation(trouble: Trouble): string {
  const left =
    trouble.available === undefined ? null : byteSize(trouble.available)
  switch (trouble.kind) {
    case 'memory':
      return `${left ? `${left} left. ` : ''}Work slows down, and programs may be stopped when none is left.`
    case 'disk':
      return `${left ?? 'Little'} left${trouble.mount ? ` on ${trouble.mount}` : ''}. Chats and workers fail once it is full.`
    case 'cpu':
      return 'Work is waiting for a free processor, so everything takes longer.'
  }
}

/** How much of what is short this uses. */
export function troubleUsage(kind: TroubleKind, user: TroubleUser): string {
  if (kind !== 'cpu') return byteSize(user.mem)
  const cores = user.cpu / 100
  const shown = cores < 10 ? Math.round(cores * 10) / 10 : Math.round(cores)
  return `${shown} ${shown === 1 ? 'core' : 'cores'}`
}

/** One trouble the person hid on this device. */
export interface HiddenTrouble {
  key: string
  /** The trouble's `since`: another one shows again. */
  since: number
  /** Until when, ms; null until it is over. */
  until: number | null
}

export function troubleKey(trouble: Trouble): string {
  return `${trouble.kind}:${trouble.mount ?? ''}`
}

/**
 * The troubles not hidden. "Until it's over" covers one trouble; an hour
 * covers whatever happens of that kind in it.
 */
export function shownTroubles(
  troubles: readonly Trouble[],
  hidden: readonly HiddenTrouble[],
  now: number,
): Trouble[] {
  return troubles.filter(
    (trouble) =>
      !hidden.some(
        (hide) =>
          hide.key === troubleKey(trouble) &&
          (hide.until === null
            ? hide.since === trouble.since
            : now < hide.until),
      ),
  )
}

/** `hidden` with the shown troubles in it, without the times that are over. */
export function hideTroubles(
  hidden: readonly HiddenTrouble[],
  shown: readonly Trouble[],
  until: number | null,
  now: number,
): HiddenTrouble[] {
  const keys = new Set(shown.map(troubleKey))
  return [
    ...hidden.filter(
      (hide) =>
        !keys.has(hide.key) && (hide.until === null || now < hide.until),
    ),
    ...shown.map((trouble) => ({
      key: troubleKey(trouble),
      since: trouble.since,
      until,
    })),
  ]
}

const HIDDEN_KEY = 'iii-console-hidden-machine-troubles'
const DISABLED_KEY = 'iii-console-disabled-machine-troubles'
const CHANGE_EVENT = 'iii:machine-troubles'
const unsaved = new Map<string, string>()

function read(key: string): string {
  try {
    return unsaved.get(key) ?? localStorage.getItem(key) ?? '[]'
  } catch {
    return '[]'
  }
}

function save(key: string, list: readonly unknown[]): void {
  const value = JSON.stringify(list)
  try {
    localStorage.setItem(key, value)
    unsaved.delete(key)
  } catch {
    // Hidden for this page only.
    unsaved.set(key, value)
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key === null) {
      unsaved.clear()
    } else if (event.key === HIDDEN_KEY || event.key === DISABLED_KEY) {
      unsaved.delete(event.key)
    } else return
    onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

function parseList(value: string): unknown[] {
  try {
    const stored = JSON.parse(value)
    return Array.isArray(stored) ? stored : []
  } catch {
    return []
  }
}

export function loadHiddenTroubles(value = read(HIDDEN_KEY)): HiddenTrouble[] {
  return parseList(value).filter((item): item is HiddenTrouble => {
    const hide = item as Partial<HiddenTrouble> | null
    return (
      typeof hide?.key === 'string' &&
      typeof hide.since === 'number' &&
      (hide.until === null || typeof hide.until === 'number')
    )
  })
}

export function saveHiddenTroubles(hidden: readonly HiddenTrouble[]): void {
  save(HIDDEN_KEY, hidden)
}

// The raw string is a stable snapshot until that list changes.
function useStoredList(key: string): string {
  return useSyncExternalStore(
    subscribe,
    () => read(key),
    () => '[]',
  )
}

export function useHiddenTroubles(): HiddenTrouble[] {
  const raw = useStoredList(HIDDEN_KEY)
  return useMemo(() => loadHiddenTroubles(raw), [raw])
}

function disabledKinds(value: string): TroubleKind[] {
  return parseList(value).filter((kind): kind is TroubleKind => KINDS.has(kind))
}

export function useDisabledTroubleKinds(): TroubleKind[] {
  const raw = useStoredList(DISABLED_KEY)
  return useMemo(() => disabledKinds(raw), [raw])
}

export function setTroubleWarnings(
  kinds: readonly TroubleKind[],
  enabled: boolean,
): void {
  const disabled = new Set(disabledKinds(read(DISABLED_KEY)))
  for (const kind of kinds) {
    if (enabled) disabled.delete(kind)
    else if (KINDS.has(kind)) disabled.add(kind)
  }
  // Enabling a warning should show it now, even for a disk hidden earlier.
  if (enabled) {
    const hidden = loadHiddenTroubles()
    const keep = hidden.filter(
      (hide) => !kinds.some((kind) => hide.key.startsWith(`${kind}:`)),
    )
    if (keep.length !== hidden.length) saveHiddenTroubles(keep)
  }
  save(DISABLED_KEY, [...disabled])
}
