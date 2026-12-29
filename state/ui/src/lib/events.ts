import { useCallback, useEffect, useId, useRef } from 'react'
import type { Host } from '@iii-dev/console-ui'

/** The observed function: one call per committed state change. */
export const ON_CHANGED_FN = 'state::on-changed'

/** The event `state::on-changed` returns per write. */
export interface StateEvent {
  type: 'state'
  event_type: 'state:created' | 'state:updated' | 'state:deleted'
  scope: string
  key: string
  order?: number
  old_value: unknown
  new_value: unknown
}

export type Subscribe = (listener: (e: StateEvent) => void) => () => void

/**
 * Observe `state::on-changed` for this component's lifetime and return a
 * `Subscribe` for descendants. Observed on mount, disposed on unmount — hot
 * reload disposes it with the page.
 */
export function useStateEventHub(host: Host, scope: string | null): Subscribe {
  const id = useId().replace(/[^a-z0-9]/gi, '')
  const handler = `iii::state-ui::events-${id}`
  const listenersRef = useRef<Set<(e: StateEvent) => void>>(new Set())
  useEffect(() => {
    if (scope === null) return
    const offHandler = host.iii.on<StateEvent>(handler, (event) => {
      if (!event || event.type !== 'state') return
      for (const listener of [...listenersRef.current]) listener(event)
    })
    const dispose = host.iii.observe(
      { function_id: ON_CHANGED_FN, filters: { 'input.scope': { $eq: scope } } },
      `${handler}::${host.iii.browserId}`,
    )
    return () => {
      dispose()
      offHandler()
    }
  }, [host, handler, scope])
  return useCallback((listener) => {
    listenersRef.current.add(listener)
    return () => {
      listenersRef.current.delete(listener)
    }
  }, [])
}

/** Latest-handler subscription helper — views attach for their lifetime. */
export function useStateEvents(
  subscribe: Subscribe,
  handler: (e: StateEvent) => void,
) {
  const ref = useRef(handler)
  ref.current = handler
  useEffect(() => subscribe((e) => ref.current(e)), [subscribe])
}
