/**
 * Ephemeral context bridge between worker-owned chat renderers and
 * worker-owned workspace pages.
 *
 * `requestPanelOpen` stores the latest event before notifying the workspace,
 * so a page mounted by that request receives its context on first render. The
 * workspace layout stays host-owned; extensions only name a registered page
 * and provide JSON context.
 */

import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import type {
  JsonValue,
  PanelContextEvent,
  PanelOpenRequest,
  ScreenOpenRequest,
} from '@/types/injectable-ui'

type OpenListener = (event: PanelContextEvent) => void
type ScreenOpenListener = (request: ScreenOpenRequest) => void

let nextEventId = 1
let contexts = new Map<string, PanelContextEvent>()
/** The chat the person is using, told by the workspace. */
let askingChat: () => string | null = () => null
const contextListeners = new Set<() => void>()
const openListeners = new Set<OpenListener>()
const screenOpenListeners = new Set<ScreenOpenListener>()

function emitContexts(): void {
  for (const listener of [...contextListeners]) listener()
}

function subscribeContexts(listener: () => void): () => void {
  contextListeners.add(listener)
  return () => contextListeners.delete(listener)
}

/** The workspace says which chat an open without a named one comes from. */
export function setAskingChat(ask: () => string | null): void {
  askingChat = ask
}

function chatContextKey(pageId: string, conversationId: string): string {
  return JSON.stringify([pageId, conversationId])
}

/** Called by an injectable Host. Context is intentionally JSON-only. */
export function requestPanelOpen(request: PanelOpenRequest): PanelContextEvent {
  const event: PanelContextEvent = {
    id: nextEventId++,
    pageId: request.pageId,
    context: request.context ?? null,
    conversationId: request.conversationId ?? askingChat(),
  }
  contexts = new Map(contexts).set(request.pageId, event)
  if (event.conversationId)
    contexts.set(chatContextKey(event.pageId, event.conversationId), event)
  emitContexts()
  for (const listener of [...openListeners]) listener(event)
  return event
}

/** Called by an injectable Host: place any workspace screen from this browser. */
export function requestScreenOpen(request: ScreenOpenRequest): void {
  for (const listener of [...screenOpenListeners]) listener(request)
}

/** The workspace subscribes here to place or reuse the requested screen. */
export function subscribeScreenOpen(listener: ScreenOpenListener): () => void {
  screenOpenListeners.add(listener)
  return () => screenOpenListeners.delete(listener)
}

/** The workspace subscribes here to place or reuse the requested page. */
export function subscribePanelOpen(listener: OpenListener): () => void {
  openListeners.add(listener)
  return () => openListeners.delete(listener)
}

/** The latest context for a page; with `conversationId`, that chat's latest. */
export function getPanelContext(
  pageId: string,
  conversationId?: string,
): PanelContextEvent<JsonValue> | undefined {
  return contexts.get(
    conversationId ? chatContextKey(pageId, conversationId) : pageId,
  )
}

/** Reactive latest context for a mounted injected page. */
export function usePanelContext(
  pageId: string,
  conversationId?: string,
): PanelContextEvent<JsonValue> | undefined {
  const getSnapshot = useCallback(
    () => getPanelContext(pageId, conversationId),
    [pageId, conversationId],
  )
  return useSyncExternalStore(subscribeContexts, getSnapshot, () => undefined)
}

/** The last event each chat's pane was given, so a page that comes back with
    its chat does not run it again (open the file, start the terminal). */
const deliveredToPane = new Map<string, number>()

/** The panes on screen were stand-ins: what they got is still to be given. */
export function forgetDeliveredContexts(): void {
  deliveredToPane.clear()
}

/**
 * `event`, unless the pane had it before its page was last taken off screen.
 * `source` is whose events the pane gets: one chat's, or every chat's
 * (`null`). A shared page gets the latest again when it mounts, as it always
 * did. When the source changes under a page, what was sent before is old, also
 * for the page that comes back later. `ready` is false while no page is there
 * to take it: what waits for one goes on waiting, whoever the pane is given to.
 */
export function useFreshContext(
  paneId: string,
  event: PanelContextEvent<JsonValue> | undefined,
  source: string | null = null,
  ready = true,
): PanelContextEvent<JsonValue> | undefined {
  const [seen, setSeen] = useState(() => ({
    source,
    upTo: source === null ? 0 : (deliveredToPane.get(paneId) ?? 0),
  }))
  const waitingRef = useRef(0)
  const id = event?.id ?? 0
  if (seen.source !== source) {
    const waits = !ready && id > 0 && id === waitingRef.current
    setSeen({ source, upTo: waits ? id - 1 : nextEventId - 1 })
  }
  const fresh = seen.source === source && id > seen.upTo
  const given = fresh && ready ? id : seen.source === null ? 0 : seen.upTo
  useEffect(() => {
    if (paneId && given > (deliveredToPane.get(paneId) ?? 0))
      deliveredToPane.set(paneId, given)
  }, [paneId, given])
  useEffect(() => {
    const had = deliveredToPane.get(paneId) ?? 0
    waitingRef.current = fresh && !ready && id > had ? id : 0
  }, [paneId, id, fresh, ready])
  return fresh ? event : undefined
}

/** Test-only reset; exported to keep the store deterministic in unit tests. */
export function resetPanelContextForTests(): void {
  nextEventId = 1
  contexts = new Map()
  deliveredToPane.clear()
  askingChat = () => null
  contextListeners.clear()
  openListeners.clear()
  screenOpenListeners.clear()
}
