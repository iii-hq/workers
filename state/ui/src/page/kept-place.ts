/**
 * Where the page stood, kept per pane through `usePaneState`: the open scope
 * and key, by name, never a value. Read back here: the browser may hold
 * another version's shape, and either may be gone by then.
 */

export interface Place {
  scope: string | null
  key: string | null
}

export function parsePlace(kept: unknown): Place {
  const { scope, key } = (kept ?? {}) as Record<string, unknown>
  if (typeof scope !== 'string' || scope === '') return { scope: null, key: null }
  return { scope, key: typeof key === 'string' && key !== '' ? key : null }
}

/** `place` as far as it still exists. A list that is `null` is still on its
    way and says nothing. */
export function placeThatExists(place: Place, scopes: readonly string[] | null, keys: readonly string[] | null): Place {
  if (place.scope === null) return place
  if (scopes !== null && !scopes.includes(place.scope)) return { scope: null, key: null }
  if (place.key !== null && keys !== null && !keys.includes(place.key)) return { scope: place.scope, key: null }
  return place
}
