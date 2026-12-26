import { type RefObject, useEffect } from 'react'
import { onReaderScroll } from './reader-scroll'

/**
 * A jump to a message whose page is still loading is dropped once the person
 * scrolls: they moved on, and landing then would take them away from what they
 * read by now. `waiting` only while the jump has no row to land on.
 */
export function useDropJump(
  viewRef: RefObject<HTMLElement | null>,
  waiting: boolean,
  drop: () => void,
) {
  useEffect(() => {
    if (!waiting) return
    const list = viewRef.current?.querySelector<HTMLElement>(
      '[data-message-list]',
    )
    return list ? onReaderScroll(list, drop) : undefined
  }, [viewRef, waiting, drop])
}
