/**
 * Touch on the live desktop. A phone has no hover, no right button and no
 * wheel, so the viewport feeds its touch and pen pointers through this
 * recognizer and gets back the mouse actions `computer::act` takes:
 *
 * - tap: click; a second tap on the same spot soon after: double click
 * - press and hold, or a quick two-finger tap: right click
 * - one finger moved: drag, from where it went down to where it lifted
 * - two fingers moved together: scroll, the content following the fingers
 * - two fingers pinching or turning: nothing (neither a tap nor a scroll)
 *
 * Points are client pixels in and out; the viewport maps them into desktop
 * pixels. The clock is injectable so the tests run on a fake one.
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

export interface Clock {
  set(fn: () => void, ms: number): unknown
  clear(handle: unknown): void
  now(): number
}

/** Movement under this is still a tap (a finger is never perfectly still). */
export const TAP_SLOP_PX = 10
export const LONG_PRESS_MS = 500
/** A first tap waits this long for a second one to make a double click. */
export const DOUBLE_TAP_MS = 300
export const DOUBLE_TAP_SLOP_PX = 30
/**
 * A second finger this soon after the first still starts a two-finger
 * gesture though the first already slid; later, it leaves a drag alone.
 */
export const SECOND_FINGER_MS = 150
/** A two-finger tap lifts within this. */
export const TWO_FINGER_TAP_MS = 350
/** A resting pair whose spread changes by more than this is pinching. */
export const PINCH_SLOP_PX = 40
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

const browserClock: Clock = {
  set: (fn, ms) => window.setTimeout(fn, ms),
  clear: (handle) => window.clearTimeout(handle as number),
  now: () => performance.now(),
}

function distance(a: Point, b: Point): number {
  return Math.hypot(a.x - b.x, a.y - b.y)
}

/**
 * - press: one finger down, not yet moved or held
 * - drag: that finger moved past the slop
 * - held: the long press fired its right click
 * - two: a second finger joined; scrolling once the pair moves together
 * - done: the gesture emitted what it will; the rest waits for every lift
 */
type Phase = 'idle' | 'press' | 'drag' | 'held' | 'two' | 'done'

export function createTouchRecognizer(
  emit: (gesture: TouchGesture) => void,
  clock: Clock = browserClock,
): TouchRecognizer {
  const points = new Map<number, Point>()
  let phase: Phase = 'idle'
  let primary = -1
  let start: Point = { x: 0, y: 0 }
  let startedAt = 0
  let holdTimer: unknown
  let pair: [number, number] = [-1, -1]
  let pairStart: Point = { x: 0, y: 0 }
  let pairFrom: [Point, Point] = [pairStart, pairStart]
  let pairLast: Point = { x: 0, y: 0 }
  let pairAt = 0
  let pairSpread = 0
  /** The pair is scrolling: both fingers moved the same way. */
  let pairMoved = false
  /** The pair moved some other way (a pinch, a turn): it sends nothing. */
  let pairStrayed = false
  let scrollCarry = 0
  let pendingTap: { at: Point; timer: unknown } | null = null

  const clearHold = () => {
    if (holdTimer !== undefined) clock.clear(holdTimer)
    holdTimer = undefined
  }

  /** A waiting first tap is a plain click once something else starts. */
  const flushPendingTap = () => {
    if (!pendingTap) return
    clock.clear(pendingTap.timer)
    const { at } = pendingTap
    pendingTap = null
    emit({ kind: 'click', at })
  }

  const pairPoints = (): [Point, Point] | null => {
    const a = points.get(pair[0])
    const b = points.get(pair[1])
    return a && b ? [a, b] : null
  }
  const pairCentroid = (): Point => {
    const both = pairPoints()
    if (!both) return pairLast
    const [a, b] = both
    return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }
  }
  const spreadChange = (): number => {
    const both = pairPoints()
    return both ? Math.abs(distance(both[0], both[1]) - pairSpread) : 0
  }
  /**
   * Both fingers moved the same way, about as far: a scroll. A pinch, or one
   * finger anchored while the other moves, is not.
   */
  const movedTogether = (): boolean => {
    const both = pairPoints()
    if (!both) return false
    const a = { x: both[0].x - pairFrom[0].x, y: both[0].y - pairFrom[0].y }
    const b = { x: both[1].x - pairFrom[1].x, y: both[1].y - pairFrom[1].y }
    const lengthA = Math.hypot(a.x, a.y)
    const lengthB = Math.hypot(b.x, b.y)
    return (
      a.x * b.x + a.y * b.y > 0 &&
      Math.min(lengthA, lengthB) >= Math.max(lengthA, lengthB) / 2
    )
  }

  const settle = () => {
    if (points.size === 0) phase = 'idle'
  }

  const tap = (at: Point) => {
    if (pendingTap && distance(pendingTap.at, at) <= DOUBLE_TAP_SLOP_PX) {
      clock.clear(pendingTap.timer)
      const first = pendingTap.at
      pendingTap = null
      emit({ kind: 'double_click', at: first })
      return
    }
    flushPendingTap()
    const waiting = {
      at,
      timer: clock.set(() => {
        if (pendingTap !== waiting) return
        pendingTap = null
        emit({ kind: 'click', at })
      }, DOUBLE_TAP_MS),
    }
    pendingTap = waiting
  }

  return {
    down(id, at) {
      // The same pointer going down again means its lift never arrived:
      // that gesture is lost, and this one starts clean.
      if (points.has(id)) {
        clearHold()
        points.clear()
        phase = 'idle'
      }
      points.set(id, at)
      if (phase === 'idle') {
        if (pendingTap && distance(pendingTap.at, at) > DOUBLE_TAP_SLOP_PX) {
          flushPendingTap()
        }
        phase = 'press'
        primary = id
        start = at
        startedAt = clock.now()
        holdTimer = clock.set(() => {
          holdTimer = undefined
          if (phase !== 'press') return
          phase = 'held'
          flushPendingTap()
          emit({ kind: 'right_click', at: start })
        }, LONG_PRESS_MS)
        return
      }
      const secondFinger =
        points.size === 2 &&
        (phase === 'press' ||
          (phase === 'drag' && clock.now() - startedAt <= SECOND_FINGER_MS))
      if (!secondFinger) return
      clearHold()
      flushPendingTap()
      phase = 'two'
      pair = [primary, id]
      const [a, b] = pairPoints() ?? [at, at]
      pairFrom = [a, b]
      pairSpread = distance(a, b)
      pairStart = pairCentroid()
      pairLast = pairStart
      pairAt = clock.now()
      pairMoved = false
      pairStrayed = false
      scrollCarry = 0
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
        if (pairStrayed) return
        if (spreadChange() > PINCH_SLOP_PX) {
          pairStrayed = true
          return
        }
        // Each finger's move arrives on its own, so one finger ahead of
        // the other is no verdict yet: wait for the pair to move together.
        if (distance(centroid, pairStart) <= TAP_SLOP_PX) return
        if (!movedTogether()) return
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
      points.set(id, at)
      if (phase === 'press' && id === primary) {
        clearHold()
        phase = 'done'
        tap(start)
      } else if (phase === 'drag' && id === primary) {
        phase = 'done'
        emit({ kind: 'drag', from: start, to: at })
      } else if (phase === 'two' && (id === pair[0] || id === pair[1])) {
        const quickTap =
          !pairMoved &&
          !pairStrayed &&
          spreadChange() <= PINCH_SLOP_PX &&
          distance(pairCentroid(), pairStart) <= TAP_SLOP_PX &&
          clock.now() - pairAt <= TWO_FINGER_TAP_MS
        phase = 'done'
        if (quickTap) emit({ kind: 'right_click', at: pairStart })
      }
      points.delete(id)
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
      if (pendingTap) clock.clear(pendingTap.timer)
      pendingTap = null
      points.clear()
      phase = 'idle'
    },
  }
}
