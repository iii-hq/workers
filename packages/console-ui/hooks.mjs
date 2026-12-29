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
import { readsOf } from './one-read.mjs'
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
      if (timer.current === null) return
      clearTimeout(timer.current)
      timer.current = null
      // A page that waits out of sight comes back with its state.
      setState('idle')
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

const NOT_SETTLED = { memory: null, key: undefined, answer: undefined, error: null, denied: false }

/** The data with what `event` tells, or undefined when it has to be read. */
function putIn(onEvent, data, event) {
  try {
    return onEvent(data, event)
  } catch (err) {
    console.error('[console-ui] onEvent failed, the data is read again', err)
    return undefined
  }
}

const isHidden = () => typeof document !== 'undefined' && document.hidden

/**
 * Live worker data: `fetch()` once, and again after calls of the observed
 * `sources` (a function id, or `{ function_id, args?, filters? }` for one
 * that takes args or a filtered feed; each observed with the one tab-scoped
 * handler `handlerId::<browserId>` as target). Calls during a read are
 * remembered and one read follows it; in a background tab it waits until the
 * person is back; after a lost connection the data is read once. There is no
 * timer: while the observers are missing (`live: false`), the data is re-read
 * when the tab becomes visible or focused again, and on `refresh()`, which
 * always reads at once. An answer never replaces a newer one, and every
 * observer is disposed on cleanup. `pollMs` is accepted for compatibility and
 * ignored.
 *
 * `onEvent(data, event)` puts what an event tells into the data, without a
 * read: return the new data (never `data` changed in place), or undefined to
 * read again.
 *
 * With `remember` (the read's name and everything its answer depends on) the
 * last answer stays in the tab's memory: the next visit shows it at once with
 * `fresh: false` and its `readAt`, while the page reads again. A changed key
 * reads again too, and never shows another key's data. A refused read clears
 * what was kept and what is shown; one that reached nobody changes neither.
 */
export function useWorkerLive({ iii, sources, fetch, handlerId, remember, onEvent }) {
  const key = remember === undefined ? undefined : JSON.stringify(remember)
  const memory = key === undefined ? null : memoryOf(iii)
  // What an earlier read, of this visit or one before, left for this key.
  const [shows, setShows] = useState(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: shows is a re-run token (shown again after being hidden, or an event changed what was kept)
  const earlier = useMemo(() => memory?.recall(key) ?? null, [memory, key, shows])
  // What the last settled read of this key came to.
  // `answer`: undefined until one came, null once a refusal cleared it.
  const [settled, setSettled] = useState(NOT_SETTLED)
  const current = settled.memory === memory && settled.key === key ? settled : NOT_SETTLED
  const shown = current.answer === undefined ? earlier : current.answer
  const [reading, setReading] = useState(true)
  const [live, setLive] = useState(false)
  const [token, setToken] = useState(0)
  /** Reads are numbered as they begin, over every key and visit of the page. */
  const lastRead = useRef(0)
  /** An event came in the background after this read: only a later one is fresh. */
  const [staleAfter, setStaleAfter] = useState(0)

  const fetchRef = useRef(fetch)
  fetchRef.current = fetch
  const refresh = useCallback(() => setToken((t) => t + 1), [])

  // What the page on screen asks for and shows: a render that was given up
  // asks nothing. Events change `shown` before the next render does.
  const askedRef = useRef(null)
  useLayoutEffect(() => {
    askedRef.current = { memory, key, earlier, shown, own: current.answer !== undefined, fetch, onEvent }
  })

  // Going back to a key, or showing a page again that React hid (`<Activity>`
  // keeps its state), starts from the memory, which heard how its reads ended:
  // what the page held then may be refused or old by now. Without a memory it
  // keeps showing that, but only a read from here on is fresh.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when shown, not when `earlier` changes
  useLayoutEffect(() => {
    if (!memory) {
      setStaleAfter(lastRead.current)
      return
    }
    if (memory.recall(key) !== earlier) setShows((n) => n + 1)
    setSettled((was) => (was.memory === memory && was.key === key ? NOT_SETTLED : was))
  }, [memory, key])

  useEffect(() => memory?.hold(), [memory])

  const readsRef = useRef(null)
  /** Events put into the data while a read was on its way: its answer may be
   *  from before them. `after` is the last read that had begun. */
  const putInRef = useRef([])
  /** The question an event was still to be read for when its reads ended. */
  const unreadRef = useRef(null)
  const heard = useCallback((event) => {
    const asked = askedRef.current
    const reads = readsRef.current
    const base = asked?.shown
    if (asked?.onEvent && base) {
      const data = putIn(asked.onEvent, base.data, event)
      if (data !== undefined) {
        const oldest = reads?.oldest()
        putInRef.current = putInRef.current.filter(({ after }) => after >= oldest)
        if (oldest !== undefined) putInRef.current.push({ event, after: lastRead.current })
        // Still the answer of the read it is based on: as fresh as that one,
        // and overruled by whatever a later one comes to.
        const answer = { ...base, data }
        asked.memory?.settle(asked.key, base.order, answer)
        asked.shown = answer
        if (asked.own) {
          setSettled((was) =>
            was.memory === asked.memory && was.key === asked.key && was.answer
              ? { ...was, answer }
              : was,
          )
        } else setShows((n) => n + 1)
        return
      }
    }
    reads?.event()
  }, [])

  // Keyed on the source list's contents so an inline array literal does
  // not observe again every render.
  const sourceKey = sources.map((s) => (typeof s === 'string' ? s : JSON.stringify(s))).join('\u0000')
  useEffect(() => {
    const offs = []
    let ok = sources.length > 0
    try {
      offs.push(iii.on(handlerId, heard))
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
  }, [iii, handlerId, sourceKey, heard])

  // Calls made while the connection was down reached no observer.
  useEffect(() => {
    let was = null
    return iii.addConnectionStateListener?.((state) => {
      if (state !== 'connected') was = was && 'lost'
      else {
        if (was === 'lost') readsRef.current?.event()
        was = 'connected'
      }
    })
  }, [iii])

  // biome-ignore lint/correctness/useExhaustiveDependencies: token is a re-run token (manual refresh)
  useEffect(() => {
    let closed = false
    /** The newest read whose answer, or refusal, is on screen. */
    let onScreen = 0
    const start = (n) => {
      const order = memory?.begin()
      const overtaken = () => closed || n < onScreen
      return (
        Promise.resolve()
          // A keyed read uses the fetch of the page on screen under that key,
          // so an answer is never filed under another read's key.
          .then(() => {
            const asked = askedRef.current
            if (!memory) return fetchRef.current()
            return (asked.memory === memory && asked.key === key ? asked.fetch : fetch)()
          })
          .then(
            (data) => {
              const asked = askedRef.current
              const same = asked.memory === memory && asked.key === key
              const answer = { data, order, at: Date.now() }
              if (same && asked.onEvent) {
                for (const { event, after } of putInRef.current) {
                  if (after < n) continue
                  const next = putIn(asked.onEvent, answer.data, event)
                  if (next !== undefined) answer.data = next
                  else if (!overtaken()) reads.event()
                }
              }
              memory?.settle(key, order, answer)
              if (!overtaken()) {
                onScreen = n
                if (same) {
                  asked.shown = answer
                  asked.own = true
                }
                setSettled({ memory, key, answer, error: null })
                setStaleAfter((after) => (n > after ? 0 : after))
              }
              return true
            },
            (err) => {
              const denied = !isUnanswered(err)
              const refused = memory !== null && denied
              if (refused) memory.settle(key, order, null)
              const answered = isUnanswered(err) ? false : null
              if (n < onScreen) return answered
              // A refusal counts also when a newer read has begun: that one
              // may reach nobody, and would leave what was refused on screen.
              if ((closed || n < lastRead.current) && !denied) return answered
              if (closed && !memory) return answered
              const asked = askedRef.current
              if (closed && (asked.memory !== memory || asked.key !== key)) return answered
              // An older answer that comes later doesn't lift it.
              if (denied) onScreen = n
              if (refused) {
                // What a newer read did answer stands.
                if (closed && asked.shown?.order > order) return answered
                asked.shown = null
                asked.own = true
              }
              setSettled((was) => {
                const same = was.memory === memory && was.key === key
                const own = same ? was.answer : undefined
                return {
                  memory,
                  key,
                  answer: refused ? null : own,
                  error: errorMessage(err),
                  // Without a key the page keeps what it showed, but it no
                  // longer counts: somebody did answer, and said no.
                  denied: denied || (same && was.denied),
                }
              })
              return answered
            },
          )
      )
    }
    const reads = readsOf({
      start,
      number: () => ++lastRead.current,
      hidden: isHidden,
      onReading: setReading,
      onStale: () => setStaleAfter(lastRead.current),
      // An event that waited when the page was refreshed is not read yet.
      unread: unreadRef.current?.memory === memory && unreadRef.current.key === key,
    })
    readsRef.current = reads
    return () => {
      closed = true
      unreadRef.current = reads.close() ? { memory, key } : null
      if (readsRef.current === reads) readsRef.current = null
    }
  }, [iii, key, token])

  // The person comes back to the tab: read what events told of meanwhile, or
  // without live observers whatever there is, instead of re-reading on a timer.
  useEffect(() => {
    if (typeof window === 'undefined') return
    const onVisible = () => {
      if (isHidden()) return
      if (live) readsRef.current?.seen()
      else refresh()
    }
    window.addEventListener('focus', onVisible)
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      window.removeEventListener('focus', onVisible)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [live, refresh])

  return {
    data: shown ? shown.data : null,
    // A key that just changed is loading before its read has begun.
    loading: reading || current !== settled,
    error: current.error,
    live,
    refresh,
    fresh: Boolean(current.answer) && !current.denied && staleAfter === 0,
    readAt: shown ? shown.at : null,
  }
}

export function useDateTimeFormat() {
  return useSyncExternalStore(subscribeDateTimeFormat, getDateTimeFormat, getDateTimeFormat)
}
