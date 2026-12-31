import { useCallback, useEffect, useMemo, useRef, useState } from 'react'

/** Long enough to cross into a row's menu, too short to notice. */
const LEFT_MS = 200
/** A pointer that lies still this long isn't on its way to a row. */
const STILL_MS = 5_000

/**
 * Whether somebody is about to pick a row: the pointer moves in the list, or a
 * key is pressed there. It ends when the pointer has left, or when neither
 * happened for a while.
 *
 * React's events follow the component tree, so a row's open menu, drawn
 * elsewhere on the page, counts as part of the list.
 */
export function useIsPicking() {
  const [picking, setPicking] = useState(false)
  const until = useRef(0)
  const timer = useRef<number | undefined>(undefined)

  const wait = useCallback((ms: number) => {
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => {
      const left = until.current - Date.now()
      if (left > 0) return wait(left)
      timer.current = undefined
      setPicking(false)
    }, ms)
  }, [])
  useEffect(() => () => window.clearTimeout(timer.current), [])

  const start = useCallback(() => {
    // Every move of the pointer comes here: a running timer only learns of it.
    until.current = Date.now() + STILL_MS
    if (timer.current !== undefined) return
    setPicking(true)
    wait(STILL_MS)
  }, [wait])
  const leave = useCallback(() => {
    if (timer.current === undefined) return
    until.current = 0
    wait(LEFT_MS)
  }, [wait])

  return {
    picking,
    pickProps: {
      onPointerMove: start,
      onPointerDown: start,
      onPointerLeave: leave,
      onPointerCancel: leave,
      onKeyDown: start,
    },
  }
}

const same = (a: readonly unknown[], b: readonly unknown[]) =>
  a.length === b.length && a.every((value, index) => Object.is(value, b[index]))

/**
 * `items` in the places they were shown at, while `held`. Something new goes
 * where the list wants it if `placed` says so, else below the rest, where it
 * moves nothing; from then on that is its place.
 *
 * `by` is what the person orders the list by: when it changes, the new order
 * shows at once.
 */
export function useHeldOrder<T>(
  items: T[],
  {
    held,
    by,
    keyOf,
    placed,
  }: {
    held: boolean
    by: readonly unknown[]
    keyOf: (item: T) => string
    placed: (key: string) => boolean
  },
): T[] {
  const last = useRef<{ keys: readonly string[]; by: readonly unknown[] }>({
    keys: [],
    by: [],
  })
  const shown = useMemo(() => {
    if (!held || !same(last.current.by, by)) return items
    const places = new Map(last.current.keys.map((key, place) => [key, place]))
    const order = items.map((item) => ({
      item,
      place: Number.POSITIVE_INFINITY,
    }))
    // From the end, so that something new stands above all that follows it.
    let next = Number.POSITIVE_INFINITY
    for (const entry of [...order].reverse()) {
      const key = keyOf(entry.item)
      const own = places.get(key)
      if (own !== undefined) next = Math.min(next, own)
      if (own !== undefined || placed(key)) entry.place = own ?? next - 0.5
    }
    const inPlace = order
      .sort((a, b) => (a.place === b.place ? 0 : a.place - b.place))
      .map(({ item }) => item)
    return same(inPlace, items) ? items : inPlace
  }, [items, held, by, keyOf, placed])
  // What a hold begins with is what was on screen.
  useEffect(() => {
    last.current = { keys: shown.map(keyOf), by }
  }, [shown, by, keyOf])
  return shown
}
