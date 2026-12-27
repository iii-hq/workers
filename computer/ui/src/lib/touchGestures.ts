/**
 * Touch on the live desktop. A phone has no hover, no right button and no
 * wheel, so the viewport feeds its touch and pen pointers through this
 * recognizer and gets back the mouse actions `computer::act` takes:
 *
 * - tap: click, at once; a second tap on the same spot soon after clicks
 *   on the first one's spot again (`repeat`), so the desktop reads a double
 *   click
 * - press and hold, or a quick two-finger tap: right click
 * - one finger moved: drag, from where it went down to where it lifted
 * - two fingers moved together: scroll, the content following the fingers
 * - two fingers pinching: zoom the picture (the page's view, never the
 *   desktop); keeping them down and moving them looks around
 *
 * Points are client pixels in and out; the viewport maps them into desktop
 * pixels. The clock is injectable so the tests run on a fake one.
 */

export interface Point {
  x: number
  y: number
}

export type TouchGesture =
  /**
   * `repeat`: a quick second (or third) tap on the same spot. A desktop that
   * counts clicks by their timing joins it with the one before; a macOS
   * desktop, whose posted clicks carry their own count, needs to be told.
   */
  | { kind: 'click'; at: Point; repeat?: true }
  | { kind: 'right_click'; at: Point }
  | { kind: 'drag'; from: Point; to: Point }
  /** Positive notches scroll down: the fingers moved up. */
  | { kind: 'scroll'; at: Point; notches: number }
  /**
   * The picture scales by `factor`, and what was under `from` moves to `to`:
   * one step of a pinch, relative to the step before.
   */
  | { kind: 'zoom'; from: Point; to: Point; factor: number }

export interface Clock {
  set(fn: () => void, ms: number): unknown
  clear(handle: unknown): void
  now(): number
}

/** Movement under this is still a tap (a finger is never perfectly still). */
export const TAP_SLOP_PX = 10
export const LONG_PRESS_MS = 500
/**
 * A second tap this soon after the first, and near it, clicks where the first
 * did: the desktop joins the two clicks into a double click.
 */
export const DOUBLE_TAP_MS = 300
export const DOUBLE_TAP_SLOP_PX = 30
/**
 * A second finger this soon after the first still starts a two-finger
 * gesture though the first already slid; later, it leaves a drag alone.
 */
export const SECOND_FINGER_MS = 150
/** A two-finger tap lifts within this. */
export const TWO_FINGER_TAP_MS = 350
/** A pair whose spread changes by more than this, before it moved together, is pinching. */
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
  /** The pair is pinching: it zooms the picture and never acts. */
  let pinching = false
  /** Where the last zoom step left the fingers: their spread and middle. */
  let zoomSpread = 0
  let zoomAt: Point = { x: 0, y: 0 }
  let scrollCarry = 0
  /** The last tap, so a second one soon after lands on the same spot. */
  let lastTap: { at: Point; time: number } | null = null

  const clearHold = () => {
    if (holdTimer !== undefined) clock.clear(holdTimer)
    holdTimer = undefined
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

  /** One pinch step: the spread's change since the last one, and the move. */
  const zoomStep = (centroid: Point) => {
    const both = pairPoints()
    if (!both) return
    const spread = distance(both[0], both[1])
    if (zoomSpread > 0 && spread > 0) {
      emit({
        kind: 'zoom',
        from: zoomAt,
        to: centroid,
        factor: spread / zoomSpread,
      })
    }
    zoomSpread = spread
    zoomAt = centroid
  }

  // A click goes out the moment the finger lifts: waiting to see whether a
  // second tap follows would hold every single click back. A follow-up tap
  // lands on the first one's spot, close enough in time and place for the
  // desktop to read the pair (or a third) as a double (or triple) click.
  const tap = (at: Point) => {
    const now = clock.now()
    const repeat =
      lastTap !== null &&
      now - lastTap.time <= DOUBLE_TAP_MS &&
      distance(lastTap.at, at) <= DOUBLE_TAP_SLOP_PX
    const spot = repeat && lastTap ? lastTap.at : at
    lastTap = { at: spot, time: now }
    emit(
      repeat
        ? { kind: 'click', at: spot, repeat }
        : { kind: 'click', at: spot },
    )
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
        phase = 'press'
        primary = id
        start = at
        startedAt = clock.now()
        holdTimer = clock.set(() => {
          holdTimer = undefined
          if (phase !== 'press') return
          phase = 'held'
          lastTap = null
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
      lastTap = null
      phase = 'two'
      pair = [primary, id]
      const [a, b] = pairPoints() ?? [at, at]
      pairFrom = [a, b]
      pairSpread = distance(a, b)
      pairStart = pairCentroid()
      pairLast = pairStart
      pairAt = clock.now()
      pairMoved = false
      pinching = false
      scrollCarry = 0
    },

    move(id, at) {
      if (!points.has(id)) return
      points.set(id, at)
      if (phase === 'press' && id === primary) {
        if (distance(at, start) <= TAP_SLOP_PX) return
        clearHold()
        lastTap = null
        phase = 'drag'
        return
      }
      if (phase !== 'two' || (id !== pair[0] && id !== pair[1])) return
      const centroid = pairCentroid()
      if (pinching) {
        zoomStep(centroid)
        return
      }
      if (!pairMoved) {
        if (spreadChange() > PINCH_SLOP_PX) {
          // A pinch: the travel that gave it away counts too, so the zoom
          // starts from where the fingers first rested.
          pinching = true
          zoomSpread = pairSpread
          zoomAt = pairStart
          zoomStep(centroid)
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
          !pinching &&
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
      lastTap = null
      points.clear()
      phase = 'idle'
    },
  }
}
