import { useCallback, useEffect, useRef, useState } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import {
  hideTroubles,
  loadHiddenTroubles,
  saveHiddenTroubles,
  setTroubleWarnings,
  shownTroubles,
  type Trouble,
  troublesOf,
  useDisabledTroubleKinds,
  useHiddenTroubles,
} from '@/lib/machine-trouble'
import { subscribeObserved } from '@/lib/observe-events'
import { isWorkerPresent, useWorkerPresence } from './use-worker-presence'

const HOUR_MS = 3_600_000

export interface MachineTrouble {
  troubles: Trouble[]
  hideUntilOver: () => void
  hideForAnHour: () => void
  disableShown: () => void
}

/**
 * What the engine's machine runs out of now, without what was hidden on this
 * device. The `system` worker says it: a first event at once, then one when
 * something changes. It is asked too whenever it comes back, because events
 * of the time it was away are gone. Without the worker, or with one too old to say, the
 * observer waits and nothing shows.
 */
export function useMachineTrouble(enabled: boolean): MachineTrouble {
  const [troubles, setTroubles] = useState<Trouble[]>([])
  const hidden = useHiddenTroubles()
  const disabled = useDisabledTroubleKinds()
  const [now, setNow] = useState(() => Date.now())
  // A worker that stopped cannot say that a trouble is over.
  const present = isWorkerPresent(
    useWorkerPresence({
      workerName: 'system',
      watchFnId: 'iii::console::system-worker-watch',
      enabled,
    }),
  )

  // Told so far: the answer to a call is old once an event came after it was
  // asked. The worker's clock says nothing, it can be set back.
  const told = useRef(0)
  const take = useCallback((event: unknown) => {
    told.current += 1
    setNow(Date.now())
    setTroubles(troublesOf(event))
  }, [])

  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    let dispose: (() => void) | undefined
    subscribeObserved<unknown>('system::on-trouble', {}, take, {
      handler: 'iii::console::machine-trouble',
    })
      .then((off) => {
        if (cancelled) off()
        else dispose = off
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
      dispose?.()
    }
  }, [enabled, take])

  useEffect(() => {
    if (!enabled) return
    if (!present) {
      setTroubles([])
      return
    }
    let cancelled = false
    const asked = told.current
    getIiiClient()
      .then((client) => client.call('system::trouble', {}))
      .then((event) => {
        if (!cancelled && told.current === asked) take(event)
      })
      // A worker from before this function: nothing to show.
      .catch(() => undefined)
    return () => {
      cancelled = true
    }
  }, [enabled, present, take])

  // Show again when an hour is over.
  useEffect(() => {
    const due = hidden
      .map((hide) => hide.until)
      .filter((until) => until !== null && until > now)
    if (due.length === 0) return
    const timer = window.setTimeout(
      () => setNow(Date.now()),
      Math.min(...(due as number[])) - Date.now() + 50,
    )
    return () => window.clearTimeout(timer)
  }, [hidden, now])

  const shown = shownTroubles(troubles, hidden, now).filter(
    (trouble) => !disabled.includes(trouble.kind),
  )
  const hide = (until: number | null) => {
    const at = Date.now()
    saveHiddenTroubles(hideTroubles(loadHiddenTroubles(), shown, until, at))
    setNow(at)
  }

  return {
    troubles: shown,
    hideUntilOver: () => hide(null),
    hideForAnHour: () => hide(Date.now() + HOUR_MS),
    disableShown: () =>
      setTroubleWarnings(
        shown.map((t) => t.kind),
        false,
      ),
  }
}
