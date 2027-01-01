import { useCallback, useEffect, useState } from 'react'
import {
  dismissNewChatPage,
  leaveNewChatPage,
  useNewChatQuestion,
} from '@/lib/palette/new-chat-page'
import {
  onPaletteOpenRequest,
  type PalettePage,
  palettePageAfter,
} from '@/lib/palette/open-request'

/**
 * What the one palette window shows: its search, a page, or a pane's question
 * for a new chat's project. The question has the window to itself: what was in
 * it before doesn't come back when it is answered.
 */
export function usePaletteWindow() {
  const [asked, setAsked] = useState(false)
  const [query, setQuery] = useState('')
  const [page, setPage] = useState<PalettePage | null>(null)
  const question = useNewChatQuestion()

  useEffect(
    () =>
      onPaletteOpenRequest((request) => {
        leaveNewChatPage()
        setQuery(request.query ?? '')
        setPage((shown) => palettePageAfter(shown, request))
        setAsked(true)
      }),
    [],
  )
  // After the question is up, never before: without either, the window would
  // close and open again.
  useEffect(() => {
    if (!question) return
    setAsked(false)
    setPage(null)
  }, [question])

  const toggle = useCallback(() => {
    if (dismissNewChatPage()) return
    setQuery('')
    setPage(null)
    setAsked((current) => !current)
  }, [])

  /** Something else is done: nothing is answered. */
  const close = useCallback(() => {
    leaveNewChatPage()
    setAsked(false)
    setPage(null)
  }, [])

  return {
    close,
    open: asked || question !== null,
    setOpen: setAsked,
    query,
    page,
    setPage,
    toggle,
  }
}
