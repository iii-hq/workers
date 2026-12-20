/**
 * What the app keeps on the device: the pinned keys, and how the person likes
 * to see each scope. No values: a pin is a name.
 */

import { createSignal, iii } from '@iii-dev/native-ui'
import { isObject, type Json } from './json'
import { MAX_PINS, type Pin, pinsFull, readPins, samePin, writePins } from './pins'

const [pins, setPins] = createSignal<readonly Pin[]>([])
/** null until the storage answered: an empty board is not shown before that. */
const [ready, setReady] = createSignal(false)

export { pins, ready as pinsReady }

export interface View {
  as?: 'table' | 'list'
  /** Columns the person took off the table. */
  hidden?: string[]
}
const [views, setViews] = createSignal<Readonly<Record<string, View>>>({})
export const viewOf = (scope: string): View => views()[scope] ?? {}

/** Scopes whose view is kept: the ones changed last. */
const MAX_VIEWS = 100

let asked: Promise<void> | undefined
/** Reads the storage, once. */
export function loadDevice(): Promise<void> {
  asked ??= (async () => {
    const read = async (key: string): Promise<Json> => {
      try {
        return await iii.storage.get(key)
      } catch {
        return null
      }
    }
    const [storedPins, storedViews] = await Promise.all([read('pins'), read('views')])
    setPins(readPins(storedPins))
    setViews(readViews(storedViews))
    setReady(true)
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

export function setView(scope: string, change: View): void {
  const { [scope]: was, ...others } = views()
  const entries = [...Object.entries(others), [scope, { ...was, ...change }] as const].slice(-MAX_VIEWS)
  setViews(Object.assign(Object.create(null), Object.fromEntries(entries)))
  void store(
    'views',
    entries.map(([name, view]) => ({ scope: name, ...view })),
  )
}

// ── Pins ────────────────────────────────────────────────────────────────────

export const isPinned = (scope: string, key: string): boolean => pins().some((pin) => samePin(pin, { scope, key }))

export function arrangePins(next: readonly Pin[]): void {
  setPins(next)
  void store('pins', writePins(next))
}

export function togglePin(scope: string, key: string): void {
  if (isPinned(scope, key)) arrangePins(pins().filter((pin) => !samePin(pin, { scope, key })))
  else if (pins().length >= MAX_PINS) iii.ui.toast(pinsFull, 'error')
  else {
    arrangePins([...pins(), { scope, key }])
    iii.ui.toast('Pinned to the top of State', 'success')
  }
}
