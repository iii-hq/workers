/**
 * React hooks shared by the Console and injected worker UI. Imports `react`,
 * which stays external in worker builds (the import map resolves it to the
 * Console's single React copy). Bundleable: `@iii-dev/console-ui/hooks`.
 */

import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { getDateTimeFormat, subscribeDateTimeFormat } from './date-time.mjs'
import { copyText, errorMessage } from './format.mjs'
import { isUnanswered, memoryOf } from './remembered.mjs'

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

const NOT_SETTLED = { memory: null, key: undefined, answer: undefined, error: null }

/**
 * Live worker data: `fetch()` once, re-fetch on every call of the observed
 * `sources` (a function id, or `{ function_id, args?, filters? }` for one
 * that takes args or a filtered feed; each observed with the one tab-scoped
 * handler `handlerId::<browserId>` as target). There is no timer: while the
 * observers are missing (`live: false`), the data is re-read when the tab
 * becomes visible or focused again, and on `refresh()`. Stale responses are
 * dropped by a monotonic token; every observer is disposed on cleanup.
 * `pollMs` is accepted for compatibility and ignored.
 *
 * With `remember` (the read's name and everything its answer depends on) the
 * last answer stays in the tab's memory: the next visit shows it at once with
 * `fresh: false` and its `readAt`, while the page reads again. A changed key
 * reads again too, and never shows another key's data. A refused read clears
 * what was kept and what is shown; one that reached nobody changes neither.
 */
export function useWorkerLive({ iii, sources, fetch, handlerId, remember }) {
  const key = remember === undefined ? undefined : JSON.stringify(remember)
  const memory = key === undefined ? null : memoryOf(iii)
  // What an earlier read, of this visit or one before, left for this key.
  const [shows, setShows] = useState(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: shows is a re-run token (shown again after being hidden)
  const earlier = useMemo(() => memory?.recall(key) ?? null, [memory, key, shows])
  // What the last settled read of this key came to.
  // `answer`: undefined until one came, null once a refusal cleared it.
  const [settled, setSettled] = useState(NOT_SETTLED)
  const current = settled.memory === memory && settled.key === key ? settled : NOT_SETTLED
  const [reading, setReading] = useState(true)
  const [live, setLive] = useState(false)
  const [token, setToken] = useState(0)
  const seq = useRef(0)

  const fetchRef = useRef(fetch)
  fetchRef.current = fetch
  const refresh = useCallback(() => setToken((t) => t + 1), [])

  // What the page on screen asks for: a render that was given up asks nothing.
  const askedRef = useRef(null)
  useLayoutEffect(() => {
    askedRef.current = { memory, key, earlier }
  }, [memory, key, earlier])

  // Going back to a key, or showing a page again that React hid (`<Activity>`
  // keeps its state), starts from the memory, which heard how its reads ended:
  // what the page held then may be refused or old by now.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when shown, not when `earlier` changes
  useLayoutEffect(() => {
    if (!memory) return
    if (memory.recall(key) !== earlier) setShows((n) => n + 1)
    setSettled((was) => (was.memory === memory && was.key === key ? NOT_SETTLED : was))
  }, [memory, key])

  useEffect(() => memory?.hold(), [memory])

  // Keyed on the source list's contents so an inline array literal does
  // not observe again every render.
  const sourceKey = sources.map((s) => (typeof s === 'string' ? s : JSON.stringify(s))).join('\u0000')
  useEffect(() => {
    const offs = []
    let ok = sources.length > 0
    try {
      offs.push(iii.on(handlerId, refresh))
      const target = `${handlerId}::${iii.browserId}`
      for (const source of sources) offs.push(iii.observe(source, target))
    } catch {
      // The client refused to observe — re-read on tab focus.
      ok = false
    }
    setLive(ok)
    return () => {
      setLive(false)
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

  // biome-ignore lint/correctness/useExhaustiveDependencies: token is a re-run token (events, poll, manual refresh)
  useEffect(() => {
    const mine = ++seq.current
    const order = memory?.begin()
    setReading(true)
    void Promise.resolve()
      // A keyed read uses the fetch of the render its key comes from, so an
      // answer is never filed under another read's key.
      .then(() => (memory ? fetch() : fetchRef.current()))
      .then(
        (data) => {
          const answer = { data, order, at: Date.now() }
          memory?.settle(key, order, answer)
          if (mine !== seq.current) return
          setSettled({ memory, key, answer, error: null })
        },
        (err) => {
          const refused = memory !== null && !isUnanswered(err)
          if (refused) memory.settle(key, order, null)
          const overtaken = mine !== seq.current
          if (overtaken && !refused) return
          const asked = askedRef.current
          if (overtaken && (asked.memory !== memory || asked.key !== key)) return
          setSettled((was) => {
            const own = was.memory === memory && was.key === key ? was.answer : undefined
            // A refusal counts also when a newer read has begun: that one may
            // reach nobody, and would leave what was refused on screen. What a
            // newer read did answer stands.
            const onScreen = own === undefined ? asked.earlier : own
            if (overtaken && onScreen?.order > order) return was
            return { memory, key, answer: refused ? null : own, error: errorMessage(err) }
          })
        },
      )
      .finally(() => {
        if (mine === seq.current) setReading(false)
      })
  }, [iii, key, token])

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

  const shown = current.answer === undefined ? earlier : current.answer
  return {
    data: shown ? shown.data : null,
    // A key that just changed is loading before its read has begun.
    loading: reading || current !== settled,
    error: current.error,
    live,
    refresh,
    fresh: Boolean(current.answer),
    readAt: shown ? shown.at : null,
  }
}

export function useDateTimeFormat() {
  return useSyncExternalStore(subscribeDateTimeFormat, getDateTimeFormat, getDateTimeFormat)
}
