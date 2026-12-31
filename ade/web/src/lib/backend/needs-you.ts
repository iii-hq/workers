/**
 * What waits on the person, across every session: the harness's Needs-you
 * index (`harness/README.md`, "Needs-you index"). One read for the whole chat
 * list, and one doorbell that says when to read it again.
 */

import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import type { IiiClient } from '@/lib/iii-client'
import type { ChatNeed } from '@/types/chat'

const LIST_FN = 'harness::needs-you::list'
const CHANGED_FN = 'harness::on-needs-you'
/** The index lives in memory: a harness that starts again begins it anew. */
const READY_FN = 'harness::on-ready'
const READ_TIMEOUT_MS = 10_000
const CHANGED_HANDLER = 'iii::console::needs_you_changed'

/**
 * What each kind of item asks for. `relay_failed` is left out on purpose: it
 * stays until somebody retries, however far the chat has gone on since.
 */
const NEED_OF_KIND: ReadonlyMap<unknown, ChatNeed> = new Map([
  ['permission', 'approval'],
  ['trust', 'approval'],
  ['message', 'approval'],
  ['approval', 'approval'],
  ['question', 'input'],
  ['terminal', 'input'],
  ['action', 'action'],
])

const STRENGTH: Record<ChatNeed, number> = {
  // Any question comes first, also iii's own, which leaves its agent at work.
  action: 1,
  question: 2,
  input: 3,
  approval: 4,
}

/** One thing a person is asked for. */
export interface NeedItem {
  /** Names it and when it was asked: some come again under the id they had. */
  id: string
  sessionId: string
  /** The chat at the top of the session's tree. */
  rootId: string
  need: ChatNeed
  /** The chat at the top shows it too, and can answer it. */
  inRoot: boolean
  /** Epoch ms, on the harness's clock. */
  since: number
}

/** What each session waits for. */
export type NeedsYou = Map<string, ChatNeed> & {
  /** Every item behind it. */
  items?: readonly NeedItem[]
}

interface NeedsYouRow {
  id?: unknown
  since_ms?: unknown
  session_id?: unknown
  root_session_id?: unknown
  kind?: unknown
  harness?: unknown
}

/**
 * Every session with something that waits on the person, keyed by session
 * id, by the strongest one: its agent is held for an approval, then for an
 * input. iii's own agent asks a question and goes on working.
 * A call the gate holds for a sub-agent marks its root chat too, which shows
 * the request and can allow it; a card is answered only in its own chat. So
 * does what only the person can do, which they do in no chat at all.
 */
export async function listNeedsYou(
  client: Pick<IiiClient, 'call'>,
): Promise<NeedsYou> {
  const response = await client.call<{ items?: NeedsYouRow[] } | null>(
    LIST_FN,
    {},
    // A read lost with the socket must not hold up the ones after it.
    { timeoutMs: READ_TIMEOUT_MS },
  )
  const needs = new Map<string, ChatNeed>()
  const items: NeedItem[] = []
  for (const item of response?.items ?? []) {
    const { session_id, root_session_id, kind, harness } = item
    const goesOn = kind === 'question' && harness === DEFAULT_HARNESS_ID
    const need = goesOn ? 'question' : NEED_OF_KIND.get(kind)
    if (!need) continue
    if (typeof session_id === 'string' && typeof item.id === 'string') {
      const since = typeof item.since_ms === 'number' ? item.since_ms : 0
      items.push({
        id: `${item.id}:${since}`,
        sessionId: session_id,
        rootId:
          typeof root_session_id === 'string' ? root_session_id : session_id,
        need,
        inRoot: kind === 'approval',
        since,
      })
    }
    const chats =
      kind === 'approval' || kind === 'action'
        ? [session_id, root_session_id]
        : [session_id]
    for (const id of chats) {
      if (typeof id !== 'string') continue
      const known = needs.get(id)
      if (!known || STRENGTH[need] > STRENGTH[known]) needs.set(id, need)
    }
  }
  return Object.assign(needs, { items })
}

/**
 * Observe `harness::on-needs-you` for every session, and the harness starting
 * again. The events may arrive out of order, so they only say to read the list
 * again. Returns a cleanup.
 */
export function startNeedsYouSubscription(
  client: Pick<IiiClient, 'browserId' | 'on' | 'observe'>,
  onChanged: () => void,
): () => void {
  const off = client.on(CHANGED_HANDLER, () => onChanged())
  const observers = [CHANGED_FN, READY_FN].map((function_id) =>
    client.observe({ function_id }, `${CHANGED_HANDLER}::${client.browserId}`),
  )
  return () => {
    off()
    for (const offObserver of observers) {
      try {
        offObserver()
      } catch {
        // SDK already disposed; nothing to do.
      }
    }
  }
}
