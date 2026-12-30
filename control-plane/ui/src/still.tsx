/**
 * A list with buttons stays still under a hand (contract "Uso", D-136). While the pointer works in it, and for a while
 * after a touch or a key, it keeps its rows and their places: each row goes on saying what it is now, what comes waits,
 * and what ended says so where it was.
 */

import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react'

/** How long a hand that gives no sign still counts. */
export const HAND_MS = 30_000

export interface HandState {
  on: boolean
  /** Grows when the person asks to see what came. */
  round: number
  show: () => void
}

export const NO_HAND: HandState = { on: false, round: 0, show: () => undefined }
export const Hand = createContext<HandState>(NO_HAND)

const SIGNS = ['pointermove', 'pointerdown', 'wheel', 'keydown'] as const

/**
 * Whether a hand is on an element. The focus alone is no sign: a click leaves it on the button it pressed, and the list
 * would never move again. The listeners are the element's own, so a dialog opened from a row is not the list.
 */
export function useHand(): { ref: (el: HTMLElement | null) => void; on: boolean } {
  const [el, ref] = useState<HTMLElement | null>(null)
  const [on, setOn] = useState(false)
  useEffect(() => {
    if (!el) return
    let last = 0
    let timer: ReturnType<typeof setTimeout> | undefined
    const rest = () => {
      const left = last + HAND_MS - Date.now()
      timer = left > 0 ? setTimeout(rest, left) : undefined
      if (!timer) setOn(false)
    }
    const sign = () => {
      last = Date.now()
      if (timer) return
      timer = setTimeout(rest, HAND_MS)
      setOn(true)
    }
    // A finger that lifts is still the hand of who reads what it scrolled.
    const leave = (event: PointerEvent) => {
      if (event.pointerType === 'touch') return
      clearTimeout(timer)
      timer = undefined
      setOn(false)
    }
    for (const name of SIGNS) el.addEventListener(name, sign, { passive: true })
    el.addEventListener('pointerleave', leave)
    return () => {
      clearTimeout(timer)
      setOn(false)
      for (const name of SIGNS) el.removeEventListener(name, sign)
      el.removeEventListener('pointerleave', leave)
    }
  }, [el])
  return { ref, on }
}

export interface InPlace<T> {
  id: (row: T) => string
  /** A row that is not in the list any more, as it stays in its place; null lets it go. */
  left: (row: T) => T | null
  /** What the person chose to see (a sort, a filter, a project): another choice is answered at once. */
  asked?: string
  /** Nothing is under this list: what comes goes after it. */
  last?: boolean
}

/** `rows` in the places they had when the hand came. */
export function useInPlace<T>(rows: readonly T[], { id, left, asked = '', last = false }: InPlace<T>, own?: HandState): T[] {
  const around = useContext(Hand)
  const { on, round } = own ?? around
  const kept = useRef({ rows, asked, round })
  if (!on || kept.current.asked !== asked || kept.current.round !== round) kept.current = { rows, asked, round }
  const was = kept.current.rows
  if (was === rows) return rows as T[]
  const now = new Map(rows.map((row) => [id(row), row]))
  const held = was.flatMap((row) => now.get(id(row)) ?? left(row) ?? [])
  if (!last) return held
  const known = new Set(held.map(id))
  return [...held, ...rows.filter((row) => !known.has(id(row)))]
}

/** `after(ms, go)`: runs `go` after `ms`, once no hand is on the list. A row that leaves moves the ones under it. */
export function useLeaving(): (ms: number, go: () => void) => void {
  const { on } = useContext(Hand)
  const hand = useRef(on)
  hand.current = on
  const timers = useRef(new Set<ReturnType<typeof setTimeout>>())
  useEffect(() => {
    const all = timers.current
    return () => all.forEach((t) => clearTimeout(t))
  }, [])
  return useCallback((ms, go) => {
    const arm = (wait: number) => {
      const timer = setTimeout(() => {
        timers.current.delete(timer)
        if (hand.current) arm(250)
        else go()
      }, wait)
      timers.current.add(timer)
    }
    arm(ms)
  }, [])
}
