/**
 * After T3 Code (`ThreadSwipeable` of apps/mobile/src/features/home/
 * thread-swipe-actions.tsx at 12de944f25). Copyright (c) 2026 T3 Tools Inc.,
 * MIT: see ade/NOTICE.
 *
 * Changed for iii: T3's runs on a native gesture library. This is the same
 * swipe, with its distances, on the browser's pointer events.
 */
import {
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type SyntheticEvent,
  useCallback,
  useEffect,
  useRef,
  useState,
} from 'react'
import { REDUCED_MOTION_QUERY } from '@/hooks/use-media-query'

/** One button's place. */
export const SWIPE_BUTTON_PX = 58
/** Sideways by this much, a finger swipes. */
const START_PX = 8
/** Up or down by this much first, it scrolls. */
const SCROLL_PX = 10
/** Of the buttons' width: let go past it, they stay. */
const STAYS_OPEN = 0.42
/** Of the row's width: let go past it, the first button is run. */
const FULL = 0.58
/** At the latest here, so that a narrow list has a long swipe too; not for a
 *  row that stood open, whose buttons reach nearly as far. */
const FULL_AT_MOST = 0.85
/** Seconds the finger's speed carries the row on, unless it rested first. */
const TOSS_S = 0.05
const RESTED_MS = 100
/** As long as the row's own movement in row-swipe.css. */
const SETTLE_MS = 220
/** A row that was swiped away and is still there after this comes back. */
const COMES_BACK_MS = 1000

interface Drag {
  pointer: number
  x: number
  y: number
  /** The row's width. */
  width: number
  /** How far it stood open when the finger came. */
  from: number
  moving: boolean
  at: { x: number; time: number }
  speed: number
}

/** `leaving` until its action is run, `left` until it is gone or back. */
type Phase = 'rest' | 'closing' | 'leaving' | 'left'

const isGoing = (phase: Phase) => phase === 'leaving' || phase === 'left'

const still = () =>
  typeof matchMedia === 'function' && matchMedia(REDUCED_MOTION_QUERY).matches

/**
 * Swipe a row to the left. A short swipe leaves its buttons open, one past
 * the middle runs the first. Only a finger swipes; up and down stays the
 * list's, as `touch-action` in row-swipe.css says.
 */
export function useRowSwipe({
  buttons,
  onFull,
  held,
}: {
  /** How many there are; none, and nothing swipes. */
  buttons: number
  /** What a swipe all the way does; absent, it stops at the buttons. */
  onFull?: () => void
  /** Something hangs from the open row (a menu): it stays open. */
  held: boolean
}) {
  const rowRef = useRef<HTMLDivElement>(null)
  /** The buttons are there: from the first movement until it is closed. */
  const [shown, setShown] = useState(false)
  const drag = useRef<Drag | null>(null)
  const reveal = useRef(0)
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  /** What the click after this touch is for: the row, or only to close it, or
   *  nothing, as it was a swipe. */
  const tap = useRef<'row' | 'closes' | 'swipe'>('row')
  const phase = useRef<Phase>('rest')
  const now = useRef({ buttons, onFull, held })
  now.current = { buttons, onFull, held }
  const unfollow = useRef<() => void>(undefined)
  const letGo = useCallback(() => {
    drag.current = null
    unfollow.current?.()
  }, [])

  const place = useCallback((px: number, settling: boolean) => {
    const row = rowRef.current
    reveal.current = px
    if (!row) return
    row.style.setProperty('--row-swiped', `${px}px`)
    row.toggleAttribute('data-settling', settling)
    row.toggleAttribute('data-swiped', px > 0 || settling)
  }, [])
  /** The button that takes all the room, as it is about to be run. */
  const arm = useCallback((armed: 'first' | 'second' | null) => {
    const row = rowRef.current
    if (!row || row.getAttribute('data-armed') === armed) return false
    if (armed) row.setAttribute('data-armed', armed)
    else row.removeAttribute('data-armed')
    return true
  }, [])

  const close = useCallback(() => {
    clearTimeout(timer.current)
    phase.current = 'closing'
    letGo()
    arm(null)
    place(0, true)
    timer.current = setTimeout(
      () => {
        phase.current = 'rest'
        place(0, false)
        setShown(false)
      },
      still() ? 0 : SETTLE_MS,
    )
  }, [arm, place, letGo])
  const open = useCallback(() => {
    clearTimeout(timer.current)
    phase.current = 'rest'
    arm(null)
    setShown(true)
    place(now.current.buttons * SWIPE_BUTTON_PX, true)
  }, [arm, place])
  /** Off to the side, and then `act`: the row goes with what it does. */
  const away = useCallback(
    (act: () => void, button: 'first' | 'second') => {
      if (isGoing(phase.current)) return
      clearTimeout(timer.current)
      phase.current = 'leaving'
      const row = rowRef.current
      if (row) {
        arm(button)
        place(row.clientWidth, true)
      }
      // Not one of the row's own timers: a list that drops the row keeps it.
      setTimeout(
        () => {
          phase.current = 'left'
          act()
          timer.current = setTimeout(close, COMES_BACK_MS)
        },
        still() ? 0 : SETTLE_MS,
      )
    },
    [arm, place, close],
  )
  useEffect(
    () => () => {
      clearTimeout(timer.current)
      letGo()
    },
    [letGo],
  )

  /** The first button runs when the finger lets go here. */
  const isFull = ({ width, from }: Drag) =>
    now.current.onFull !== undefined &&
    reveal.current >=
      Math.min(
        Math.max(now.current.buttons * SWIPE_BUTTON_PX + 44, width * FULL),
        from > 0 ? Number.POSITIVE_INFINITY : width * FULL_AT_MOST,
      )

  /* Its list scrolling, a tap elsewhere or Escape closes it. */
  useEffect(() => {
    if (!shown) return
    const leave = () => {
      if (now.current.held || isGoing(phase.current) || drag.current?.moving)
        return
      if (reveal.current > 0) close()
    }
    const elsewhere = (event: Event) => {
      if (!rowRef.current?.contains(event.target as Node)) leave()
    }
    // Not the chat beside it, which scrolls with every reply.
    const onScroll = (event: Event) => {
      if ((event.target as Node).contains(rowRef.current)) leave()
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') leave()
    }
    document.addEventListener('pointerdown', elsewhere, true)
    document.addEventListener('scroll', onScroll, true)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('pointerdown', elsewhere, true)
      document.removeEventListener('scroll', onScroll, true)
      document.removeEventListener('keydown', onKey)
    }
  }, [shown, close])

  /* React hands on what happens in the row's menus and dialogs too, which are
     elsewhere on the page. */
  const isOnRow = (event: SyntheticEvent) =>
    rowRef.current?.contains(event.target as Node) === true

  const onPointerDown = (event: ReactPointerEvent) => {
    // A second finger changes nothing for the first.
    if (!event.isPrimary || !isOnRow(event)) return
    // One on the open row closes it, one on its buttons is for them.
    const onButtons = (event.target as Element).closest('[data-row-actions]')
    tap.current = reveal.current > 0 && !onButtons ? 'closes' : 'row'
    letGo()
    if (event.pointerType !== 'touch') return
    if (now.current.buttons === 0 || now.current.held || isGoing(phase.current))
      return
    drag.current = {
      pointer: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      width: rowRef.current?.clientWidth ?? 0,
      from: reveal.current,
      moving: false,
      at: { x: event.clientX, time: event.timeStamp },
      speed: 0,
    }
    // On the page: a list in a new order takes the row from under the finger.
    document.addEventListener('pointermove', onPointerMove, true)
    document.addEventListener('pointerup', onPointerUp, true)
    document.addEventListener('pointercancel', onPointerCancel, true)
    unfollow.current = () => {
      document.removeEventListener('pointermove', onPointerMove, true)
      document.removeEventListener('pointerup', onPointerUp, true)
      document.removeEventListener('pointercancel', onPointerCancel, true)
    }
  }
  const onPointerMove = (event: PointerEvent) => {
    const finger = drag.current
    if (finger?.pointer !== event.pointerId) return
    const left = finger.x - event.clientX
    if (!finger.moving) {
      const down = Math.abs(event.clientY - finger.y)
      if (
        down > SCROLL_PX ||
        (finger.from === 0 && left < -START_PX) ||
        now.current.buttons === 0
      ) {
        letGo()
        return
      }
      if (Math.abs(left) < START_PX || Math.abs(left) <= down) return
      finger.moving = true
      // From here on, so the row doesn't jump by what it took to be sure.
      finger.x = event.clientX
      tap.current = 'swipe'
      phase.current = 'rest'
      clearTimeout(timer.current)
      setShown(true)
      return
    }
    const seconds = (event.timeStamp - finger.at.time) / 1000
    if (seconds > 0) finger.speed = (finger.at.x - event.clientX) / seconds
    finger.at = { x: event.clientX, time: event.timeStamp }
    const most = now.current.onFull
      ? finger.width
      : now.current.buttons * SWIPE_BUTTON_PX
    place(Math.min(Math.max(finger.from + left, 0), most), false)
    const full = isFull(finger)
    if (arm(full ? 'first' : null) && full) navigator.vibrate?.(10)
  }
  const onPointerUp = (event: PointerEvent) => {
    const finger = drag.current
    if (finger?.pointer !== event.pointerId) return
    letGo()
    if (!finger.moving) return
    const { buttons, onFull } = now.current
    const rested = event.timeStamp - finger.at.time > RESTED_MS
    const toss = rested ? 0 : finger.speed * TOSS_S
    if (isFull(finger)) onFull?.()
    else if (reveal.current + toss > buttons * SWIPE_BUTTON_PX * STAYS_OPEN)
      open()
    else close()
  }
  /** The browser took the finger, to scroll or to go back. */
  const onPointerCancel = (event: PointerEvent) => {
    const finger = drag.current
    if (finger?.pointer !== event.pointerId) return
    letGo()
    if (finger.moving) close()
  }
  /** Not for what was tapped: a tap on a row that swipes, stands open or goes. */
  const isOurs = (event: ReactMouseEvent) => {
    if (!isOnRow(event)) return false
    // It is being done; a second tap would undo it, or do the other thing.
    if (isGoing(phase.current)) return true
    // The keyboard and a screen reader press what they are on.
    if (event.type === 'click' && event.detail === 0) return false
    return tap.current !== 'row'
  }
  /** A menu opens by this already, before the click. */
  const onMouseDownCapture = (event: ReactMouseEvent) => {
    if (isOurs(event)) event.stopPropagation()
  }
  const onClickCapture = (event: ReactMouseEvent) => {
    if (!isOurs(event)) return
    event.preventDefault()
    event.stopPropagation()
    if (
      tap.current === 'closes' &&
      !isGoing(phase.current) &&
      reveal.current > 0
    )
      close()
    tap.current = 'row'
  }
  /** A long press, for a menu or to lift the row: one or the other. */
  const onLongPress = (event: SyntheticEvent) => {
    if (!isOnRow(event)) return
    if (drag.current?.moving) {
      event.preventDefault()
      event.stopPropagation()
    } else letGo()
  }

  return {
    rowRef,
    shown,
    open,
    close,
    away,
    /** Whatever the finger on it does now is no swipe. */
    forget: letGo,
    /** Before its action was run. */
    isLeaving: () => phase.current === 'leaving',
    isClosing: () => phase.current === 'closing',
    swipeProps: {
      // On the way down: a badge on the row keeps its own to itself.
      onPointerDownCapture: onPointerDown,
      onMouseDownCapture,
      onContextMenuCapture: onLongPress,
      onDragStartCapture: onLongPress,
      onClickCapture,
    },
  }
}
