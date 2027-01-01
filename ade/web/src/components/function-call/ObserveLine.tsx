import {
  observeResponseSchema,
  safeParseResponse,
} from '@/components/chat/engine/parsers'
import { useRegisteredObserver } from '@/components/chat/RegisteredObserverStatus'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import { formatElapsed } from '@/lib/relative-time'

/** The observer a settled `harness::observe` made: null when it made none. */
export function observerOfCall(
  input: unknown,
  output: unknown,
): { id: string; once: boolean } | null {
  const made = safeParseResponse(observeResponseSchema, output)
  if (!made) return null
  const request = (input ?? {}) as {
    once?: unknown
    lifecycle?: { once?: unknown } | null
  }
  const once = made.once ?? request.once ?? request.lifecycle?.once
  return { id: made.observer_id, once: once === true }
}

/** "Active for 4m · recurring", under the observe that started it. */
export function ObserveLine({
  observer,
  createdAt,
}: {
  observer: { id: string; once: boolean }
  createdAt: number
}) {
  const state = useRegisteredObserver(observer.id)
  const now = useRelativeClock(state === 'active' ? createdAt : null)
  const age = formatElapsed(createdAt, now)
  const mode = observer.once ? 'once' : 'recurring'
  return (
    <span data-observer-registration-state={state}>
      {state === 'active'
        ? `${age && age !== 'just now' ? `Active for ${age}` : 'Active now'} · ${mode}`
        : state === 'ended'
          ? `Ended · ${mode}`
          : mode === 'once'
            ? 'Once'
            : 'Recurring'}
    </span>
  )
}
