import { useCallback, useMemo, useRef, useState } from 'react'
import { sessionListHasMore, sessionListRead } from '@/lib/sessions/api'

/** The chats past the end of the sidebar's list, read a page at a time. */
export interface OlderConversations {
  /** The engine has sessions older than the ones listed. */
  hasMore: boolean
  loading: boolean
  /** The last page could not be read; `load` asks for it again. */
  failed: boolean
  /** Read the next page. Does nothing while one is on its way. */
  load: () => void
}

type State = Omit<OlderConversations, 'load'>

const NONE: State = { hasMore: false, loading: false, failed: false }

/**
 * `readPage` reads the next page and hands back what adds it to the list, so
 * the rows and "no longer loading" reach the screen together: the sidebar
 * asks for another page when one brought it nothing to show.
 *
 * `restart` follows a read of the list's top (the first load, a reconnect, an
 * unarchive). A page asked for before it no longer counts, unless the read was
 * overtaken by a later one and the list is still the same.
 */
export function useOlderConversations(readPage: () => Promise<() => void>): {
  older: OlderConversations
  restart: () => void
} {
  const [state, setState] = useState(NONE)
  /** The list the state is about, and the one a page is being read for. */
  const listRef = useRef(0)
  const readingRef = useRef<number | null>(null)

  const restart = useCallback(() => {
    if (listRef.current === sessionListRead()) return
    listRef.current = sessionListRead()
    setState({ ...NONE, hasMore: sessionListHasMore() })
  }, [])

  const load = useCallback(() => {
    const list = sessionListRead()
    if (readingRef.current === list || !sessionListHasMore()) return
    readingRef.current = list
    setState({ hasMore: true, loading: true, failed: false })
    const settle = (failed: boolean, addRows?: () => void) => {
      // Another page is being read by now, for a newer list.
      if (readingRef.current !== list) return
      readingRef.current = null
      const current = list === sessionListRead()
      if (current) addRows?.()
      setState({
        hasMore: sessionListHasMore(),
        loading: false,
        failed: failed && current,
      })
    }
    readPage().then(
      (addRows) => settle(false, addRows),
      () => settle(true),
    )
  }, [readPage])

  const older = useMemo(() => ({ ...state, load }), [state, load])
  return { older, restart }
}
