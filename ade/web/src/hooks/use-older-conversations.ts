import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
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
  /** Read these chats now, wherever they stand in the list: each once, until
   *  the list is read again from its top. */
  read: (ids: readonly string[]) => void
}

type State = Omit<OlderConversations, 'load' | 'read'>

/** A single chat's read is tried again after 2 s, 4 s and so on, this often. */
const READ_RETRIES = 5
const READ_RETRY_MS = 2_000

const NONE: State = { hasMore: false, loading: false, failed: false }

/**
 * `readPage` reads the next page and hands back what adds it to the list, so
 * the rows and "no longer loading" reach the screen together: the sidebar
 * asks for another page when one brought it nothing to show. `readOne` does
 * the same for a single chat.
 *
 * `restart` follows a read of the list's top (the first load, a reconnect, an
 * unarchive). What was asked for before it no longer counts, unless the read
 * was overtaken by a later one and the list is still the same.
 */
export function useOlderConversations(
  readPage: () => Promise<() => void>,
  readOne: (id: string) => Promise<() => void>,
): {
  older: OlderConversations
  restart: () => void
} {
  const [state, setState] = useState(NONE)
  /** The list the state is about, and the one a page is being read for. */
  const listRef = useRef(0)
  const readingRef = useRef<number | null>(null)
  const askedRef = useRef(new Set<string>())

  const restart = useCallback(() => {
    if (listRef.current === sessionListRead()) return
    listRef.current = sessionListRead()
    askedRef.current.clear()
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

  const mountedRef = useRef(false)
  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
    }
  }, [])
  const read = useCallback(
    (ids: readonly string[]) => {
      const list = sessionListRead()
      const counts = () => mountedRef.current && list === sessionListRead()
      const attempt = (id: string, retries: number) => {
        if (!counts()) return
        readOne(id).then(
          (addRow) => {
            if (counts()) addRow()
          },
          () => {
            if (retries > 0)
              setTimeout(
                () => attempt(id, retries - 1),
                READ_RETRY_MS * 2 ** (READ_RETRIES - retries),
              )
          },
        )
      }
      for (const id of ids) {
        if (askedRef.current.has(id)) continue
        askedRef.current.add(id)
        attempt(id, READ_RETRIES)
      }
    },
    [readOne],
  )

  const older = useMemo(() => ({ ...state, load, read }), [state, load, read])
  return { older, restart }
}
