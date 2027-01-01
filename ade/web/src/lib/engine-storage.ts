/**
 * One engine's browser storage. What the ADE and the worker pages keep in
 * `localStorage` / `sessionStorage` is mostly about the engine they talk to:
 * the open chat, pinned chats, the tab layout's local copy, folders, recent
 * palette picks. On a saved engine every key is read and written under a
 * prefix of that engine's, so nothing of one engine shows on another and a
 * switch back finds each engine's state as it was left.
 *
 * The home engine (the ADE worker's own) keeps the unprefixed keys, exactly
 * as before: nothing already saved moves.
 *
 * A handful of keys are the person's, not the engine's (the theme, the send
 * key, sounds, the engine list itself): those stay shared.
 */

import {
  activeEngineId,
  ENGINE_LIST_KEYS,
  forgetYes,
  HOME_ENGINE_ID,
  loadSavedEngines,
  pinRawStores,
  pinTabEngine,
  rawLocalStorage,
  waitingEngineId,
} from './engines'

/** Engines removed while a page was still writing their keys. */
const FORGET_KEY = 'iii-engine-forget'

/** Browser-wide preferences, the same on every engine. */
export const SHARED_STORAGE_KEYS: ReadonlySet<string> = new Set([
  ...ENGINE_LIST_KEYS,
  'iii-theme',
  'iii-send-key',
  'iii-ui-sounds-enabled',
  'iii-completion-bell-enabled',
  'iii-new-chat-mode',
  'iii-email-prompt',
  'iii-telemetry-post-setup',
  'iii-ade:stale-chunk-reload-at',
  FORGET_KEY,
])

/** Analytics' own keys (PostHog): the browser's, not an engine's. */
const SHARED_PREFIXES = ['ph_', '__ph']

export function enginePrefix(engineId: string): string {
  return `iii-engine:${engineId}:`
}

function shared(key: string): boolean {
  return (
    SHARED_STORAGE_KEYS.has(key) ||
    SHARED_PREFIXES.some((prefix) => key.startsWith(prefix))
  )
}

/**
 * `base` seen through `prefix`: the same `Storage` API, every key but the
 * shared ones stored as `<prefix><key>`, and `length` / `key(i)` / `clear()`
 * covering only this engine's (and the shared) keys.
 */
export function scopedStorage(base: Storage, prefix: string): Storage {
  const own = (key: string) => (shared(key) ? key : `${prefix}${key}`)
  const visible = (): string[] => {
    const keys: string[] = []
    for (let i = 0; i < base.length; i++) {
      const key = base.key(i)
      if (key === null) continue
      if (key.startsWith(prefix)) keys.push(key.slice(prefix.length))
      else if (shared(key)) keys.push(key)
    }
    return keys
  }
  const scoped: Storage = {
    get length() {
      return visible().length
    },
    key(index: number) {
      return visible()[index] ?? null
    },
    getItem(key: string) {
      return base.getItem(own(String(key)))
    },
    setItem(key: string, value: string) {
      base.setItem(own(String(key)), String(value))
    },
    removeItem(key: string) {
      base.removeItem(own(String(key)))
    },
    clear() {
      // Only this engine's keys: the shared preferences and every other
      // engine's state stay.
      for (const key of visible()) {
        if (!shared(key)) base.removeItem(`${prefix}${key}`)
      }
    },
  }
  return scoped
}

function replaceGlobal(
  name: 'localStorage' | 'sessionStorage',
  value: Storage,
) {
  // `localStorage` and `sessionStorage` are accessors on the window itself
  // (a [Global] interface), configurable: a data property of the same name
  // shadows them for every later read, `window.x` and bare `x` alike.
  Object.defineProperty(window, name, {
    configurable: true,
    enumerable: true,
    get: () => value,
  })
}

let installed: string | null = null

/**
 * Other tabs' writes, as this tab's code expects them: a change to this
 * engine's `<prefix><key>` arrives as `key`, and a change to another
 * engine's keys doesn't arrive at all. Listeners compare plain keys.
 */
function scopeStorageEvents(prefix: string | null): void {
  let forwarding = false
  window.addEventListener(
    'storage',
    (event) => {
      const key = event.key
      // `clear()` (no key) and the shared preferences pass as they are.
      if (forwarding || key === null || shared(key)) return
      if (prefix === null) {
        // The home engine owns the plain keys; saved engines' are elsewhere.
        if (key.startsWith('iii-engine:')) event.stopImmediatePropagation()
        return
      }
      event.stopImmediatePropagation()
      if (!key.startsWith(prefix)) return
      forwarding = true
      try {
        window.dispatchEvent(
          new StorageEvent('storage', {
            key: key.slice(prefix.length),
            oldValue: event.oldValue,
            newValue: event.newValue,
            url: event.url,
            storageArea: event.storageArea,
          }),
        )
      } finally {
        forwarding = false
      }
    },
    // Ahead of every listener the app adds later.
    { capture: true },
  )
}

/**
 * Scope this page's storage to the engine it boots on. Runs once, first
 * thing in `main.tsx`, before any module reads storage.
 */
export function installEngineStorage(): string {
  if (installed !== null) return installed
  let local: Storage
  let session: Storage
  try {
    local = window.localStorage
    session = window.sessionStorage
  } catch {
    // Storage blocked (privacy settings): nothing to scope.
    installed = HOME_ENGINE_ID
    return installed
  }
  pinRawStores(local, session)
  waiting = waitingEngineId()
  const engineId = activeEngineId()
  installed = engineId
  // This tab stays on what it booted on, whatever another tab picks later.
  pinTabEngine(engineId)
  forgetPending(engineId)
  scopeStorageEvents(
    engineId === HOME_ENGINE_ID ? null : enginePrefix(engineId),
  )
  if (engineId === HOME_ENGINE_ID) return engineId
  const prefix = enginePrefix(engineId)
  replaceGlobal('localStorage', scopedStorage(local, prefix))
  replaceGlobal('sessionStorage', scopedStorage(session, prefix))
  return engineId
}

let waiting: string | null = null

/** Read once: the engine this tab was on, whose new address is to be asked
 *  about. Until then the tab is on home. */
export function takeWaitingEngine(): string | null {
  const id = waiting
  waiting = null
  return id
}

/** Drop a removed engine's saved state. */
export function forgetEngineStorage(engineId: string): void {
  forgetYes(engineId)
  const local = rawLocalStorage()
  if (!local || engineId === HOME_ENGINE_ID) return
  const prefix = enginePrefix(engineId)
  const doomed: string[] = []
  for (let i = 0; i < local.length; i++) {
    const key = local.key(i)
    if (key?.startsWith(prefix)) doomed.push(key)
  }
  for (const key of doomed) local.removeItem(key)
}

function pendingForgets(local: Storage): string[] {
  try {
    const list: unknown = JSON.parse(local.getItem(FORGET_KEY) ?? '[]')
    return Array.isArray(list)
      ? list.filter((id): id is string => typeof id === 'string')
      : []
  } catch {
    return []
  }
}

/**
 * Drop `engineId`'s saved state on the next page load, once the page that
 * was using it has gone and can't write it back.
 */
export function forgetEngineStorageLater(engineId: string): void {
  const local = rawLocalStorage()
  if (!local || engineId === HOME_ENGINE_ID) return
  const list = pendingForgets(local)
  if (list.includes(engineId)) return
  try {
    local.setItem(FORGET_KEY, JSON.stringify([...list, engineId]))
  } catch {
    // Full quota: the keys stay until the engine is removed again.
  }
}

/** Forget what earlier pages queued, except an engine still in use. */
function forgetPending(bootedOn: string): void {
  const local = rawLocalStorage()
  if (!local) return
  const list = pendingForgets(local)
  if (list.length === 0) return
  const saved = new Set(loadSavedEngines().map((e) => e.id))
  const keep = list.filter((id) => id === bootedOn || saved.has(id))
  for (const id of list) if (!keep.includes(id)) forgetEngineStorage(id)
  try {
    if (keep.length) local.setItem(FORGET_KEY, JSON.stringify(keep))
    else local.removeItem(FORGET_KEY)
  } catch {
    // Leave the queue; the next load tries again.
  }
}

/** The engine this page booted on (what its storage is scoped to). */
export function bootEngineId(): string {
  return installed ?? activeEngineId()
}
