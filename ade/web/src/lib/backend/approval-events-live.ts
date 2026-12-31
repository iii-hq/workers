/**
 * Live observers of approval-gate's pending-inbox events, scoped to one
 * session, plus the catch-up read. Replaces the `agent::events`
 * `turn_state_changed` / `awaiting_approval[]` mirror: the gate calls
 * `approval::on-pending-created` / `approval::on-pending-resolved` for each
 * held call, and `approval::list-pending` rebuilds the inbox after a
 * reconnect.
 *
 * Same two-step observer + `iii::` handler-prefix convention as
 * `lib/sessions/events.ts` and `turn-events-live.ts`; iii applies the
 * `input.session_id` filter before delivery.
 */

import type { IiiClient } from '@/lib/iii-client'
import type { Conversation } from '@/types/chat'
import type {
  PendingApprovalRecord,
  PendingResolvedEvent,
} from '@/types/iii-agent-event'

const CREATED_FN = 'iii::console::approval_pending_created'
const RESOLVED_FN = 'iii::console::approval_pending_resolved'
const ON_PENDING_CREATED_FN = 'approval::on-pending-created'
const ON_PENDING_RESOLVED_FN = 'approval::on-pending-resolved'

type ClientSubset = Pick<IiiClient, 'browserId' | 'on' | 'observe'>

export interface ApprovalEventHandlers {
  onCreated: (record: PendingApprovalRecord) => void
  onResolved: (event: PendingResolvedEvent) => void
}

type PendingApprovalIdentity = Pick<
  PendingApprovalRecord,
  'session_id' | 'function_call_id'
>

/** Stable inbox slot shared by each approval stage for one function call. */
export function pendingApprovalKey(record: PendingApprovalIdentity): string {
  return `${record.session_id}:${record.function_call_id}`
}

/**
 * Revision within an inbox slot. A generic approval can transition into a
 * filesystem approval without changing its function-call id, so deduping by
 * slot alone hides the follow-up prompt until refresh.
 */
export function pendingApprovalRevision(record: PendingApprovalRecord): string {
  return JSON.stringify([
    record.pending_at,
    record.function_id,
    record.kind ?? 'function',
    record.access_request?.requested_root ?? null,
    record.access_request?.attempted_path ?? null,
    record.access_request?.error_code ?? null,
  ])
}

/**
 * Record a pending revision; false means this exact event was already seen,
 * or a later hold of the slot: a slow list-pending reply can bring the one
 * before it.
 */
export function acceptPendingApprovalRevision(
  seen: Map<string, PendingApprovalRecord>,
  record: PendingApprovalRecord,
): boolean {
  const key = pendingApprovalKey(record)
  const last = seen.get(key)
  if (
    last &&
    (last.pending_at > record.pending_at ||
      pendingApprovalRevision(last) === pendingApprovalRevision(record))
  )
    return false
  seen.set(key, record)
  return true
}

function bind<P>(
  client: ClientSubset,
  handlerFn: string,
  functionId: string,
  sessionId: string | undefined,
  onEvent: (payload: P) => void,
): () => void {
  const off = client.on(handlerFn, (payload: unknown) => {
    if (!payload || typeof payload !== 'object') return
    // The handler id is shared by every live stream (client.on fans out);
    // each observer's filter names one session, so another session's
    // events also land here — drop them.
    const sid = (payload as { session_id?: unknown }).session_id
    if (sessionId !== undefined && typeof sid === 'string' && sid !== sessionId)
      return
    onEvent(payload as P)
  })
  const offObserver = client.observe(
    {
      function_id: functionId,
      ...(sessionId
        ? { filters: { 'input.session_id': { $eq: sessionId } } }
        : {}),
    },
    `${handlerFn}::${client.browserId}`,
  )
  return () => {
    off()
    try {
      offObserver()
    } catch {
      // SDK already disposed; nothing to do.
    }
  }
}

/**
 * Observe `approval::on-pending-created` + `approval::on-pending-resolved`
 * for one session. Returns a cleanup that drops both handlers and disposes
 * both observers.
 */
export function startApprovalEventsSubscription(
  client: ClientSubset,
  sessionId: string | undefined,
  handlers: ApprovalEventHandlers,
): () => void {
  const offs = [
    bind<PendingApprovalRecord>(
      client,
      CREATED_FN,
      ON_PENDING_CREATED_FN,
      sessionId,
      handlers.onCreated,
    ),
    bind<PendingResolvedEvent>(
      client,
      RESOLVED_FN,
      ON_PENDING_RESOLVED_FN,
      sessionId,
      handlers.onResolved,
    ),
  ]
  return () => {
    for (const off of offs) off()
  }
}

/**
 * Catch-up read of the pending inbox for one session — the reconnect path.
 * Returns the held calls (ordered by `pending_at` ascending); empty when the
 * gate is absent or unreachable (best-effort).
 */
export async function listPendingApprovals(
  client: Pick<IiiClient, 'call'>,
  sessionId?: string,
): Promise<PendingApprovalRecord[]> {
  return (await readPendingApprovals(client, sessionId)).records
}

/** The same, and whether that is all of them: only then does a call that isn't
 * among them not wait. */
export async function readPendingApprovals(
  client: Pick<IiiClient, 'call'>,
  sessionId?: string,
): Promise<{ records: PendingApprovalRecord[]; complete: boolean }> {
  const res = await client.call<{
    pending?: PendingApprovalRecord[]
    next_cursor?: string | null
  }>(
    'approval::list-pending',
    sessionId ? { session_id: sessionId } : { limit: 500 },
  )
  return Array.isArray(res?.pending)
    ? { records: res.pending, complete: !res.next_cursor }
    : { records: [], complete: false }
}

/**
 * Follow the calls that wait: the gate's events and, to begin with, its list.
 * `onListed` comes once, when that list was whole, with all that wait then
 * (`callKey` and turn): a call that isn't among them was decided or stopped.
 */
export function watchPendingApprovals(
  client: ClientSubset & Pick<IiiClient, 'call'>,
  sessionId: string | undefined,
  on: {
    /** Also for a record marked `approved`: that call runs. */
    onPending: (record: PendingApprovalRecord) => void
    onResolved: (event: PendingResolvedEvent) => void
    onListed: (held: ReadonlyMap<string, string>) => void
    onListFailed: (error: unknown) => void
  },
): () => void {
  let stopped = false
  const seen = new Map<string, PendingApprovalRecord>()
  const held = new Map<string, string>()
  // What the events said while the list was on its way is newer than the list.
  const newest = new Map<string, number>()
  const pending = (record: PendingApprovalRecord) => {
    const key = pendingApprovalKey(record)
    newest.set(key, record.pending_at)
    if (record.approved) {
      held.delete(key)
      on.onPending(record)
      return
    }
    held.set(key, record.turn_id)
    if (acceptPendingApprovalRevision(seen, record)) on.onPending(record)
  }
  const stop = startApprovalEventsSubscription(client, sessionId, {
    onCreated: pending,
    onResolved: (event) => {
      const key = pendingApprovalKey(event)
      seen.delete(key)
      held.delete(key)
      newest.set(key, event.resolved_at)
      on.onResolved(event)
    },
  })
  readPendingApprovals(client, sessionId).then(({ records, complete }) => {
    if (stopped) return
    for (const record of records) {
      const known = newest.get(pendingApprovalKey(record))
      if (known === undefined || known < record.pending_at) pending(record)
    }
    if (complete) on.onListed(held)
  }, on.onListFailed)
  return () => {
    stopped = true
    stop()
  }
}

/**
 * True when an approval's owning session is the active conversation or one of
 * its descendants. The pending record's denormalized parent handles the
 * creation race for direct children; the live conversation tree resolves
 * deeper descendants without requiring a root id to be persisted separately.
 */
export function approvalBelongsToConversationTree(
  approval: Pick<PendingApprovalRecord, 'session_id' | 'session_metadata'>,
  rootSessionId: string,
  conversations: ReadonlyArray<Pick<Conversation, 'id' | 'parentId'>>,
): boolean {
  if (approval.session_id === rootSessionId) return true

  const parentById = new Map(
    conversations.map((conversation) => [
      conversation.id,
      conversation.parentId,
    ]),
  )
  const recordParent = approval.session_metadata?.parent_session_id
  let current =
    typeof recordParent === 'string'
      ? recordParent
      : parentById.get(approval.session_id)
  const visited = new Set<string>()
  while (current && !visited.has(current)) {
    if (current === rootSessionId) return true
    visited.add(current)
    current = parentById.get(current)
  }
  return false
}
