/**
 * The live set of mention providers, shared by every composer, pill and
 * preview in the tab. Loaded lazily (first reader) and refreshed when it
 * is older than the caller allows or the engine's functions change.
 */

import { useEffect, useSyncExternalStore } from 'react'
import { onEngineFunctionsChanged } from '@/lib/engine-functions'
import {
  getMentionRuntime,
  MENTION_WORD,
  mentionRuntimeGeneration,
  onMentionRuntimeReset,
} from './runtime'
import type { MentionProvider } from './types'

export interface MentionProvidersSnapshot {
  status: 'idle' | 'loading' | 'ready' | 'error'
  providers: readonly MentionProvider[]
  byName: ReadonlyMap<string, MentionProvider>
}

/** How stale the list may be when a reader asks (the `@` menu opening). */
export const PROVIDERS_MAX_AGE_MS = 30_000

const IDLE: MentionProvidersSnapshot = {
  status: 'idle',
  providers: [],
  byName: new Map(),
}

let snapshot: MentionProvidersSnapshot = IDLE
let loadedAt = 0
let inflight: { all: boolean; done: Promise<boolean> } | null = null
const listeners = new Set<() => void>()

function publish(next: MentionProvidersSnapshot): void {
  snapshot = next
  for (const listener of [...listeners]) listener()
}

onMentionRuntimeReset(() => {
  loadedAt = 0
  inflight = null
  publish(IDLE)
})

export function getMentionProvidersSnapshot(): MentionProvidersSnapshot {
  return snapshot
}

export function subscribeMentionProviders(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function findMentionProvider(name: string): MentionProvider | undefined {
  return snapshot.byName.get(name)
}

/** Providers only a look through every function finds: a small load keeps them. */
function oddlyNamed(found: readonly MentionProvider[]): MentionProvider[] {
  const names = new Set(found.map((provider) => provider.name))
  return snapshot.providers.filter(
    ({ name, getFunctionId }) =>
      !names.has(name) && !getFunctionId.toLowerCase().includes(MENTION_WORD),
  )
}

/**
 * Load (or refresh) the provider list. Resolves once the list is at most
 * `maxAgeMs` old, with `false` when it could not be read: a failed load keeps
 * the last good list. Concurrent callers share one request. `all` looks
 * through every function the engine has: a big read, so only for somebody who
 * opened the `@` menu, or for a mention nobody seems to provide.
 */
export function loadMentionProviders({
  maxAgeMs = PROVIDERS_MAX_AGE_MS,
  force = false,
  all = false,
}: {
  maxAgeMs?: number
  force?: boolean
  all?: boolean
} = {}): Promise<boolean> {
  const fresh = snapshot.status === 'ready' && Date.now() - loadedAt < maxAgeMs
  if (!force && !all && fresh) return Promise.resolve(true)
  if (inflight) {
    // Forced: the load in flight may be from before the change.
    return force || (all && !inflight.all)
      ? inflight.done.then(() => loadMentionProviders({ force, all }))
      : inflight.done
  }
  const generation = mentionRuntimeGeneration()
  if (snapshot.status !== 'ready') publish({ ...snapshot, status: 'loading' })
  const request = getMentionRuntime()
    .listProviders({ all })
    .then(
      (found) => {
        if (generation !== mentionRuntimeGeneration()) return false
        const providers = all ? found : [...found, ...oddlyNamed(found)]
        loadedAt = Date.now()
        publish({
          status: 'ready',
          providers,
          byName: new Map(providers.map((p) => [p.name, p])),
        })
        return true
      },
      () => {
        if (generation !== mentionRuntimeGeneration()) return false
        // Retry on the next read instead of caching the failure.
        loadedAt = 0
        publish({
          ...snapshot,
          status: snapshot.providers.length > 0 ? 'ready' : 'error',
        })
        return false
      },
    )
    .finally(() => {
      if (inflight?.done === request) inflight = null
    })
  inflight = { all, done: request }
  return request
}

/** Mark the list stale; the next reader reloads it. */
export function invalidateMentionProviders(): void {
  loadedAt = 0
}

/** The provider list, loading it on first use. */
export function useMentionProviders(): MentionProvidersSnapshot {
  const current = useSyncExternalStore(
    subscribeMentionProviders,
    getMentionProvidersSnapshot,
    getMentionProvidersSnapshot,
  )
  useEffect(() => {
    void loadMentionProviders()
  }, [])
  return current
}

/**
 * Reload the provider list when functions come or go, so a freshly added
 * worker's `@name` shows up without a refresh.
 */
export function useMentionProviderRefresh(enabled: boolean): void {
  useEffect(() => {
    if (!enabled) return
    return onEngineFunctionsChanged(() => {
      void loadMentionProviders({ force: true })
    })
  }, [enabled])
}
