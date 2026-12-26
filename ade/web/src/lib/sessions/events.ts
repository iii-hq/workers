/**
 * Live observers of session-manager's six event functions: register a
 * browser-local handler, then observe the function with that handler as the
 * target. Delivery is at-least-once and unordered — consumers reconcile by
 * `revision` per entry and treat reads as the source of truth.
 *
 * Two granularities:
 * - `subscribeSessionDirectory`: sidebar-level events (created, meta-updated,
 *   status-changed, deleted) across ALL sessions.
 * - `subscribeSessionTranscript`: message-added / message-updated for ONE
 *   session (an `input.session_id` filter iii applies before delivery).
 *
 * Handler ids carry the `iii::` prefix so delivery spans are tagged internal
 * and hidden from the Traces view (same convention as turn-events-live).
 */

import type { IiiClient } from '@/lib/iii-client'
import { LATE_DELIVERY_MS } from '@/lib/late-delivery'
import { type StoredMessage, streamedReplies } from './streamed'
import type {
  MessageAddedEvent,
  MessageStreamedEvent,
  MessageUpdatedEvent,
  MetaUpdatedEvent,
  SessionCreatedEvent,
  SessionDeletedEvent,
  SessionFunction,
  StatusChangedEvent,
} from './types'

const HANDLER_BASE = 'iii::console::session'
let transcriptSubscriptionSequence = 0

type ClientSubset = Pick<IiiClient, 'browserId' | 'on' | 'observe'>
type OnState = NonNullable<Parameters<IiiClient['observe']>[3]>

function bind<P>(
  client: ClientSubset,
  functionId: SessionFunction,
  filters: Record<string, unknown> | undefined,
  onEvent: (payload: P) => void,
  /** Distinguishes per-session observers from the global ones. */
  scope: string,
  onState?: OnState,
): (handlerStaysMs?: number) => void {
  const localFnId = `${HANDLER_BASE}_${functionId.replace(/::/g, '_')}_${scope}`
  const offHandler = client.on(localFnId, (payload: unknown) => {
    if (payload && typeof payload === 'object') onEvent(payload as P)
  })
  let on = true
  // `on()` registers under `<fn>::<browserId>`; the observer targets that id.
  let offObserver: () => void
  try {
    offObserver = client.observe(
      { function_id: functionId, ...(filters ? { filters } : {}) },
      `${localFnId}::${client.browserId}`,
      undefined,
      // One that was on its way when this ended would start observers anew.
      onState && ((state) => on && onState(state)),
    )
  } catch (error) {
    offHandler()
    throw error
  }
  let leaving: ReturnType<typeof setTimeout> | undefined
  return (handlerStaysMs) => {
    if (!handlerStaysMs) {
      clearTimeout(leaving)
      offHandler()
    }
    if (!on) return
    on = false
    if (handlerStaysMs) leaving = setTimeout(offHandler, handlerStaysMs)
    try {
      offObserver()
    } catch {
      // SDK already disposed; nothing to do.
    }
  }
}

export interface SessionDirectoryHandlers {
  onCreated?: (event: SessionCreatedEvent) => void
  onMetaUpdated?: (event: MetaUpdatedEvent) => void
  onStatusChanged?: (event: StatusChangedEvent) => void
  onDeleted?: (event: SessionDeletedEvent) => void
}

/** Sidebar-level subscription across all sessions. Returns a cleanup fn. */
export function subscribeSessionDirectory(
  client: ClientSubset,
  handlers: SessionDirectoryHandlers,
): () => void {
  const offs: Array<() => void> = []
  if (handlers.onCreated) {
    offs.push(
      bind(client, 'session::on-created', undefined, handlers.onCreated, 'dir'),
    )
  }
  if (handlers.onMetaUpdated) {
    offs.push(
      bind(
        client,
        'session::on-meta-updated',
        undefined,
        handlers.onMetaUpdated,
        'dir',
      ),
    )
  }
  if (handlers.onStatusChanged) {
    offs.push(
      bind(
        client,
        'session::on-status-changed',
        undefined,
        handlers.onStatusChanged,
        'dir',
      ),
    )
  }
  if (handlers.onDeleted) {
    offs.push(
      bind(client, 'session::on-deleted', undefined, handlers.onDeleted, 'dir'),
    )
  }
  return () => {
    for (const off of offs) off()
  }
}

export interface SessionTranscriptHandlers {
  onMessageAdded: (event: MessageAddedEvent) => void
  onMessageUpdated: (event: MessageUpdatedEvent) => void
}

/**
 * Transcript subscription for one session. `onMessageUpdated` gets full
 * message snapshots; reconcile by keeping the highest `revision` per entry.
 *
 * A reply that streams is written several times a second. A session-manager
 * that has `session::on-message-streamed` sends only what each write changed,
 * put together here; the whole copies are then left out until the reply ends.
 * With an older one that observer never becomes active and nothing changes.
 */
export function subscribeSessionTranscript(
  client: ClientSubset & Pick<IiiClient, 'call'>,
  sessionId: string,
  handlers: SessionTranscriptHandlers,
): () => void {
  const filters = { 'input.session_id': { $eq: sessionId } }
  // Several chat panels can observe different sessions at once. Handler ids
  // must therefore be unique per observer; reusing one `live` scope made
  // the second subscription replace/collide with the first in the browser
  // SDK even though their filters differed.
  const scope = `live_${++transcriptSubscriptionSequence}`
  const guard =
    <P extends { session_id: string }>(fn: (event: P) => void) =>
    (event: P) => {
      // Defense-in-depth: the observer's filter is already session-scoped.
      if (event.session_id === sessionId) fn(event)
    }
  const replies = streamedReplies({
    sessionId,
    read: async (entryId) => {
      const answer = await client.call<{ entry?: StoredMessage } | null>(
        'session::get-message',
        { session_id: sessionId, entry_id: entryId },
        { timeoutMs: 10_000 },
      )
      return answer?.entry?.message ? answer.entry : null
    },
    onUpdate: handlers.onMessageUpdated,
  })
  const onUpdated = guard((event: MessageUpdatedEvent) => {
    replies.whole(event.entry_id, event, event.timestamp)
    handlers.onMessageUpdated(event)
  })

  const offs: Array<() => void> = [() => replies.dispose()]
  const updated: ReturnType<typeof bind>[] = []
  let pieces = false
  let turn = 0
  const observeUpdated = () => {
    const older = [...updated]
    const everyWrite = !pieces
    updated.push(
      bind(
        client,
        'session::on-message-updated',
        everyWrite
          ? filters
          : { ...filters, 'input.message.streaming': { $ne: true } },
        onUpdated,
        `${scope}_${++turn}`,
        older.length > 0
          ? (state) => {
              // Not before: a write in between would reach neither. One that
              // is on its way to an old observer still arrives.
              if (state !== 'active') return
              for (const off of older) off(LATE_DELIVERY_MS)
              // Without pieces a write may have reached no observer until now.
              if (everyWrite) replies.readAgain()
            }
          : undefined,
      ),
    )
  }
  try {
    offs.push(
      bind(
        client,
        'session::on-message-added',
        filters,
        guard((event: MessageAddedEvent) => {
          if (event.message)
            replies.whole(
              event.entry_id,
              {
                revision: 0,
                message: event.message,
                origin: event.origin,
              },
              event.timestamp,
            )
          handlers.onMessageAdded(event)
        }),
        scope,
      ),
    )
    observeUpdated()
    offs.push(
      bind(
        client,
        'session::on-message-streamed',
        filters,
        guard((event: MessageStreamedEvent) => replies.piece(event)),
        scope,
        (state) => {
          if (state === 'disposed' || pieces === (state === 'active')) return
          pieces = state === 'active'
          observeUpdated()
        },
      ),
    )
  } catch (error) {
    // A failed later observer must not leak the first into every retry.
    for (const off of [...updated, ...offs]) off()
    throw error
  }
  return () => {
    for (const off of [...updated, ...offs]) off()
  }
}
