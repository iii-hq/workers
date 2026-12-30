/**
 * The models a person hid from the model picker, by harness: the same model
 * may be wanted in one and not in another. Hiding only shortens the list. A
 * chat that runs on a hidden model keeps it, and still shows it.
 */
import { useSyncExternalStore } from 'react'
import type { ModelId } from '@/types/chat'

type HiddenModels = Readonly<Record<string, readonly ModelId[]>>

const STORAGE_KEY = 'iii-chat-hidden-models'
const CHANGE_EVENT = 'iii-hidden-models-change'
const NONE: HiddenModels = {}

export function loadHiddenModels(): HiddenModels {
  try {
    const parsed: unknown = JSON.parse(
      localStorage.getItem(STORAGE_KEY) ?? '{}',
    )
    if (!parsed || typeof parsed !== 'object') return NONE
    return Object.fromEntries(
      Object.entries(parsed).flatMap(([harness, ids]) =>
        Array.isArray(ids)
          ? [[harness, ids.filter((id) => typeof id === 'string')]]
          : [],
      ),
    )
  } catch {
    return NONE
  }
}

// `useSyncExternalStore` wants a stable snapshot between changes.
let snapshot: HiddenModels | undefined

const read = () => {
  snapshot ??= loadHiddenModels()
  return snapshot
}

/** Hide these models in the harness, or show them again. */
export function setModelsHidden(
  harness: string,
  ids: readonly ModelId[],
  hidden: boolean,
): void {
  const all = loadHiddenModels()
  const others = (all[harness] ?? []).filter((id) => !ids.includes(id))
  snapshot = { ...all, [harness]: hidden ? [...others, ...ids] : others }
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshot))
  } catch {
    /* best-effort */
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key !== null && event.key !== STORAGE_KEY) return
    snapshot = undefined
    onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useHiddenModels(): HiddenModels {
  return useSyncExternalStore(subscribe, read, () => NONE)
}

export function resetHiddenModelsForTests(): void {
  snapshot = undefined
}
