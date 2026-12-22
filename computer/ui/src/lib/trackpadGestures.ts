/**
 * Trackpad mode on the live desktop: the screen under the finger is a
 * laptop trackpad, not the desktop itself. A pointer drawn over the picture
 * moves with the finger's travel, and every action lands where that pointer
 * is, so a small target is reached by sliding rather than by hitting it on
 * a picture a third of its real size.
 *
 * - one finger sliding: the pointer moves by the finger's travel
 * - tap: click at the pointer; a quick second tap clicks again (`repeat`)
 * - two-finger tap: right click at the pointer
 * - two fingers moved together: scroll at the pointer
 * - press and hold, then slide: drag from the pointer to where it ends up
 * - two fingers pinching: zoom the picture (the page's view)
 *
 * Points are client pixels; the viewport turns travel into desktop pixels
 * (`pointerTravel`). The clock is injectable so the tests run on a fake one.
 */

import type { Clock, Point } from './touchGestures'

// The same feel as Touch mode (lib/touchGestures), kept here as values: a
// lib module imports another's types only, so each runs under node --test.
const TAP_SLOP_PX = 10
const DOUBLE_TAP_MS = 300
const SECOND_FINGER_MS = 150
const TWO_FINGER_TAP_MS = 350
const PINCH_SLOP_PX = 40
const SCROLL_PX_PER_NOTCH = 40

export type TrackpadGesture =
  /**
   * The finger travelled `dx`, `dy` client pixels in `dt` ms since the last
   * step. `dragging`: a held finger is dragging (the button is down).
   */
  | { kind: 'move'; dx: number; dy: number; dt: number; dragging: boolean }
  | { kind: 'click'; repeat?: true }
  | { kind: 'right_click' }
  /** Positive notches scroll down: the fingers moved up. */
  | { kind: 'scroll'; notches: number }
  | { kind: 'zoom'; from: Point; to: Point; factor: number }
  /** A finger held still: the next slide drags. */
  | { kind: 'hold' }
  /** The held finger lifted: `dragged` when it moved, so a drag ends. */
  | { kind: 'release'; dragged: boolean }

/** A finger held this long without sliding arms a drag. */
export const TRACKPAD_HOLD_MS = 350

export interface TrackpadRecognizer {
  down(id: number, at: Point): void
  move(id: number, at: Point): void
  up(id: number, at: Point): void
  cancel(id: number): void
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
 * Desktop pixels the pointer moves for a finger step. `scale` is desktop
 * pixels per client pixel of the picture as drawn, so a slow slide moves the
 * pointer about as far as the finger moved over the picture; a fast one goes
 * up to 2.5 times further, so the far side of the desktop is one flick away.
 */
export function pointerTravel(
  step: { dx: number; dy: number; dt: number },
  scale: number,
): { dx: number; dy: number } {
  const speed = Math.hypot(step.dx, step.dy) / Math.max(step.dt, 1)
  const gain = scale * Math.min(2.5, Math.max(0.8, 0.6 + speed * 1.2))
  return { dx: step.dx * gain, dy: step.dy * gain }
}

/**
 * - press: one finger down, not yet moved or held
 * - slide: that finger moves the pointer
 * - held: it stayed still long enough: a slide now drags
 * - drag: the held finger is sliding with the button down
 * - two: a second finger joined
 * - done: the gesture emitted what it will; the rest waits for every lift
 */
type Phase = 'idle' | 'press' | 'slide' | 'held' | 'drag' | 'two' | 'done'

export function createTrackpadRecognizer(
  emit: (gesture: TrackpadGesture) => void,
  clock: Clock = browserClock,
): TrackpadRecognizer {
  const points = new Map<number, Point>()
  let phase: Phase = 'idle'
  let primary = -1
  let start: Point = { x: 0, y: 0 }
  let startedAt = 0
  let last: Point = { x: 0, y: 0 }
  let lastAt = 0
  let holdTimer: unknown
  let pair: [number, number] = [-1, -1]
  let pairFrom: [Point, Point] = [start, start]
  let pairStart: Point = { x: 0, y: 0 }
  let pairLast: Point = { x: 0, y: 0 }
  let pairAt = 0
  let pairSpread = 0
  let pairMoved = false
  let pinching = false
  let zoomSpread = 0
  let zoomAt: Point = { x: 0, y: 0 }
  let scrollCarry = 0
  /** When the last tap clicked: a second one soon after repeats it. */
  let lastTapAt: number | null = null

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
    return { x: (both[0].x + both[1].x) / 2, y: (both[0].y + both[1].y) / 2 }
  }
  const spreadChange = (): number => {
    const both = pairPoints()
    return both ? Math.abs(distance(both[0], both[1]) - pairSpread) : 0
  }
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
  /** The finger's travel since the last step, as one pointer step. */
  const step = (at: Point, dragging: boolean) => {
    const now = clock.now()
    const dx = at.x - last.x
    const dy = at.y - last.y
    const dt = now - lastAt
    last = at
    lastAt = now
    if (dx !== 0 || dy !== 0) emit({ kind: 'move', dx, dy, dt, dragging })
  }
  const tap = () => {
    const now = clock.now()
    const repeat = lastTapAt !== null && now - lastTapAt <= DOUBLE_TAP_MS
    lastTapAt = now
    emit(repeat ? { kind: 'click', repeat } : { kind: 'click' })
  }
  const settle = () => {
    if (points.size === 0) phase = 'idle'
  }

  return {
    down(id, at) {
      if (points.has(id)) {
        // A pointer id reused without its end: start over, dropping a hold.
        clearHold()
        if (phase === 'held' || phase === 'drag') {
          emit({ kind: 'release', dragged: false })
        }
        points.clear()
        phase = 'idle'
      }
      points.set(id, at)
      if (phase === 'idle') {
        phase = 'press'
        primary = id
        start = at
        last = at
        startedAt = clock.now()
        lastAt = startedAt
        holdTimer = clock.set(() => {
          holdTimer = undefined
          if (phase !== 'press') return
          phase = 'held'
          lastTapAt = null
          emit({ kind: 'hold' })
        }, TRACKPAD_HOLD_MS)
        return
      }
      const secondFinger =
        points.size === 2 &&
        (phase === 'press' ||
          (phase === 'slide' && clock.now() - startedAt <= SECOND_FINGER_MS))
      if (!secondFinger) return
      clearHold()
      lastTapAt = null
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
      if (id === primary) {
        if (phase === 'press') {
          if (distance(at, start) <= TAP_SLOP_PX) return
          clearHold()
          lastTapAt = null
          phase = 'slide'
          step(at, false)
          return
        }
        if (phase === 'slide') {
          step(at, false)
          return
        }
        if (phase === 'held') {
          if (distance(at, start) <= TAP_SLOP_PX) return
          phase = 'drag'
          step(at, true)
          return
        }
        if (phase === 'drag') {
          step(at, true)
          return
        }
      }
      if (phase !== 'two' || (id !== pair[0] && id !== pair[1])) return
      const centroid = pairCentroid()
      if (pinching) {
        zoomStep(centroid)
        return
      }
      if (!pairMoved) {
        if (spreadChange() > PINCH_SLOP_PX) {
          pinching = true
          zoomSpread = pairSpread
          zoomAt = pairStart
          zoomStep(centroid)
          return
        }
        if (distance(centroid, pairStart) <= TAP_SLOP_PX) return
        if (!movedTogether()) return
        pairMoved = true
      }
      scrollCarry += pairLast.y - centroid.y
      pairLast = centroid
      const notches = Math.trunc(scrollCarry / SCROLL_PX_PER_NOTCH)
      if (notches === 0) return
      scrollCarry -= notches * SCROLL_PX_PER_NOTCH
      emit({ kind: 'scroll', notches })
    },

    up(id, at) {
      if (!points.has(id)) return
      points.set(id, at)
      if (id === primary && phase === 'press') {
        clearHold()
        phase = 'done'
        tap()
      } else if (id === primary && phase === 'slide') {
        phase = 'done'
        step(at, false)
      } else if (id === primary && (phase === 'held' || phase === 'drag')) {
        const dragged = phase === 'drag'
        if (dragged) step(at, true)
        phase = 'done'
        emit({ kind: 'release', dragged })
        // A slow tap is still a tap: held, never slid.
        if (!dragged) tap()
      } else if (phase === 'two' && (id === pair[0] || id === pair[1])) {
        const quickTap =
          !pairMoved &&
          !pinching &&
          spreadChange() <= PINCH_SLOP_PX &&
          distance(pairCentroid(), pairStart) <= TAP_SLOP_PX &&
          clock.now() - pairAt <= TWO_FINGER_TAP_MS
        phase = 'done'
        if (quickTap) emit({ kind: 'right_click' })
      }
      points.delete(id)
      settle()
    },

    cancel(id) {
      if (!points.delete(id)) return
      clearHold()
      // The browser took the finger (an edge swipe, a lost capture): a hold
      // or a drag is dropped. Nothing reached the desktop yet (a drag goes
      // out whole at the lift), so nothing goes out now.
      if (phase === 'held' || phase === 'drag') {
        emit({ kind: 'release', dragged: false })
      }
      if (phase !== 'idle') phase = 'done'
      settle()
    },

    dispose() {
      clearHold()
      lastTapAt = null
      points.clear()
      phase = 'idle'
    },
  }
}
