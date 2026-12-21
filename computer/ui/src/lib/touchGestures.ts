/**
 * Touch on the live desktop. A phone has no hover, no right button and no
 * wheel, so the viewport feeds its touch pointers through this recognizer and
 * gets back the mouse actions `computer::act` takes:
 *
 * - tap: click; a second tap on the same spot soon after: double click
 * - press and hold, or a two-finger tap: right click
 * - one finger moved: drag, from where it went down to where it lifted
 * - two fingers moved: scroll, the content following the fingers
 *
 * Points are client pixels in and out; the viewport maps them into desktop
 * pixels. Timers are injectable so the tests run on a fake clock.
 */

export interface Point {
  x: number
  y: number
}

export type TouchGesture =
  | { kind: 'click'; at: Point }
  | { kind: 'double_click'; at: Point }
  | { kind: 'right_click'; at: Point }
  | { kind: 'drag'; from: Point; to: Point }
  /** Positive notches scroll down: the fingers moved up. */
  | { kind: 'scroll'; at: Point; notches: number }

export interface Timers {
  set(fn: () => void, ms: number): unknown
  clear(handle: unknown): void
}

/** Movement under this is still a tap (a finger is never perfectly still). */
export const TAP_SLOP_PX = 10
export const LONG_PRESS_MS = 500
/** A first tap waits this long for a second one to make a double click. */
export const DOUBLE_TAP_MS = 300
export const DOUBLE_TAP_SLOP_PX = 30
/** Finger travel per scroll notch handed to `act`. */
export const SCROLL_PX_PER_NOTCH = 40

export interface TouchRecognizer {
  down(id: number, at: Point): void
  move(id: number, at: Point): void
  up(id: number, at: Point): void
  /** The browser took the pointer (a system gesture): drop it, emit nothing. */
  cancel(id: number): void
  /** Drops pending timers without emitting. */
  dispose(): void
}

const browserTimers: Timers = {
  set: (fn, ms) => window.setTimeout(fn, ms),
  clear: (handle) => window.clearTimeout(handle as number),
}

function distance(a: Point, b: Point): number {
  return Math.hypot(a.x - b.x, a.y - b.y)
}

/**
 * - press: one finger down, not yet moved or held
 * - drag: that finger moved past the slop
 * - held: the long press fired its right click
 * - two: a second finger joined; scrolling once the pair moves
 * - done: the gesture emitted what it will; the rest waits for every lift
 */
type Phase = 'idle' | 'press' | 'drag' | 'held' | 'two' | 'done'

export function createTouchRecognizer(
  emit: (gesture: TouchGesture) => void,
  timers: Timers = browserTimers,
): TouchRecognizer {
  const points = new Map<number, Point>()
  let phase: Phase = 'idle'
  let primary = -1
  let start: Point = { x: 0, y: 0 }
  let holdTimer: unknown
  let pair: [number, number] = [-1, -1]
  let pairStart: Point = { x: 0, y: 0 }
  let pairLast: Point = { x: 0, y: 0 }
  let pairMoved = false
  let scrollCarry = 0
  let pendingTap: { at: Point; timer: unknown } | null = null

  const clearHold = () => {
    if (holdTimer !== undefined) timers.clear(holdTimer)
    holdTimer = undefined
  }

  /** A waiting first tap is a plain click once something else starts. */
  const flushPendingTap = () => {
    if (!pendingTap) return
    timers.clear(pendingTap.timer)
    const { at } = pendingTap
    pendingTap = null
    emit({ kind: 'click', at })
  }

  const pairCentroid = (): Point => {
    const a = points.get(pair[0])
    const b = points.get(pair[1])
    if (a && b) return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }
    return a ?? b ?? pairLast
  }

  const settle = () => {
    if (points.size === 0) phase = 'idle'
  }

  const tap = (at: Point) => {
    if (pendingTap && distance(pendingTap.at, at) <= DOUBLE_TAP_SLOP_PX) {
      timers.clear(pendingTap.timer)
      const first = pendingTap.at
      pendingTap = null
      emit({ kind: 'double_click', at: first })
      return
    }
    flushPendingTap()
    const waiting = {
      at,
      timer: timers.set(() => {
        if (pendingTap !== waiting) return
        pendingTap = null
        emit({ kind: 'click', at })
      }, DOUBLE_TAP_MS),
    }
    pendingTap = waiting
  }

  return {
    down(id, at) {
      points.set(id, at)
      if (phase === 'idle') {
        if (pendingTap && distance(pendingTap.at, at) > DOUBLE_TAP_SLOP_PX) {
          flushPendingTap()
        }
        phase = 'press'
        primary = id
        start = at
        holdTimer = timers.set(() => {
          holdTimer = undefined
          if (phase !== 'press') return
          phase = 'held'
          flushPendingTap()
          emit({ kind: 'right_click', at: start })
        }, LONG_PRESS_MS)
        return
      }
      if ((phase === 'press' || phase === 'drag') && points.size === 2) {
        clearHold()
        flushPendingTap()
        phase = 'two'
        pair = [primary, id]
        pairStart = pairCentroid()
        pairLast = pairStart
        pairMoved = false
        scrollCarry = 0
      }
    },

    move(id, at) {
      if (!points.has(id)) return
      points.set(id, at)
      if (phase === 'press' && id === primary) {
        if (distance(at, start) <= TAP_SLOP_PX) return
        clearHold()
        flushPendingTap()
        phase = 'drag'
        return
      }
      if (phase !== 'two' || (id !== pair[0] && id !== pair[1])) return
      const centroid = pairCentroid()
      if (!pairMoved) {
        if (distance(centroid, pairStart) <= TAP_SLOP_PX) return
        pairMoved = true
      }
      scrollCarry += pairLast.y - centroid.y
      pairLast = centroid
      const notches = Math.trunc(scrollCarry / SCROLL_PX_PER_NOTCH)
      if (notches === 0) return
      scrollCarry -= notches * SCROLL_PX_PER_NOTCH
      emit({ kind: 'scroll', at: pairStart, notches })
    },

    up(id, at) {
      if (!points.has(id)) return
      points.delete(id)
      if (phase === 'press' && id === primary) {
        clearHold()
        phase = 'done'
        tap(start)
      } else if (phase === 'drag' && id === primary) {
        phase = 'done'
        emit({ kind: 'drag', from: start, to: at })
      } else if (phase === 'two' && (id === pair[0] || id === pair[1])) {
        phase = 'done'
        if (!pairMoved) emit({ kind: 'right_click', at: pairStart })
      }
      settle()
    },

    cancel(id) {
      if (!points.delete(id)) return
      if (phase === 'press' || phase === 'drag' || phase === 'two') {
        clearHold()
        phase = 'done'
      }
      settle()
    },

    dispose() {
      clearHold()
      if (pendingTap) timers.clear(pendingTap.timer)
      pendingTap = null
      points.clear()
      phase = 'idle'
    },
  }
}

/**
 * What a soft keyboard did to the hidden text field, as edits to replay on
 * the desktop: how many characters were erased from the end, then the text
 * typed after them. Autocorrect swapping a word reads as erase-and-retype.
 */
export function diffTyped(
  before: string,
  after: string,
): { erased: number; typed: string } {
  let common = 0
  const limit = Math.min(before.length, after.length)
  while (common < limit && before[common] === after[common]) common++
  return { erased: before.length - common, typed: after.slice(common) }
}
