/**
 * The pictures of MCP Apps (`harness::app::picture`), one store per tab.
 *
 * A session's kept pictures are read once, when its first call of an MCP
 * server is shown. That is also how a call whose server is gone still has its
 * picture. A call without one is drawn when it is asked for: the harness reads
 * and draws the app, keeps the picture, and answers the next asker with it.
 */
import { useCallback, useSyncExternalStore } from 'react'
import {
  getChatCapabilities,
  useKnownChatCapabilities,
} from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'

export const APP_PICTURE_FUNCTION = 'harness::app::picture'
const APP_PICTURES_FUNCTION = 'harness::app::pictures'
/** The browser worker's queue, its start and the page: longer than the harness waits. */
const DRAW_TIMEOUT_MS = 200_000

export type NoPictureReason =
  | 'needs_internet'
  | 'unread'
  | 'no_browser'
  | 'no_chromium'
  | 'no_sandbox'
  | 'too_big'
  | 'too_slow'
  | 'too_many'
  | 'left_its_page'
  | 'empty'
  | 'withheld'
  | 'failed'

export interface AppPicture {
  server: string
  picture?: {
    attachment_id: string
    width: number
    height: number
    cut: boolean
    reduced: boolean
  }
  reason?: NoPictureReason
  left_out?: string[]
}

export type AppPictureState =
  | { phase: 'none' }
  | { phase: 'drawing' }
  | { phase: 'done'; app: AppPicture }

const NONE: AppPictureState = { phase: 'none' }
const DRAWING: AppPictureState = { phase: 'drawing' }

const states = new Map<string, AppPictureState>()
const sessions = new Map<string, Promise<void>>()
const listeners = new Set<() => void>()

const keyOf = (sessionId: string, entryId: string) => `${sessionId}/${entryId}`

let changes = 0
const version = () => changes

function put(key: string, state: AppPictureState): void {
  states.set(key, state)
  changes++
  for (const listener of listeners) listener()
}

function readKept(sessionId: string): Promise<void> {
  const reading = sessions.get(sessionId)
  if (reading) return reading
  const read = (async () => {
    try {
      const client = await getIiiClient()
      const { pictures } = await client.call<{
        pictures: Record<string, AppPicture>
      }>(APP_PICTURES_FUNCTION, { session_id: sessionId })
      for (const [entryId, app] of Object.entries(pictures))
        put(keyOf(sessionId, entryId), { phase: 'done', app })
    } catch {
      // Asked again with the next call that is shown.
      sessions.delete(sessionId)
    }
  })()
  sessions.set(sessionId, read)
  return read
}

/** Reads what is kept for the session, and draws this call's app if nothing is. */
export async function requestAppPicture(input: {
  sessionId: string
  entryId: string
  functionId: string
  dark: boolean
  again?: boolean
}): Promise<void> {
  const { sessionId, entryId, functionId, dark, again = false } = input
  const { appTools } = getChatCapabilities()
  const key = keyOf(sessionId, entryId)
  await readKept(sessionId)
  const now = states.get(key)
  if (now?.phase === 'drawing' || (now?.phase === 'done' && !again)) return
  if (!appTools.includes(functionId) && !now) return
  put(key, DRAWING)
  try {
    const client = await getIiiClient()
    const app = await client.call<AppPicture | null>(
      APP_PICTURE_FUNCTION,
      { session_id: sessionId, entry_id: entryId, dark, again },
      { timeoutMs: DRAW_TIMEOUT_MS },
    )
    put(key, app ? { phase: 'done', app } : NONE)
  } catch {
    put(key, now ?? NONE)
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** What is known of this call's picture. `none` until something is. */
export function useAppPicture(
  sessionId: string | undefined,
  entryId: string | undefined,
): AppPictureState {
  const read = () =>
    (sessionId && entryId && states.get(keyOf(sessionId, entryId))) || NONE
  return useSyncExternalStore(subscribe, read, read)
}

/**
 * Says of a finished call whether it brings an app, so that it stays in sight
 * when its group is folded: its tool names one, or a picture is kept.
 */
export function useBringsAnApp(): (call: {
  functionId: string
  sessionId?: string
  resultEntryId?: string
}) => boolean {
  const { appPictures, appTools } = useKnownChatCapabilities()
  const known = useSyncExternalStore(subscribe, version, version)
  // biome-ignore lint/correctness/useExhaustiveDependencies: `known` says that `states` changed
  return useCallback(
    (call) =>
      appPictures &&
      call.functionId.startsWith('mcp::') &&
      call.resultEntryId !== undefined &&
      (appTools.includes(call.functionId) ||
        (call.sessionId !== undefined &&
          states.has(keyOf(call.sessionId, call.resultEntryId)))),
    [appPictures, appTools, known],
  )
}

/** Whether pictures are asked for at all: the harness can draw them. */
export function useAppPictures(): boolean {
  return useKnownChatCapabilities().appPictures
}

/** For the tests. */
export function resetAppPictures(): void {
  states.clear()
  sessions.clear()
}
