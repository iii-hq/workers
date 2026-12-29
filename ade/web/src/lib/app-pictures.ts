/**
 * The pictures of MCP Apps (`harness::app::picture`), one store per tab.
 *
 * A session's kept pictures are read once, when its first call of an MCP
 * server is shown. That is also how a call whose server is gone still has its
 * picture. A call without one is drawn when it is asked for: the harness reads
 * and draws the app, keeps the picture, and answers the next asker with it.
 */
import { errorCode } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useSyncExternalStore } from 'react'
import {
  getChatCapabilities,
  useKnownChatCapabilities,
} from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'

export const APP_PICTURE_FUNCTION = 'harness::app::picture'
const APP_PICTURES_FUNCTION = 'harness::app::pictures'
const APP_SERVERS_FUNCTION = 'harness::app::servers'
const APP_CHOOSE_FUNCTION = 'harness::app::choose'
/** The browser worker's queue, its start and the page: longer than the harness waits. */
const DRAW_TIMEOUT_MS = 200_000

export type NoPictureReason =
  | 'needs_internet'
  | 'unread'
  | 'no_browser'
  | 'no_answer'
  | 'no_chromium'
  | 'no_sandbox'
  | 'too_big'
  | 'too_slow'
  | 'too_many'
  | 'left_its_page'
  | 'empty'
  | 'withheld'
  | 'server_changed'
  | 'failed'

export interface AppPicture {
  server: string
  /** Where the server's functions are. */
  namespace?: string
  picture?: {
    attachment_id: string
    width: number
    height: number
    cut: boolean
    reduced: boolean
    /** The app never asked for its call. */
    unasked?: boolean
  }
  /** Another server stands behind the name: what the person is asked. */
  changed?: { identity: string; read: boolean }
  reason?: NoPictureReason
  left_out?: string[]
}

type AppChoice = 'show' | 'dont_show'

interface AppServerRow {
  server: string
  namespace: string
  /** Absent while the setting for all servers counts. */
  choice?: AppChoice
  changed: boolean
  identity?: string
}

export type AppPictureState =
  | { phase: 'none' }
  /** It can be drawn, when the person asks for it. */
  | { phase: 'offered' }
  | { phase: 'drawing' }
  /** Nobody answered. Asking again can help. */
  | { phase: 'failed' }
  | { phase: 'done'; app: AppPicture }

const NONE: AppPictureState = { phase: 'none' }
const OFFERED: AppPictureState = { phase: 'offered' }
const DRAWING: AppPictureState = { phase: 'drawing' }
const FAILED: AppPictureState = { phase: 'failed' }

const states = new Map<string, AppPictureState>()
const sessions = new Map<string, Promise<void>>()
/** What takes a "Don't show" of this tab back, by server. */
const hidden = new Map<string, () => Promise<void>>()
const listeners = new Set<() => void>()

const serverOf = (app: AppPicture) => `${app.namespace}/${app.server}`
const keyOf = (sessionId: string, entryId: string) => `${sessionId}/${entryId}`

let changes = 0
const version = () => changes

function tell(): void {
  changes++
  for (const listener of listeners) listener()
}

function put(key: string, state: AppPictureState): void {
  states.set(key, state)
  tell()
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
  if (now?.phase === 'drawing') return
  if ((now?.phase === 'done' || now?.phase === 'offered') && !again) return
  if (!appTools.includes(functionId) && !now) return
  put(key, DRAWING)
  const before = new Map(hidden)
  try {
    const client = await getIiiClient()
    const app = await client.call<AppPicture | null>(
      APP_PICTURE_FUNCTION,
      { session_id: sessionId, entry_id: entryId, dark, again },
      { timeoutMs: DRAW_TIMEOUT_MS },
    )
    // The harness says nothing of a hidden server's app: a "Don't show" from
    // before this call was taken back elsewhere.
    const server = app && serverOf(app)
    if (server && hidden.get(server) === before.get(server))
      hidden.delete(server)
    put(key, app ? { phase: 'done', app } : NONE)
  } catch {
    put(key, now?.phase === 'done' ? now : FAILED)
  }
}

async function choose(
  { server, namespace }: AppPicture,
  choice: AppChoice | null,
  identity?: string,
): Promise<void> {
  const client = await getIiiClient()
  await client.call(APP_CHOOSE_FUNCTION, {
    server,
    namespace,
    choice,
    identity,
  })
  for (const [key, state] of states)
    if (
      state.phase === 'done' &&
      state.app.reason === 'server_changed' &&
      state.app.server === server &&
      state.app.namespace === namespace
    )
      put(key, choice === 'show' ? OFFERED : NONE)
}

/**
 * The person's answer when another server stands behind a known name: the
 * other calls that wait for it lose their line, and can be drawn after a yes.
 */
export const answerForServer = (app: AppPicture, choice: AppChoice) =>
  choose(app, choice, app.changed?.identity)

/** The harness refused a yes, for it was meant for another server. */
export const isAnotherServer = (error: unknown): boolean =>
  errorCode(error) === 'changed_again'

/** Stops showing this server's apps. {@link takesBack} undoes it. */
export async function hideServer(app: AppPicture): Promise<void> {
  const client = await getIiiClient()
  const { servers } = await client.call<{ servers: AppServerRow[] }>(
    APP_SERVERS_FUNCTION,
    {},
  )
  const before = servers.find(
    (row) => row.server === app.server && row.namespace === app.namespace,
  )
  await choose(app, 'dont_show')
  // Taking it back is no yes to a server the person doesn't know.
  const showed = before?.choice === 'show' && !before.changed
  hidden.set(serverOf(app), async () => {
    await choose(app, showed ? 'show' : null, before?.identity)
    hidden.delete(serverOf(app))
    tell()
  })
  tell()
}

/** Undoes this tab's "Don't show" for the app's server. Absent while there is none. */
export const takesBack = (app: AppPicture): (() => Promise<void>) | undefined =>
  hidden.get(serverOf(app))

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** {@link takesBack}, the same for all pictures of a server. */
export function useTakesBack(
  app: AppPicture,
): (() => Promise<void>) | undefined {
  const read = () => takesBack(app)
  return useSyncExternalStore(subscribe, read, read)
}

/**
 * Reads a session's kept pictures when its transcript has a call of an MCP
 * server, before any of its rows is shown: a folded group keeps a call with a
 * picture in sight, also when its server is gone.
 */
export function useKeptAppPictures(
  messages: readonly {
    role: string
    functionId?: string
    sessionId?: string
  }[],
): void {
  const { appPictures } = useKnownChatCapabilities()
  const sessionId = appPictures
    ? messages.find((call) => call.functionId?.startsWith('mcp::'))?.sessionId
    : undefined
  useEffect(() => {
    if (sessionId) void readKept(sessionId)
  }, [sessionId])
}

/** Whether this tool names an app now. */
export function useIsAppTool(functionId: string): boolean {
  return useKnownChatCapabilities().appTools.includes(functionId)
}

/** {@link useAppPicture}, once. */
export const appPictureState = (
  sessionId: string | undefined,
  entryId: string | undefined,
): AppPictureState =>
  (sessionId && entryId && states.get(keyOf(sessionId, entryId))) || NONE

/** What is known of this call's picture. `none` until something is. */
export function useAppPicture(
  sessionId: string | undefined,
  entryId: string | undefined,
): AppPictureState {
  const read = () => appPictureState(sessionId, entryId)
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
  hidden.clear()
}
