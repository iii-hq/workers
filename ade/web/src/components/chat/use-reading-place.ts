import {
  type RefObject,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { isShown } from '@/lib/is-shown'
import { keepReadingLine, type ReadingLineKeeper } from './keep-reading-line'
import { onReaderScroll } from './reader-scroll'
import {
  currentReadingPlace,
  findReadingPlace,
  readReadingPlace,
  saveReadingPlace,
} from './reading-place'
import { type TailScrollState, tailScrollTarget } from './tail-scroll'
import type { FlatTimelineRow } from './transcript-window'

/** No longer than this for a picture that doesn't come: whoever reads by then
 *  stays where they are. */
const LONGEST_LATE_MS = 3000

/** Whether something above may still get its size. */
function picturesComing(content: HTMLElement | null): boolean {
  return Array.from(content?.querySelectorAll('img') ?? []).some(
    (picture) => !picture.complete,
  )
}

export interface RememberedRow {
  chat: string | undefined
  flatRows: readonly FlatTimelineRow[]
  /** Where this chat opens; null once it did, or if that is its end. */
  target: ReturnType<typeof findReadingPlace>
  forget: () => void
}

/**
 * The row a chat was left at. Apart from `useReadingPlace`, because the list
 * has to mount that row before there is anything to scroll.
 */
export function useRememberedRow(
  /** Without one nothing is remembered (stories, demos). */
  chat: string | undefined,
  /** Something else says where this chat opens: a message asked for from
   *  outside, a question or a call that waits for the person. */
  outranked: boolean,
  flatRows: readonly FlatTimelineRow[],
  rowIndexById: ReadonlyMap<string, number>,
): RememberedRow {
  const [place, setPlace] = useState(() =>
    chat ? readReadingPlace(chat) : null,
  )
  const target =
    place && !outranked ? findReadingPlace(place, flatRows, rowIndexById) : null
  const forget = useCallback(() => setPlace(null), [])
  return { chat, flatRows, target, forget }
}

interface ReadingPlaceOptions {
  remembered: RememberedRow
  containerRef: RefObject<HTMLElement | null>
  contentRef: RefObject<HTMLDivElement | null>
  /** Somebody reads, away from the end, only while this says `paused`. */
  tailStateRef: RefObject<TailScrollState>
  /** Still behind the veil. */
  openingRef: RefObject<boolean>
  moveTo: (container: HTMLElement, scrollTop: number) => void
}

export interface ReadingPlaceRestore {
  /** Open at the remembered place. False: there is none, open at the end. */
  start: () => boolean
  /** Open somewhere else: `land` is asked again until the chat shows. */
  startAt: (land: () => unknown) => void
  /** Whether this makes a correction the list is about to make, so that only
   *  one does. An iPad holds the virtualizer's back and adds them afterwards. */
  takes: (delta: number) => boolean
  /** The chat shows. A place not reached yet, because a picture above it has
   *  no size, is still gone to for a moment, until the person moves. */
  release: () => void
  /** A jump is about to go somewhere else. */
  jumps: () => void
  /** Not there any more, also while the chat is still opening. */
  giveUp: () => void
}

/**
 * Opens a chat where the person left it, remembers that place when they leave,
 * and holds the line they read in between.
 *
 * One owner moves the list at a time (at T3 Code, two of them put a chat
 * 4,500px off: pingdotgg/t3code#25463). While a chat opens at a remembered
 * place, or at a message asked for, it is the loop here until the chat shows;
 * the list's own corrections wait for it. From then on it is `keepReadingLine`
 * while the person reads, and the list's corrections while they scroll.
 */
export function useReadingPlace({
  remembered,
  containerRef,
  contentRef,
  tailStateRef,
  openingRef,
  moveTo,
}: ReadingPlaceOptions): ReadingPlaceRestore {
  const { forget } = remembered
  const latest = useRef(remembered)
  useLayoutEffect(() => {
    latest.current = remembered
  })

  /** Puts the row where it was, by where it really is: the rows around it are
   *  only now being drawn and measured. False: the chat ends before that.
   *  True too when there is nowhere to go any more. */
  const land = useCallback((): boolean => {
    const container = containerRef.current
    const { target, flatRows } = latest.current
    if (!target) return true
    const key = flatRows[target.index]?.key
    const row = Array.from(contentRef.current?.children ?? []).find(
      (child) =>
        key !== undefined && (child as HTMLElement).dataset.messageRow === key,
    )
    if (!container || !row) return false
    const box = row.getBoundingClientRect()
    const top =
      container.scrollTop +
      box.top -
      container.getBoundingClientRect().top +
      // It can be lower now: a card in it was open.
      Math.min(target.offset, Math.max(0, box.height - 1))
    const reachable = Math.max(0, Math.min(tailScrollTarget(container), top))
    if (Math.abs(container.scrollTop - reachable) > 0.5) {
      // Safari cuts a fraction off: a pixel lost with each visit.
      moveTo(container, Math.round(reachable))
    }
    return top - reachable < 1
  }, [containerRef, contentRef, moveTo])

  // What lands the list while the chat opens. Kept apart from its frame, which
  // StrictMode's second run of the effect below stops and starts again.
  const landingRef = useRef<(() => unknown) | null>(null)
  const frameRef = useRef(0)
  const settle = useCallback(() => {
    cancelAnimationFrame(frameRef.current)
    const step = () => {
      if (!landingRef.current) return
      landingRef.current()
      // Nothing to land in: the observer below starts this again.
      if (!isShown(containerRef.current)) return
      frameRef.current = requestAnimationFrame(step)
    }
    step()
  }, [containerRef])
  const keeperRef = useRef<ReadingLineKeeper | null>(null)
  const takes = useCallback(
    (delta: number) =>
      landingRef.current !== null || keeperRef.current?.takes(delta) === true,
    [],
  )
  const startAt = useCallback(
    (landing: () => unknown) => {
      landingRef.current = landing
      settle()
    },
    [settle],
  )
  const start = useCallback(() => {
    if (latest.current.target) {
      startAt(land)
      return true
    }
    forget()
    return false
  }, [forget, land, startAt])
  // The chat shows, but its place is still below the end of what is drawn. The
  // mark lets pictures take their size, which is what is missing.
  const lateRef = useRef(false)
  const lateTimerRef = useRef<ReturnType<typeof setTimeout>>(undefined)
  const setLate = useCallback(
    (late: boolean) => {
      lateRef.current = late
      containerRef.current?.toggleAttribute('data-transcript-arriving', late)
    },
    [containerRef],
  )
  const endLanding = useCallback(() => {
    clearTimeout(lateTimerRef.current)
    setLate(false)
    landingRef.current = null
    forget()
  }, [forget, setLate])
  // Opened next to the place, which is not loaded: the saved one still holds.
  const besideRef = useRef(false)
  const release = useCallback(() => {
    cancelAnimationFrame(frameRef.current)
    const landing = landingRef.current
    // Once more: a hidden tab runs no frames.
    const there = landing?.()
    besideRef.current =
      landing === land && latest.current.target?.exact === false
    if (
      landing === land &&
      there === false &&
      picturesComing(contentRef.current)
    ) {
      setLate(true)
      lateTimerRef.current = setTimeout(endLanding, LONGEST_LATE_MS)
      return
    }
    endLanding()
  }, [contentRef, endLanding, land, setLate])
  const moved = useCallback(() => {
    besideRef.current = false
    if (lateRef.current) endLanding()
  }, [endLanding])

  // A layout effect: its cleanup still finds the rows where they were.
  const mounted = remembered.flatRows.length > 0
  useLayoutEffect(() => {
    const container = containerRef.current
    const content = contentRef.current
    const isReading = () => tailStateRef.current === 'paused'
    if (!mounted || !container || !content) return
    const save = () => {
      const { chat, flatRows } = latest.current
      // Left before it showed, or in a hidden pane: what was remembered holds.
      if (!chat || openingRef.current || container.clientHeight === 0) return
      if (besideRef.current || lateRef.current) return
      saveReadingPlace(
        chat,
        isReading() ? currentReadingPlace(container, content, flatRows) : null,
      )
    }
    // A phone can drop a hidden tab without another word.
    const saveIfHidden = () => {
      if (document.hidden) save()
    }
    document.addEventListener('visibilitychange', saveIfHidden)
    window.addEventListener('pagehide', save)
    if (landingRef.current && !lateRef.current) settle()
    const stopListening = onReaderScroll(container, moved)
    const arrive =
      typeof ResizeObserver === 'undefined'
        ? null
        : new ResizeObserver(() => {
            if (!lateRef.current) return settle()
            const there = landingRef.current?.() !== false
            if (there || !picturesComing(content)) endLanding()
          })
    arrive?.observe(content)
    keeperRef.current =
      typeof ResizeObserver === 'undefined'
        ? null
        : keepReadingLine({
            scroller: container,
            content,
            enabled: () =>
              isReading() && !openingRef.current && !lateRef.current,
            move: (delta) =>
              moveTo(container, Math.round(container.scrollTop + delta)),
          })
    return () => {
      save()
      stopListening()
      arrive?.disconnect()
      keeperRef.current?.stop()
      keeperRef.current = null
      document.removeEventListener('visibilitychange', saveIfHidden)
      window.removeEventListener('pagehide', save)
      cancelAnimationFrame(frameRef.current)
      clearTimeout(lateTimerRef.current)
    }
  }, [
    mounted,
    containerRef,
    contentRef,
    tailStateRef,
    openingRef,
    moveTo,
    settle,
    endLanding,
    moved,
  ])

  const giveUp = useCallback(() => {
    besideRef.current = false
    cancelAnimationFrame(frameRef.current)
    endLanding()
  }, [endLanding])

  const jumps = useCallback(() => {
    keeperRef.current?.letGo()
    moved()
  }, [moved])

  return { start, startAt, takes, release, jumps, giveUp }
}
