import { type ReactNode, useEffect, useLayoutEffect, useRef } from 'react'
import { createPortal } from 'react-dom'
import {
  closeNewChatPage,
  type NewChatQuestion,
  openNewChatPage,
  useNewChatPageSlot,
} from '@/lib/palette/new-chat-page'

/**
 * What the list stands in: a page of the command palette. It doesn't hand the
 * caret back to what opened it; the composer gets it.
 */
export function AskProjectSurface({
  question,
  open,
  onClosed,
  children,
}: {
  question: NewChatQuestion
  open: boolean
  /** The window is gone, a moment after `open` went. */
  onClosed: () => void
  children: ReactNode
}) {
  const slot = useNewChatPageSlot()
  useLayoutEffect(() => {
    if (!open) return
    openNewChatPage(question)
    return () => closeNewChatPage(question)
  }, [open, question])

  const closed = useRef(onClosed)
  closed.current = onClosed
  const wasOpen = useRef(false)
  useEffect(() => {
    if (open) {
      wasOpen.current = true
      return
    }
    if (!wasOpen.current) return
    wasOpen.current = false
    const timer = setTimeout(() => closed.current())
    return () => clearTimeout(timer)
  }, [open])

  return open && slot ? createPortal(children, slot) : null
}
