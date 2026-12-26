/**
 * React hooks shared by the Console and injected worker UI. Imports `react`,
 * which stays external in worker builds (the import map resolves it to the
 * Console's single React copy). Bundleable: `@iii-dev/console-ui/hooks`.
 */

import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { getDateTimeFormat, subscribeDateTimeFormat } from './date-time.mjs'
import { copyText, errorMessage } from './format.mjs'

/**
 * Container-driven "is this pane narrow?" — a ResizeObserver on the node,
 * not a viewport media query, so the same component adapts inside any pane
 * the Console gives it. Measures synchronously when the ref attaches (no
 * wide-mode flash); zero widths (display:none hosts) keep the last layout.
 */
export function useContainerNarrow({ below = 720 } = {}) {
  const [narrow, setNarrow] = useState(false)
  const observerRef = useRef(null)
  const ref = useCallback(
    (node) => {
      observerRef.current?.disconnect()
      observerRef.current = null
      if (!node) return
      const width = node.getBoundingClientRect().width
      if (width > 0) setNarrow(width < below)
      if (typeof ResizeObserver === 'undefined') return
      const observer = new ResizeObserver((entries) => {
        const next = entries[0]?.contentRect.width
        if (typeof next === 'number' && next > 0) setNarrow(next < below)
      })
      observer.observe(node)
      observerRef.current = observer
    },
    [below],
  )
  return { ref, narrow }
}

/** `value`, settled: updates only after `ms` without a change (remote search queries). */
export function useDebounce(value, ms = 200) {
  const [settled, setSettled] = useState(value)
  useEffect(() => {
    const id = setTimeout(() => setSettled(value), ms)
    return () => clearTimeout(id)
  }, [value, ms])
  return settled
}

/**
 * One drag/keyboard resizer for a split separator. The caller keeps
 * `role="separator"` and its `aria-value*` on the element and spreads the
 * returned handlers; pointer capture makes the drag survive leaving the
 * handle. Arrow keys step along the axis: Left/Up is -1, Right/Down is +1.
 */
export function useSplitDrag({ horizontal, begin, move, step }) {
  const dragRef = useRef(null)
  const coordinate = (event) => (horizontal ? event.clientX : event.clientY)
  const onPointerDown = (event) => {
    const origin = begin(event)
    if (origin === null) return
    dragRef.current = { start: coordinate(event), origin }
    event.preventDefault()
    event.currentTarget.setPointerCapture(event.pointerId)
  }
  const onPointerMove = (event) => {
    const drag = dragRef.current
    if (drag) move(drag.origin, coordinate(event) - drag.start)
  }
  const onPointerUp = (event) => {
    dragRef.current = null
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId)
    }
  }
  const onKeyDown = (event) => {
    const [back, forward] = horizontal ? ['ArrowLeft', 'ArrowRight'] : ['ArrowUp', 'ArrowDown']
    if (event.key !== back && event.key !== forward) return
    event.preventDefault()
    step(event.key === back ? -1 : 1, event)
  }
  return {
    onPointerDown,
    onPointerMove,
    onPointerUp,
    onPointerCancel: onPointerUp,
    onLostPointerCapture: onPointerUp,
    onKeyDown,
  }
}

/** `useState` mirrored to localStorage as JSON, best effort (private mode, quota). */
export function usePaneState(key, initial) {
  const [value, setValue] = useState(() => {
    try {
      const raw = window.localStorage.getItem(key)
      return raw === null ? initial : JSON.parse(raw)
    } catch {
      return initial
    }
  })
  const update = useCallback(
    (next) => {
      setValue((prev) => {
        const resolved = typeof next === 'function' ? next(prev) : next
        try {
          window.localStorage.setItem(key, JSON.stringify(resolved))
        } catch {
          // best effort
        }
        return resolved
      })
    },
    [key],
  )
  return [value, update]
}

/**
 * Click-to-copy with a `copied`/`failed` flash. A rapid second click
 * extends the flash instead of letting the first timer cut it short; the
 * timer is cleared on unmount.
 */
export function useCopyFlash(text, ms = 1400) {
  const [state, setState] = useState('idle')
  const timer = useRef(null)
  useEffect(
    () => () => {
      if (timer.current !== null) clearTimeout(timer.current)
    },
    [],
  )
  const copy = useCallback(() => {
    void copyText(text).then((ok) => {
      setState(ok ? 'copied' : 'failed')
      if (timer.current !== null) clearTimeout(timer.current)
      timer.current = setTimeout(() => {
        timer.current = null
        setState('idle')
      }, ms)
    })
  }, [text, ms])
  return { state, copy }
}

/** An event here only says "read again": its content stays in the engine unless the source asks for it. */
function signalOnly(source) {
  if (typeof source === 'string') return { function_id: source, capture: [] }
  return source.capture || source.deliver ? source : { ...source, capture: [] }
}

/**
 * Live worker data: `fetch()` once, re-fetch on every call of the observed
 * `sources` (a function id, or `{ function_id, args?, filters? }` for one
 * that takes args or a filtered feed; each observed with the one tab-scoped
 * handler `handlerId::<browserId>` as target), and once more when a lost
 * connection is back, since the events of the gap are not sent again.
 *
 * One read at a time: an event during a read asks for one more after it, and
 * the answer is shown. Events faster than the answers therefore never keep
 * the data from arriving. `refresh()` starts over: it drops the read in
 * flight, whose arguments may be old.
 *
 * There is no timer: while `live` is false (no observers, or no connection),
 * the data is re-read when the tab becomes visible or focused again.
 * `pollMs` is accepted for compatibility and ignored.
 */
export function useWorkerLive({ iii, sources, fetch, handlerId }) {
  const [data, setData] = useState(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState(null)
  const [observing, setObserving] = useState(false)
  const [connected, setConnected] = useState(true)
  // When the engine last said something: an event, or a good read.
  const [at, setAt] = useState(null)
  // The read whose answer counts, whether it is in flight, and whether an event came meanwhile.
  const seq = useRef(0)
  const reading = useRef(false)
  const again = useRef(false)

  const fetchRef = useRef(fetch)
  fetchRef.current = fetch

  const refresh = useCallback(() => {
    const mine = ++seq.current
    reading.current = true
    again.current = false
    setLoading(true)
    void Promise.resolve()
      .then(() => fetchRef.current())
      .then(
        (next) => {
          if (mine !== seq.current) return
          setData(next)
          setError(null)
          setAt(Date.now())
        },
        (err) => {
          if (mine !== seq.current) return
          setError(errorMessage(err))
        },
      )
      .finally(() => {
        if (mine !== seq.current) return
        reading.current = false
        if (again.current) refresh()
        else setLoading(false)
      })
  }, [])

  // biome-ignore lint/correctness/useExhaustiveDependencies: another client is another engine, read again
  useEffect(() => {
    refresh()
    return () => {
      seq.current++
    }
  }, [iii, refresh])

  // Keyed on the source list's contents so an inline array literal does
  // not observe again every render.
  const sourceKey = sources.map((s) => (typeof s === 'string' ? s : JSON.stringify(s))).join('\u0000')
  useEffect(() => {
    const offs = []
    let ok = sources.length > 0
    const onEvent = () => {
      setAt(Date.now())
      if (reading.current) again.current = true
      else refresh()
    }
    try {
      offs.push(iii.on(handlerId, onEvent))
      const target = `${handlerId}::${iii.browserId}`
      for (const source of sources) offs.push(iii.observe(signalOnly(source), target))
    } catch {
      // The client refused to observe — re-read on tab focus.
      ok = false
    }
    setObserving(ok)
    return () => {
      setObserving(false)
      for (const off of offs) {
        try {
          off()
        } catch {
          // already gone
        }
      }
    }
    // biome-ignore lint/correctness/useExhaustiveDependencies: sourceKey stands in for the array's contents
  }, [iii, handlerId, sourceKey, refresh])

  useEffect(() => {
    let had = false
    let lost = false
    return iii.addConnectionStateListener?.((state) => {
      const on = state === 'connected'
      setConnected(on)
      if (!on) {
        lost = had
        return
      }
      had = true
      // A read of the dead connection may never be answered: start over.
      if (lost) refresh()
      lost = false
    })
  }, [iii, refresh])

  const live = observing && connected

  // Without live observers, catch up when the person comes back to the tab
  // instead of re-reading on a timer.
  useEffect(() => {
    if (live || typeof window === 'undefined') return
    const onVisible = () => {
      if (typeof document !== 'undefined' && document.hidden) return
      refresh()
    }
    window.addEventListener('focus', onVisible)
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      window.removeEventListener('focus', onVisible)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [live, refresh])

  return { data, loading, error, live, connected, at, refresh }
}

export function useDateTimeFormat() {
  return useSyncExternalStore(subscribeDateTimeFormat, getDateTimeFormat, getDateTimeFormat)
}
