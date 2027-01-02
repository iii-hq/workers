/** Hiding only shortens the picker. A chat on a hidden model keeps it. */
import { useSyncExternalStore } from 'react'
import { usePickerEntry } from '@/hooks/use-picker-entry'
import type { ModelId } from '@/types/chat'
import {
  type Changes,
  ENTRY,
  key,
  list,
  type Models,
  syncHiddenModels,
  valid,
} from './hidden-models-entry'

type Copy = Changes & { hidden: Models }
type HiddenModels = Readonly<Record<string, readonly ModelId[]>>

const LEGACY = 'iii-chat-hidden-models'
const COPY = 'iii-chat-hidden-models-v2'
const EDIT = 'iii-hidden-models-edit'
const NONE: HiddenModels = {}

let memory: Copy | undefined
function read(): Copy {
  if (memory)
    return {
      hidden: new Map(memory.hidden),
      hide: new Map(memory.hide),
      show: new Map(memory.show),
    }
  try {
    const raw = localStorage.getItem(COPY)
    if (raw !== null) {
      const { hidden, hide, show } = JSON.parse(raw)
      // A full engine list can still have more local edits waiting.
      return {
        hidden: list(hidden, Infinity),
        hide: list(hide, Infinity),
        show: list(show, Infinity),
      }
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

function sameChanges(a: Changes, b: Changes) {
  return (
    a.hide.size === b.hide.size &&
    a.show.size === b.show.size &&
    [...a.hide.keys()].every((id) => b.hide.has(id)) &&
    [...a.show.keys()].every((id) => b.show.has(id))
  )
}

async function refresh(closed: () => boolean) {
  const copy = read()
  const unchanged = () => !closed() && sameChanges(copy, read())
  const hidden = await syncHiddenModels(copy, unchanged)
  if (hidden && unchanged())
    remember({ hidden, hide: new Map(), show: new Map() })
}

export function HiddenModelsSync() {
  usePickerEntry(ENTRY, refresh, EDIT)
  return null
}
