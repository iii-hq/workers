import { useSyncExternalStore } from 'react'

/**
 * The providers the person let read conversations of another harness, in a
 * side chat that consults one (chat-harnesses H41). A yes holds for this
 * browser and this engine, and only a tap on the question writes it: the
 * harness refuses a send without it (`not_agreed`).
 */
const KEY = 'iii-side-chat-agreed'

const listeners = new Set<() => void>()
/** For a browser that keeps nothing: until the page is closed. */
let here: string[] = []

function read(): string[] {
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(KEY) ?? '[]')
    if (!Array.isArray(stored)) return here
    const ids = stored.filter((id): id is string => typeof id === 'string')
    return [...new Set([...ids, ...here])]
  } catch {
    return here
  }
}

export function agreeToProvider(provider: string): void {
  here = [...new Set([...here, provider])]
  try {
    window.localStorage.setItem(KEY, JSON.stringify(read()))
  } catch {
    // It stays in `here`.
  }
  for (const listener of listeners) listener()
}

export function hasAgreedTo(provider: string): boolean {
  return read().includes(provider)
}

export function forgetConsentForTests(): void {
  here = []
  window.localStorage.removeItem(KEY)
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  window.addEventListener('storage', listener)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', listener)
  }
}

/** Whether the person agreed to `provider`, also in another tab. */
export function useAgreedTo(provider: string | null): boolean {
  return useSyncExternalStore(
    subscribe,
    () => provider !== null && hasAgreedTo(provider),
    () => false,
  )
}
