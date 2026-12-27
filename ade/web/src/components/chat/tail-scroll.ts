export type TailScrollState = 'initializing' | 'following' | 'paused'

/** Only the actual end re-arms follow; this tolerance covers sub-pixel layout. */
export const TAIL_REARM_DISTANCE_PX = 2

/** Ignore browser rounding noise when comparing consecutive scroll positions. */
export const TAIL_DIRECTION_EPSILON_PX = 0.5

/** A short continuous glide follows streaming layout without lagging behind
 *  it. The trail it leaves is about the reveal's speed times this constant:
 *  at 90ms the newest line of a paced reply sat 10–35px under the fold (half
 *  hidden behind a phone's composer); at 50ms it stays in view. */
export const TAIL_GLIDE_TIME_CONSTANT_MS = 50
/** The glide lands outright this close to the tail: an exponential step over
 *  the last few pixels rounds to a pixel a frame, a crawl that held the list
 *  short of the latest line for seconds after a reply finished. */
export const TAIL_GLIDE_SETTLE_DISTANCE_PX = 6

export interface TailScrollMetrics {
  scrollTop: number
  scrollHeight: number
  clientHeight: number
}

export function tailScrollTarget(metrics: TailScrollMetrics): number {
  return Math.max(0, metrics.scrollHeight - metrics.clientHeight)
}

export function tailDistanceFromBottom(metrics: TailScrollMetrics): number {
  return Math.max(0, tailScrollTarget(metrics) - metrics.scrollTop)
}

export function isAtTail(
  metrics: TailScrollMetrics,
  tolerance = TAIL_REARM_DISTANCE_PX,
): boolean {
  return tailDistanceFromBottom(metrics) <= tolerance
}

export function didScrollUp(
  previousScrollTop: number,
  currentScrollTop: number,
): boolean {
  return currentScrollTop < previousScrollTop - TAIL_DIRECTION_EPSILON_PX
}

/**
 * Position alone cannot distinguish a programmatic downward follow from a
 * person's scroll, and an upward move is no proof of a person either: a
 * shrinking layout, a growing viewport and WebKit's asynchronous scroll
 * position all emit scroll events that read as "up" with nobody touching
 * anything. So a decrease pauses only while `gesture` says an input the
 * caller saw start is driving the scroll (a held mouse button: scrollbar
 * drag, selection auto-scroll); wheel, touch and keyboard pause straight
 * from their own events. Re-arming needs no gesture: reaching the tail by
 * any route resumes following, unless the tail came to the reader (`brought`,
 * see `tailCameToReader`).
 */
export function tailStateAfterScroll(
  state: TailScrollState,
  previousScrollTop: number,
  metrics: TailScrollMetrics,
  gesture: boolean,
  brought = false,
): TailScrollState {
  if (gesture && didScrollUp(previousScrollTop, metrics.scrollTop)) {
    // Shrinking content (or a taller viewport) clamps scrollTop downward and
    // emits a scroll event even though nobody scrolled. When a state that was
    // already following lands exactly on the new tail, preserve it. A real
    // upward gesture leaves a positive gap — even 400 -> 399 still pauses.
    if (state !== 'paused' && isAtTail(metrics, TAIL_DIRECTION_EPSILON_PX)) {
      return state
    }
    return 'paused'
  }
  if (state === 'paused' && !brought && isAtTail(metrics)) return 'following'
  return state
}

/** Where the last scroll event left the offset, and the tail it saw. */
export interface TailPlace {
  scrollTop: number
  target: number
}

/**
 * Whether a paused reader is at the tail only because the tail came to them: a
 * phone's keyboard closed, the message box folded or a card did, and the end
 * of the chat moved up to where they read. That can take several scroll events,
 * some without any movement, so it holds (`brought`) until they move away or
 * down.
 */
export function tailCameToReader(
  brought: boolean,
  previous: TailPlace,
  metrics: TailScrollMetrics,
): boolean {
  if (!isAtTail(metrics)) return false
  if (didScrollUp(metrics.scrollTop, previous.scrollTop)) return false
  const target = tailScrollTarget(metrics)
  return (
    brought ||
    didScrollUp(Math.max(previous.target, previous.scrollTop), target)
  )
}

/**
 * Exponential target following is frame-rate independent and retargetable: a
 * growing stream updates the destination without restarting or queuing motion.
 */
export function nextTailScrollTop(
  current: number,
  target: number,
  elapsedMs: number,
): number {
  const distance = target - current
  if (Math.abs(distance) <= TAIL_GLIDE_SETTLE_DISTANCE_PX) return target
  const alpha =
    1 - Math.exp(-Math.max(0, elapsedMs) / TAIL_GLIDE_TIME_CONSTANT_MS)
  return current + distance * alpha
}

/** Rounding at fractional zoom moves a written offset by about a pixel, never more. */
export const TAIL_GLIDE_OVERRIDE_DISTANCE_PX = 2

/** Where a glide step left the list: the offset it read back and the geometry then. */
export interface TailGlideWrite {
  scrollTop: number
  scrollHeight: number
  clientHeight: number
}

/**
 * Whether something other than the glide moved the offset since its last
 * write. WebKit scrolls on its own thread and can put a write back to the
 * position it last scrolled to, so a glide that keeps reading `scrollTop`
 * restarts from there every few frames: the list judders between that
 * position and the tail and never reaches it. A changed scrollHeight or
 * clientHeight legitimately moves the offset by itself (a shrinking list or
 * a taller viewport clamps it), so only an unchanged geometry counts. And
 * only a move back toward the top counts: the revert always lands behind the
 * glide, while a reader's downward wheel moves the offset forward.
 */
export function wasTailGlideOverridden(
  previous: TailGlideWrite | null,
  current: TailGlideWrite,
): boolean {
  if (previous === null) return false
  if (previous.scrollHeight !== current.scrollHeight) return false
  if (previous.clientHeight !== current.clientHeight) return false
  return (
    previous.scrollTop - current.scrollTop > TAIL_GLIDE_OVERRIDE_DISTANCE_PX
  )
}

/** What the container measured before content was added above the fold. */
export interface PrependScrollMetrics {
  scrollTop: number
  scrollHeight: number
}

/**
 * The scrollTop that keeps the same content in view after a page of older
 * history was inserted above it. Everything the reader saw moved down by
 * exactly the height that appeared, so the offset moves by the same amount;
 * a taller viewport or a shrunk list clamps at the top rather than going
 * negative. Browser scroll anchoring would do a version of this on its own,
 * which is why the list turns it off (`overflow-anchor: none`) and does the
 * one adjustment here instead of racing it.
 */
export function scrollTopAfterPrepend(
  previous: PrependScrollMetrics,
  nextScrollHeight: number,
): number {
  return Math.max(
    0,
    previous.scrollTop + (nextScrollHeight - previous.scrollHeight),
  )
}

/**
 * Whether something between `target` and the chat's list takes a scroll down
 * for itself: a tool's output, a long code block. At its own end it hands the
 * wheel on, and then the chat is meant.
 */
export function scrollsDownInside(
  target: EventTarget | null,
  list: HTMLElement,
): boolean {
  for (
    let element = target instanceof Element ? target : null;
    element && element !== list;
    element = element.parentElement
  ) {
    const left = element.scrollHeight - element.clientHeight - element.scrollTop
    if (left <= 1) continue
    const { overflowY } = getComputedStyle(element)
    if (overflowY === 'auto' || overflowY === 'scroll') return true
  }
  return false
}
