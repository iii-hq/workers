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
  /** The chats asked for with `read` that could not be read, however often it
   *  was tried. They are missing until `readUnread` asks for them again or the
   *  list is read from its top. They stay in here while they are read again. */
  unread: readonly string[]
  readingUnread: boolean
  readUnread: () => void
}

type State = Omit<OlderConversations, 'load' | 'read' | 'readUnread'>

/** A single chat's read is tried again after 2 s, 4 s and so on, this often. */
const READ_RETRIES = 5
const READ_RETRY_MS = 2_000

const NONE: State = {
  hasMore: false,
  loading: false,
  failed: false,
  unread: [],
  readingUnread: false,
}

/**
 * `readPage` reads the next page and hands back what adds it to the list, so
 * the rows and "no longer loading" reach the screen together: the sidebar
 * asks for another page when one brought it nothing to show. `readOne` does
 * the same for a single chat.
 *
 * `restart` follows a read of the list's top (the first load, a reconnect
 * that can't tell what changed, an unarchive). What was asked for before it no
 * longer counts, unless the read
 * was overtaken by a later one and the list is still the same.
 */
export function useOlderConversations(
  readPage: () => Promise<() => void>,
  readOne: (id: string) => Promise<() => void>,
): {
  older: OlderConversations
  restart: () => void
  /** After a reconnect that left the list as it was: a page or a chat whose
   *  read failed, or went down with the connection, is asked for again. */
  readAgain: () => void
  /** This chat is listed, deleted or archived: nobody misses it, whatever
   *  becomes of a read that is on its way. */
  forget: (id: string) => void
} {
  const [state, setState] = useState(NONE)
  /** The list the state is about, and the one a page is being read for. */
  const listRef = useRef(0)
  const readingRef = useRef<{ list: number } | null>(null)
  const askedRef = useRef(new Set<string>())
  const forgottenRef = useRef(new Set<string>())
  /** The unread chats that are being read again, and the list they miss in. */
  const rereadingRef = useRef<{ list: number } | null>(null)

  const restart = useCallback(() => {
    if (listRef.current === sessionListRead()) return
    listRef.current = sessionListRead()
    askedRef.current.clear()
    forgottenRef.current.clear()
    setState({ ...NONE, hasMore: sessionListHasMore() })
  }, [])

  const readAgain = useCallback(() => {
    askedRef.current.clear()
    forgottenRef.current.clear()
    readingRef.current = null
    rereadingRef.current = null
    // A new object, too: whoever asks for chats looks at it.
    setState((current) => ({
      ...current,
      loading: false,
      failed: false,
      unread: [],
      readingUnread: false,
    }))
  }, [])

  const load = useCallback(() => {
    const list = sessionListRead()
    if (readingRef.current?.list === list || !sessionListHasMore()) return
    const reading = { list }
    readingRef.current = reading
    setState((state) => ({
      ...state,
      hasMore: true,
      loading: true,
      failed: false,
    }))
    const settle = (failed: boolean, addRows?: () => void) => {
      const current = list === sessionListRead()
      // Also from a read given up on: its rows are the list's all the same.
      if (current) addRows?.()
      // Another page is being read by now.
      if (readingRef.current !== reading) return
      readingRef.current = null
      setState((state) => ({
        ...state,
        hasMore: sessionListHasMore(),
        loading: false,
        failed: failed && current,
      }))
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
  const forget = useCallback((id: string) => {
    forgottenRef.current.add(id)
    setState((state) =>
      state.unread.includes(id)
        ? { ...state, unread: state.unread.filter((other) => other !== id) }
        : state,
    )
  }, [])
  const ask = useCallback(
    (ids: readonly string[], settled?: () => void) => {
      const list = sessionListRead()
      const counts = () => mountedRef.current && list === sessionListRead()
      const attempt = (id: string, retries: number) => {
        if (!counts()) return
        readOne(id).then(
          (addRow) => {
            if (!counts()) return
            addRow()
            forget(id)
            settled?.()
          },
          (err) => {
            if (retries > 0) {
              setTimeout(
                () => attempt(id, retries - 1),
                READ_RETRY_MS * 2 ** (READ_RETRIES - retries),
              )
            } else if (counts()) {
              if (!forgottenRef.current.has(id)) {
                console.warn(`[conversations] could not read ${id}`, err)
                setState((state) =>
                  state.unread.includes(id)
                    ? state
                    : { ...state, unread: [...state.unread, id] },
                )
              }
              settled?.()
            }
          },
        )
      }
      for (const id of ids) {
        if (askedRef.current.has(id)) continue
        askedRef.current.add(id)
        attempt(id, READ_RETRIES)
      }
    },
    [readOne, forget],
  )
  const read = useCallback((ids: readonly string[]) => ask(ids), [ask])

  const { unread } = state
  const readUnread = useCallback(() => {
    const list = sessionListRead()
    if (rereadingRef.current?.list === list || unread.length === 0) return
    const rereading = { list }
    rereadingRef.current = rereading
    let left = unread.length
    for (const id of unread) askedRef.current.delete(id)
    setState((state) => ({ ...state, readingUnread: true }))
    ask(unread, () => {
      left -= 1
      if (left > 0 || rereadingRef.current !== rereading) return
      rereadingRef.current = null
      setState((state) => ({ ...state, readingUnread: false }))
    })
  }, [unread, ask])

  const older = useMemo(
    () => ({ ...state, load, read, readUnread }),
    [state, load, read, readUnread],
  )
  return { older, restart, readAgain, forget }
}
