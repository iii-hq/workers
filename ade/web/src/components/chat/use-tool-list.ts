import { type RefObject, useLayoutEffect, useRef } from 'react'

/** Ten lines, as in T3 Code; two more rather than a bar for so little. */
const MOST_PX = 288
/** One line, where no style says it (`--tool-row-height`: a finger's is higher). */
const LINE_PX = 28
/** What fades out at an edge with more behind it, as in tool-group.css. */
const FADE_PX = 24
/** Hidden calls take 250ms to get their height. One of them is gone to until
 *  they have it. */
export const ARRIVE_MS = 600

const LIST = '[data-function-call-group-calls]'

/** Where a list was left. */
interface Place {
  top: number
  /** Whether it keeps to its end while calls arrive. */
  follows: boolean
  target: string | null
  targetUntil: number
}

const topIn = (list: HTMLElement, node: Element) =>
  node.getBoundingClientRect().top - list.getBoundingClientRect().top

/** Scrolls `node` into view in its list of calls. The chat can't see that it
 *  is scrolled away in there. */
export function revealInList(node: HTMLElement) {
  const list = node.closest<HTMLElement>(LIST)
  if (!list) return
  const top = topIn(list, node)
  const room = list.clientHeight - node.offsetHeight
  if (top >= FADE_PX && top <= room - FADE_PX) return
  list.scrollTop += top - Math.max(FADE_PX, room / 2)
}

/** Whether a call was hidden until now, and is still getting its height. */
export function isOpening(row: HTMLElement): boolean {
  const item = row.closest<HTMLElement>('.chat-activity-item')
  return item !== null && item.offsetHeight < row.offsetHeight
}

/** The end of the list, but never past a call that waits for the person. */
function endOf(list: HTMLElement): number {
  const end = list.scrollHeight - list.clientHeight
  const waiting = list
    .querySelector('.chat-tool-row__status[data-status="pending"]')
    ?.closest('.chat-activity-item')
  return waiting
    ? Math.min(end, list.scrollTop + topIn(list, waiting) - FADE_PX)
    : end
}

/** Somebody who scrolled up stops the following; back at the end it goes on. */
function look(list: HTMLElement, place: Place) {
  const { scrollTop } = list
  const below = list.scrollHeight - list.clientHeight - scrollTop
  place.follows = below <= 1 || (place.follows && scrollTop === place.top)
  place.top = scrollTop
  list.toggleAttribute('data-more-above', scrollTop > 1)
  list.toggleAttribute('data-more-below', below > 1)
}

function measure(list: HTMLElement, place: Place) {
  // In a pane that isn't shown nothing has a height.
  if (list.clientHeight === 0) return
  look(list, place)
  const style = getComputedStyle(list)
  const line =
    Number.parseFloat(style.getPropertyValue('--tool-row-height')) || LINE_PX
  let extra = 0
  let lines = 0
  for (const item of list.children) {
    const { offsetHeight } = item as HTMLElement
    extra += Math.max(0, offsetHeight - line)
    lines += Math.min(offsetHeight, line)
  }
  const spare = lines > MOST_PX && lines <= MOST_PX + 2 * line ? 2 * line : 0
  list.style.maxHeight = `${MOST_PX + spare + extra}px`
  const target =
    place.target !== null && performance.now() < place.targetUntil
      ? Array.from(
          list.querySelectorAll<HTMLElement>('[data-message-row]'),
        ).find((row) =>
          row.dataset.messageRow?.split(' ').includes(place.target as string),
        )
      : undefined
  if (target) {
    revealInList(target)
    place.follows = false
  } else if (place.follows) {
    list.scrollTop = endOf(list)
  }
  place.top = list.scrollTop
  look(list, place)
}

/**
 * A long list of calls keeps to about ten lines and scrolls by itself. What is
 * opened in it, or was never one line (an approval, a sub-agent's card), adds
 * its height: opening a call never makes the reader scroll in a small box.
 *
 * The rows stay in the list as they are; this only sets its height, says at
 * which edge there is more, and keeps a list that was at its end there while
 * calls arrive.
 */
export function useToolList(
  listRef: RefObject<HTMLElement | null>,
  /** The transcript id of a call that somebody is being taken to. */
  target: string | null,
) {
  const placeRef = useRef<Place>({
    top: 0,
    follows: true,
    target: null,
    targetUntil: 0,
  })
  const observerRef = useRef<ResizeObserver | null>(null)
  useLayoutEffect(() => {
    if (target === null) return
    placeRef.current.target = target
    placeRef.current.targetUntil = performance.now() + ARRIVE_MS
  }, [target])
  // After every draw: a call that arrived is one more row to watch.
  useLayoutEffect(() => {
    const list = listRef.current
    if (!list) return
    measure(list, placeRef.current)
    if (typeof ResizeObserver === 'undefined') return
    observerRef.current ??= new ResizeObserver(() => {
      if (listRef.current) measure(listRef.current, placeRef.current)
    })
    for (const item of list.children) observerRef.current.observe(item)
  })
  useLayoutEffect(
    () => () => {
      observerRef.current?.disconnect()
      observerRef.current = null
    },
    [],
  )
  return {
    onScroll: () => {
      if (listRef.current) look(listRef.current, placeRef.current)
    },
    /** Somebody scrolled away from the end, to read. */
    isRead: () => !placeRef.current.follows,
  }
}

/**
 * Whether something between `target` and the chat's list takes a scroll up for
 * itself. At its own top it hands the wheel on, and then the chat moves.
 */
export function scrollsUpInside(
  target: EventTarget | null,
  list: HTMLElement | null,
): boolean {
  for (
    let element = target instanceof Element ? target : null;
    element && element !== list;
    element = element.parentElement
  ) {
    if (element.scrollTop <= 0) continue
    const { overflowY } = getComputedStyle(element)
    if (overflowY === 'auto' || overflowY === 'scroll') return true
  }
  return false
}
