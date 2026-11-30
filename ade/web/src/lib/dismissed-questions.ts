import { useCallback, useEffect, useMemo, useState } from 'react'

/**
 * Question cards the person dismissed from the composer tray's notice, per
 * chat. Dismissing only quiets the notice: the card stays in the transcript
 * and can still be answered, and the agent is told nothing. A per-browser
 * UI choice like pins, so it lives in localStorage rather than the harness.
 */
export const DISMISSED_QUESTIONS_KEY = 'iii-chat-dismissed-questions'

/** Chats kept; the oldest dismissal falls off past this. */
const MAX_SESSIONS = 200
/** Question ids kept per chat. */
const MAX_PER_SESSION = 200

type Store = Record<string, string[]>

function read(): Store {
  if (typeof window === 'undefined') return {}
  try {
    const raw = window.localStorage.getItem(DISMISSED_QUESTIONS_KEY)
    if (!raw) return {}
    const parsed: unknown = JSON.parse(raw)
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed))
      return {}
    const store: Store = {}
    for (const [sessionId, ids] of Object.entries(parsed)) {
      if (Array.isArray(ids))
        store[sessionId] = ids.filter(
          (id): id is string => typeof id === 'string',
        )
    }
    return store
  } catch {
    return {}
  }
}

function write(store: Store): void {
  if (typeof window === 'undefined') return
  try {
    if (Object.keys(store).length === 0)
      window.localStorage.removeItem(DISMISSED_QUESTIONS_KEY)
    else
      window.localStorage.setItem(
        DISMISSED_QUESTIONS_KEY,
        JSON.stringify(store),
      )
  } catch {
    /* Private mode or a full store: dismissals last until reload. */
  }
}

export function loadDismissedQuestions(sessionId: string): string[] {
  return read()[sessionId] ?? []
}

/** Add `questionIds` to the chat's dismissed list; the chat moves to the
 *  newest end, so the least recently touched chats fall off first. */
export function saveDismissedQuestions(
  sessionId: string,
  questionIds: readonly string[],
): string[] {
  const store = read()
  const ids = [...new Set([...(store[sessionId] ?? []), ...questionIds])].slice(
    -MAX_PER_SESSION,
  )
  delete store[sessionId]
  store[sessionId] = ids
  const sessions = Object.keys(store)
  for (const old of sessions.slice(
    0,
    Math.max(0, sessions.length - MAX_SESSIONS),
  ))
    delete store[old]
  write(store)
  notify()
  return ids
}

const listeners = new Set<() => void>()
function notify() {
  for (const listener of listeners) listener()
}

/** The chat's dismissed question ids, and a way to dismiss more. Follows
 *  dismissals made in other panes and tabs. */
export function useDismissedQuestions(sessionId: string): {
  dismissed: ReadonlySet<string>
  dismiss: (questionIds: readonly string[]) => void
} {
  const [ids, setIds] = useState<readonly string[]>(() =>
    loadDismissedQuestions(sessionId),
  )
  useEffect(() => {
    const reload = () => setIds(loadDismissedQuestions(sessionId))
    reload()
    const onStorage = (event: StorageEvent) => {
      if (event.key === null || event.key === DISMISSED_QUESTIONS_KEY) reload()
    }
    listeners.add(reload)
    window.addEventListener('storage', onStorage)
    return () => {
      listeners.delete(reload)
      window.removeEventListener('storage', onStorage)
    }
  }, [sessionId])
  const dismiss = useCallback(
    (questionIds: readonly string[]) => {
      if (questionIds.length > 0) saveDismissedQuestions(sessionId, questionIds)
    },
    [sessionId],
  )
  const dismissed = useMemo(() => new Set(ids), [ids])
  return { dismissed, dismiss }
}
