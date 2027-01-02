/** Hiding only shortens the picker. A chat on a hidden model keeps it. */
import { useSyncExternalStore } from 'react'
import { usePickerEntry } from '@/hooks/use-picker-entry'
import {
  getConfiguration,
  setConfiguration,
} from '@/pages/Configuration/tabs/WorkersTab/api'
import type { ModelId } from '@/types/chat'
import { checkEntry, partEntries } from './part-entries'

type Pair = { harness: string; model: ModelId }
type Models = Map<string, Pair>
type Changes = { hide: Models; show: Models }
type Copy = Changes & { hidden: Models }
type HiddenModels = Readonly<Record<string, readonly ModelId[]>>

const ENTRY = partEntries.hiddenModels
const LEGACY = 'iii-chat-hidden-models'
const COPY = 'iii-chat-hidden-models-v2'
const EDIT = 'iii-hidden-models-edit'
const LIMIT = 8192
const NONE: HiddenModels = {}

function valid(id: unknown, limit: number): id is string {
  return typeof id === 'string' && /\S/.test(id) && [...id].length <= limit
}

function key({ harness, model }: Pair) {
  return JSON.stringify([harness, model])
}

// Reject a broken list as a whole. Saving a partial read would drop the rest.
function list(value: unknown, limit = LIMIT): Models {
  const result: Models = new Map()
  if (Array.isArray(value) && value.length <= limit) {
    for (const pair of value) {
      if (
        !valid(pair?.harness, 128) ||
        !valid(pair.model, 512) ||
        Object.keys(pair).length !== 2
      )
        break
      result.set(key(pair), pair)
    }
    if (result.size === value.length) return result
  }
  throw new Error('Invalid hidden models')
}

let memory: Copy | undefined
function read(): Copy {
  if (memory) return { hidden: new Map(memory.hidden), hide: new Map(memory.hide), show: new Map(memory.show) }
  try {
    const raw = localStorage.getItem(COPY)
    if (raw !== null) {
      const { hidden, hide, show } = JSON.parse(raw)
      // A full engine list can still have more local edits waiting.
      return { hidden: list(hidden, Infinity), hide: list(hide, Infinity), show: list(show, Infinity) }
    }
    // Only the first copy imports the models hidden before the engine kept them.
    const old = JSON.parse(localStorage.getItem(LEGACY) ?? '{}')
    const hidden: Models = new Map()
    if (old && !Array.isArray(old)) {
      for (const [harness, ids] of Object.entries(old)) {
        if (!valid(harness, 128) || !Array.isArray(ids)) continue
        for (const model of ids) {
          if (!valid(model, 512)) continue
          const pair = { harness, model }
          hidden.set(key(pair), pair)
        }
      }
    }
    return { hidden, hide: new Map(hidden), show: new Map() }
  } catch {
    return { hidden: new Map(), hide: new Map(), show: new Map() }
  }
}

function group(models: Models): HiddenModels {
  const byHarness: Record<string, ModelId[]> = Object.create(null)
  for (const { harness, model } of models.values()) {
    byHarness[harness] ??= []
    byHarness[harness].push(model)
  }
  return byHarness
}

export function loadHiddenModels(): HiddenModels {
  return group(read().hidden)
}

let snapshot: HiddenModels | undefined
const listeners = new Set<() => void>()
function changed() {
  snapshot = undefined
  for (const listener of listeners) listener()
}

function remember(copy: Copy) {
  const { hidden, hide, show } = copy
  try {
    localStorage.setItem(
      COPY,
      JSON.stringify({
        hidden: [...hidden.values()],
        hide: [...hide.values()],
        show: [...show.values()],
      }),
    )
    memory = undefined
  } catch {
    memory = copy
  }
  changed()
}

/** Only the last action on each model needs to reach the engine. */
export function setModelsHidden(
  harness: string,
  ids: readonly ModelId[],
  hidden: boolean,
) {
  if (!valid(harness, 128)) return
  const copy = read()
  for (const model of ids) {
    if (!valid(model, 512)) continue
    const pair = { harness, model }
    const id = key(pair)
    copy.hidden.delete(id)
    if (hidden) {
      copy.hidden.set(id, pair)
      copy.hide.set(id, pair)
      copy.show.delete(id)
    } else {
      copy.show.set(id, pair)
      copy.hide.delete(id)
    }
  }
  remember(copy)
  window.dispatchEvent(new Event(EDIT))
}

function subscribe(listener: () => void) {
  const onStorage = (event: StorageEvent) => {
    if (event.key === null || event.key === COPY || event.key === LEGACY)
      changed()
  }
  listeners.add(listener)
  window.addEventListener('storage', onStorage)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
  }
}

export function useHiddenModels(): HiddenModels {
  return useSyncExternalStore(
    subscribe,
    () => (snapshot ??= loadHiddenModels()),
    () => NONE,
  )
}

export function resetHiddenModelsForTests(): void {
  memory = snapshot = undefined
}

// A whole-list set returns the value it replaced. Carry forward any edits
// made between our read and write, except on models we explicitly changed.
function recover(before: Models, replaced: Models, { hide, show }: Changes) {
  for (const [id, pair] of replaced) {
    if (!before.has(id) && !show.has(id)) hide.set(id, pair)
  }
  for (const [id, pair] of before) {
    if (!replaced.has(id) && !hide.has(id)) show.set(id, pair)
  }
}

async function refresh(closed: () => boolean) {
  await checkEntry(ENTRY)
  const copy = read()
  const hide = new Map(copy.hide)
  const show = new Map(copy.show)
  const unchanged = () => !closed() && sameChanges(copy, read())
  for (let attempt = 0; attempt <= 3; attempt++) {
    const before = list(await getConfiguration(ENTRY))
    if (!unchanged()) return
    const next = new Map(before)
    for (const id of show.keys()) next.delete(id)
    for (const [id, pair] of hide) next.set(id, pair)
    if (
      next.size === before.size &&
      [...next.keys()].every((id) => before.has(id))
    ) {
      remember({ hidden: before, hide: new Map(), show: new Map() })
      return
    }
    if (next.size > LIMIT || attempt === 3) return
    const { old_value } = await setConfiguration({
      id: ENTRY,
      value: [...next.values()],
    })
    recover(before, list(old_value), { hide, show })
    // Read again even after a successful set: another browser may have won.
  }
}

function sameChanges(a: Changes, b: Changes) {
  return (
    a.hide.size === b.hide.size &&
    a.show.size === b.show.size &&
    [...a.hide.keys()].every((id) => b.hide.has(id)) &&
    [...a.show.keys()].every((id) => b.show.has(id))
  )
}

export function HiddenModelsSync() {
  usePickerEntry(ENTRY, refresh, EDIT)
  return null
}
