import { useCallback, useEffect, useRef, useState } from 'react'

/** Upward movement after a pause no longer than this is still the same flick. */
const FLICK_GAP_MS = 250

/** Somebody who keeps moving up for this long after a page wants the next. */
const HOLD_MS = 800

/** So many pages at most are read to find the question of a turn. */
export const MOST_PAGES_FOR_A_QUESTION = 8

/**
 * A page of folded turns adds little height, so the top of the list stays in
 * view and would ask for the next page, and the next. After one has landed the
 * list is `held`: it reads no further until the reader heads up once more. What
 * is left of the same flick doesn't count, or one would load page after page;
 * but who scrolls on without a pause gets the next page after a moment.
 */
export function useOlderHold() {
  const [held, setHeld] = useState(false)
  const lastUpRef = useRef(Number.NEGATIVE_INFINITY)
  const heldSinceRef = useRef(0)
  const hold = useCallback((next: boolean) => {
    heldSinceRef.current = performance.now()
    setHeld(next)
  }, [])
  /** The reader moves up, also at the very top, where nothing scrolls. */
  const movedUp = useCallback(() => {
    const now = performance.now()
    if (
      now - lastUpRef.current > FLICK_GAP_MS ||
      now - heldSinceRef.current > HOLD_MS
    )
      setHeld(false)
    lastUpRef.current = now
  }, [])
  /** A finger, the mouse or a key goes down: what follows is a new movement. */
  const touched = useCallback(() => {
    lastUpRef.current = Number.NEGATIVE_INFINITY
  }, [])
  return { held, hold, movedUp, touched }
}

/**
 * Reads older pages when a chat opens on the line of a turn whose question
 * isn't loaded: "Worked for 9s" says nothing without it. Only for that turn: a
 * page cuts the next one above it as well, and that one's question comes when
 * the reader heads up. Returns whether it still looks.
 */
export function useQuestionAbove({
  line,
  opened,
  ready,
  firstId,
  load,
}: {
  /** Key of the turn's line that the chat begins with, and more is above. */
  line: string | null
  /** The chat's first page is there. */
  opened: boolean
  /** A page can be asked for now. */
  ready: boolean
  /** The first message there is: another one means that a page landed. */
  firstId: string | undefined
  load: () => void
}): boolean {
  // What the chat began with when it opened. Its line can come later, when the
  // turn that was at work then has ended.
  const [began, setBegan] = useState<string>()
  if (began === undefined && opened && firstId !== undefined) setBegan(firstId)
  const [wanted, setWanted] = useState<string | null>(null)
  if (wanted === null && line !== null && opened && firstId === began) {
    setWanted(line)
  }
  const [asked, setAsked] = useState(0)
  const looks =
    line !== null && line === wanted && asked < MOST_PAGES_FOR_A_QUESTION
  // biome-ignore lint/correctness/useExhaustiveDependencies: a page that landed is the reason to ask for the next one.
  useEffect(() => {
    if (!looks || !ready) return
    setAsked((count) => count + 1)
    load()
  }, [looks, ready, firstId, load])
  return looks
}
