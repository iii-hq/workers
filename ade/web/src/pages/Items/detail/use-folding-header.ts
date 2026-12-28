// From T3 Code (MIT), see ade/NOTICE.
import { type UIEvent, useLayoutEffect, useRef, useState } from 'react'

/**
 * Folds the facts under the title away once they have scrolled out of sight.
 * What was being read stays where it is while the header gets smaller.
 */
export function useFoldingHeader() {
  const [folded, setFolded] = useState(false)
  const facts = useRef<HTMLDivElement>(null)
  /** Folded for the room at the top already: only a way back up unfolds it. */
  const wasBelow = useRef(false)
  const target = useRef<{ scroller: HTMLElement; top: number } | null>(null)

  useLayoutEffect(() => {
    if (!folded || !target.current) return
    const { scroller, top } = target.current
    target.current = null
    scroller.scrollTop = Math.max(0, top)
  }, [folded])

  const onScroll = (event: UIEvent<HTMLElement>) => {
    const scroller = event.target as HTMLElement
    // Only the tab itself, not a wide table or a piece of code in it.
    if (!scroller.hasAttribute('data-item-scroll')) return
    const height = facts.current?.scrollHeight ?? 0
    if (folded) {
      if (scroller.scrollTop >= 4) wasBelow.current = true
      else if (wasBelow.current) setFolded(false)
    } else if (height > 0 && scroller.scrollTop > height + 32) {
      target.current = { scroller, top: scroller.scrollTop - height }
      wasBelow.current = true
      setFolded(true)
    }
  }
  const fold = (next: boolean) => {
    wasBelow.current = false
    setFolded(next)
  }
  return { folded, facts, onScroll, fold }
}
