import { useCallback, useEffect, useMemo, useRef, useState } from 'react'

/** Chats that have to show wherever they stand in the list, such as pinned
 *  ones: past the end of what is loaded, each is read by itself. */
export interface SingleConversations {
  /** Read these chats now: each once, until the list is read again from its
   *  top. */
  read: (ids: readonly string[]) => void
  /** The chats asked for with `read` that could not be read, however often it
   *  was tried. They are missing until `readUnread` asks for them again or the
   *  list is read from its top. They stay in here while they are read again. */
  unread: readonly string[]
  readingUnread: boolean
  readUnread: () => void
}

type State = Pick<SingleConversations, 'unread' | 'readingUnread'>

/** A single chat's read is tried again after 2 s, 4 s and so on, this often. */
const READ_RETRIES = 5
const READ_RETRY_MS = 2_000

const NONE: State = { unread: [], readingUnread: false }

/**
 * `readOne` reads a chat and hands back what adds it to the list.
 *
 * `restart` follows a read of the list's top (the first load, a reconnect, an
 * unarchive). What was asked for before it no longer counts.
 */
export function useSingleConversations(
  readOne: (id: string) => Promise<() => void>,
): {
  single: SingleConversations
  restart: () => void
  /** This chat is listed, deleted or archived: nobody misses it, whatever
   *  becomes of a read that is on its way. */
  forget: (id: string) => void
} {
  const [state, setState] = useState(NONE)
  /** Which read of the list's top the state is about. */
  const listRef = useRef(0)
  const askedRef = useRef(new Set<string>())
  const forgottenRef = useRef(new Set<string>())

  const restart = useCallback(() => {
    listRef.current += 1
    askedRef.current.clear()
    forgottenRef.current.clear()
    setState(NONE)
  }, [])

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
      const list = listRef.current
      const counts = () => mountedRef.current && list === listRef.current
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
  /** The list whose unread chats are being read again. */
  const rereadingRef = useRef<number | null>(null)
  const readUnread = useCallback(() => {
    const list = listRef.current
    if (rereadingRef.current === list || unread.length === 0) return
    rereadingRef.current = list
    let left = unread.length
    for (const id of unread) askedRef.current.delete(id)
    setState((state) => ({ ...state, readingUnread: true }))
    ask(unread, () => {
      left -= 1
      if (left > 0 || rereadingRef.current !== list) return
      rereadingRef.current = null
      setState((state) => ({ ...state, readingUnread: false }))
    })
  }, [unread, ask])

  const single = useMemo(
    () => ({ ...state, read, readUnread }),
    [state, read, readUnread],
  )
  return { single, restart, forget }
}
