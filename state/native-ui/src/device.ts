/**
 * What the app keeps on the device: the pinned keys, and how the person likes
 * to see each scope. No values: a pin is a name.
 */

import { batch, createSignal, iii, untrack } from '@iii-dev/native-ui'
import { isObject, type Json } from './json'
import { type Board, MAX_PINS, type Pin, pinsFull, readPins, samePin, writePins } from './pins'

const [board, setBoard] = createSignal<Board>({ pins: [], last: 0 })
const pins = () => board().pins
/** The storage answered: until then an empty board is not shown, and nothing is written over what it may hold. */
const [ready, setReady] = createSignal(false)

export { pins, ready as pinsReady }
/** The highest number a pin ever had. */
export const lastPin = () => board().last

export interface View {
  as?: 'table' | 'list'
  /** Columns the person took off the table. */
  hidden?: string[]
}
const [views, setViews] = createSignal<Readonly<Record<string, View>>>({})
export const viewOf = (scope: string): View => views()[scope] ?? {}

/** Scopes whose view is kept: the ones changed last. */
const MAX_VIEWS = 100

/** A storage that does not answer is asked again after this, in ms, and then less and less often. */
const AGAIN = 2000
const MAX_AGAIN = 60_000

let asked: Promise<void> | undefined
let failures = 0
/** Reads the storage, once; when that fails, again later or when somebody asks. */
export function loadDevice(): Promise<void> {
  asked ??= (async () => {
    try {
      const [storedPins, storedViews] = await Promise.all([iii.storage.get('pins'), iii.storage.get('views')])
      // What the person chose meanwhile goes over what the storage had.
      const chosen = Object.entries(untrack(views))
      batch(() => {
        setBoard(readPins(storedPins))
        setViews(withViews(readViews(storedViews), chosen))
        setReady(true)
      })
      if (chosen.length) storeViews()
    } catch {
      asked = undefined
      setTimeout(() => void loadDevice(), Math.min(MAX_AGAIN, AGAIN * 2 ** failures++))
    }
  })()
  return asked
}

function readViews(stored: Json): Record<string, View> {
  const found: Record<string, View> = Object.create(null)
  if (!Array.isArray(stored)) return found
  for (const item of stored) {
    if (!isObject(item) || typeof item.scope !== 'string') continue
    const hidden = Array.isArray(item.hidden) ? item.hidden.filter((f): f is string => typeof f === 'string') : []
    found[item.scope] = {
      ...(item.as === 'table' || item.as === 'list' ? { as: item.as } : {}),
      ...(hidden.length ? { hidden } : {}),
    }
  }
  return found
}

async function store(key: string, value: Json): Promise<void> {
  try {
    await iii.storage.set(key, value)
  } catch {
    iii.ui.toast("This device couldn't keep it", 'error')
  }
}

/** The views with every change over them: only then the ones changed longest ago go, when they are too many. */
function withViews(
  all: Readonly<Record<string, View>>,
  changes: readonly (readonly [scope: string, change: View])[],
): Record<string, View> {
  const kept = new Map(Object.entries(all))
  for (const [scope, change] of changes) {
    const view = { ...kept.get(scope), ...change }
    kept.delete(scope)
    kept.set(scope, view)
  }
  return Object.assign(Object.create(null), Object.fromEntries([...kept].slice(-MAX_VIEWS)))
}

const storeViews = () =>
  void store(
    'views',
    Object.entries(untrack(views)).map(([name, view]) => ({ scope: name, ...view })),
  )

export function setView(scope: string, change: View): void {
  setViews(withViews(views(), [[scope, change]]))
  if (ready()) storeViews()
}

// ── Pins ────────────────────────────────────────────────────────────────────

export const isPinned = (scope: string, key: string): boolean => pins().some((pin) => samePin(pin, { scope, key }))

/** Only once the storage answered: before that no pin is shown to be moved. */
export function arrangePins(next: readonly Pin[], last = lastPin()): void {
  setBoard({ pins: next, last })
  void store('pins', writePins(board()))
}

export async function togglePin(scope: string, key: string): Promise<void> {
  if (!ready()) {
    await loadDevice()
    if (!ready()) {
      iii.ui.toast("This device didn't say what is pinned, so nothing was changed", 'error')
      return
    }
    // Nothing was said to be pinned when it was asked for: it was to pin it.
    if (isPinned(scope, key)) return
  }
  if (isPinned(scope, key)) arrangePins(pins().filter((pin) => !samePin(pin, { scope, key })))
  else if (pins().length >= MAX_PINS) iii.ui.toast(pinsFull, 'error')
  else {
    const n = lastPin() + 1
    arrangePins([...pins(), { scope, key, n }], n)
    iii.ui.toast('Pinned to the top of State', 'success')
  }
}
