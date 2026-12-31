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

/** What each session waits for, and since when as far as the harness says it:
 *  the newest of several. */
export type NeedsYou = Map<string, ChatNeed> & {
  since?: ReadonlyMap<string, number>
  /** For the root of each tree, when the newest came of what holds a sub-agent
   *  in it; `Infinity` for an approval, which nobody puts off. */
  below?: ReadonlyMap<string, number>
}

/** What the harness said last: `undefined` until it was asked. */
let wakes: boolean | undefined
const wakesListeners = new Set<() => void>()

/**
 * Whether the harness wakes a snoozed chat that needs the person
 * (`wakes_snoozed`). One from before it lists what waits, and lets it sleep.
 */
export const wakesSnoozed = (): boolean | undefined => wakes

export function subscribeWakesSnoozed(listener: () => void): () => void {
  wakesListeners.add(listener)
  return () => wakesListeners.delete(listener)
}

export function sayWakesSnoozed(now: boolean | undefined): void {
  if (wakes === now) return
  wakes = now
  for (const listener of wakesListeners) listener()
}

interface NeedsYouRow {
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
  const response = await client.call<{
    items?: NeedsYouRow[]
    wakes_snoozed?: unknown
  } | null>(
    LIST_FN,
    {},
    // A read lost with the socket must not hold up the ones after it.
    { timeoutMs: READ_TIMEOUT_MS },
  )
  const needs = new Map<string, ChatNeed>()
  sayWakesSnoozed(response?.wakes_snoozed === true)
  const since = new Map<string, number>()
  const below = new Map<string, number>()
  for (const item of response?.items ?? []) {
    const { session_id, root_session_id, kind, harness } = item
    const goesOn = kind === 'question' && harness === DEFAULT_HARNESS_ID
    const need = goesOn ? 'question' : NEED_OF_KIND.get(kind)
    if (!need) continue
    const chats =
      kind === 'approval' || kind === 'action'
        ? [session_id, root_session_id]
        : [session_id]
    for (const id of chats) {
      if (typeof id !== 'string') continue
      const known = needs.get(id)
      if (!known || STRENGTH[need] > STRENGTH[known]) needs.set(id, need)
      if (typeof item.since_ms === 'number')
        since.set(id, Math.max(since.get(id) ?? 0, item.since_ms))
    }
    if (typeof root_session_id !== 'string' || root_session_id === session_id)
      continue
    const came =
      need === 'approval'
        ? Infinity
        : (need === 'input' || need === 'action') &&
            typeof item.since_ms === 'number'
          ? item.since_ms
          : 0
    if (came > (below.get(root_session_id) ?? 0))
      below.set(root_session_id, came)
  }
  return Object.assign(
    needs,
    since.size > 0 ? { since } : {},
    below.size > 0 ? { below } : {},
  )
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
