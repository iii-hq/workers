import { useEffect, useEffectEvent, useRef, useState } from 'react'
import type { IIIConnectionState } from '@/lib/iii-client'
import {
  isSavedCopyInDoubt,
  onSavedCopyInDoubt,
  savedCopyMatchesEngine,
  savedCopyToShow,
  tidySavedCopy,
  watchSavedCopy,
  writeSavedCopy,
} from '@/lib/saved-copy/current'
import {
  metaFromSavedRow,
  type SavedListRow,
  savedListRows,
} from '@/lib/saved-copy/list'
import { useSavedCopyOn } from '@/lib/saved-copy/setting'
import type { SavedCopy } from '@/lib/saved-copy/store'
import { getSession } from '@/lib/sessions/api'
import type { Conversation } from '@/types/chat'
import { conversationFromMeta, isArchivedMetadata } from './use-conversations'

/** At most this often: a reply that streams changes its chat all the time. */
const SAVE_EVERY_MS = 2_000
/** Half as often after each save that failed, down to once in about a minute. */
const FAILURES_COUNTED = 5

export interface SavedChatList {
  conversations: Conversation[]
  savedAt: number
}

/**
 * The chat list from the last visit, for the sidebar alone, until the engine
 * has answered for the first time on this page. It never joins the
 * conversations themselves: what works on those (ending old side chats,
 * sending, deleting) must not act on a copy.
 *
 * Used once per page, beside the conversations, so that it is saved whatever
 * is on screen.
 */
export function useSavedChatList({
  enabled,
  connectionState,
  loading,
  failed,
  conversations,
  directory,
  excludedFromCopy,
}: {
  /** On an engine with a session-manager. */
  enabled: boolean
  connectionState: IIIConnectionState
  loading: boolean
  /** The list could not be read: what is on screen is not the engine's list. */
  failed: boolean
  conversations: readonly Conversation[]
  directory: ReadonlySet<string>
  excludedFromCopy?: () => ReadonlySet<string>
}) {
  const on = useSavedCopyOn()
  const [evicted, setEvicted] = useState<ReadonlySet<string>>()
  const [saved, setSaved] = useState<SavedChatList | null>(null)
  const [address, setAddress] = useState<{
    copy: SavedCopy
    connectionState: IIIConnectionState
    confirmed: boolean
  } | null>(null)
  const [answeredOnce, setAnsweredOnce] = useState(false)
  // "Not loading" is an answer only after a question: without a
  // session-manager nothing is ever loading.
  const [askedFor, setAskedFor] = useState(false)
  if (askedFor !== (enabled && (askedFor || loading)))
    setAskedFor(enabled && (askedFor || loading))
  const answered = askedFor && enabled && !loading && !failed
  if (answered && !answeredOnce) setAnsweredOnce(true)

  useEffect(() => {
    tidySavedCopy()
    if (enabled) watchSavedCopy()
  }, [enabled])

  const waiting = enabled && !answered && !answeredOnce
  // The sidebar can finish waiting while the open chat still needs its copy.
  const stillWaiting = useEffectEvent(() => waiting)
  useEffect(
    () =>
      onSavedCopyInDoubt(() => {
        setSaved(null)
        setAddress(null)
      }),
    [],
  )
  useEffect(() => {
    setAddress(null)
    // Turned off, the copy is gone, also from here.
    if (!enabled || !on) {
      setSaved(null)
      return
    }
    // Every change of the connection may be another project's doing: the copy
    // stays only while the address still says that it is this one's.
    let active = true
    savedCopyToShow()
      .then((copy) => {
        if (!active) return
        if (copy) {
          if (stillWaiting())
            setAddress({ copy, connectionState, confirmed: false })
          void savedCopyMatchesEngine(copy).then((confirmed) => {
            if (active && confirmed)
              setAddress({ copy, connectionState, confirmed })
          })
        }
        if (stillWaiting()) return copy?.readList<SavedListRow>()
      })
      .then((list) => {
        if (!active || !stillWaiting()) return
        setSaved(
          // It may have come in doubt while this was read.
          list && !isSavedCopyInDoubt()
            ? {
                conversations: list.value.map((row) =>
                  conversationFromMeta(metaFromSavedRow(row)),
                ),
                savedAt: list.savedAt,
              }
            : null,
        )
      })
      // Rows another version of this page wrote: as if there were none.
      .catch(() => {})
    return () => {
      active = false
    }
  }, [enabled, on, connectionState])

  const latest = useRef({ conversations, directory, excludedFromCopy })
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const lastSave = useRef({
    at: Number.NEGATIVE_INFINITY,
    rows: '',
    failures: 0,
  })
  const live = on && answered && connectionState === 'connected'
  // A page of roots says nothing about older chats or side chats. Ask once
  // per list about only the saved ends it missed (at most ten).
  useEffect(() => {
    if (!live) return
    lastSave.current.rows = ''
    lastSave.current.failures = 0
    let active = true
    void writeSavedCopy(async (copy, current) => {
      const saved = await copy.chatRevisions()
      if (!active || !current()) return false
      await Promise.all(
        [...saved.keys()].map(async (id) => {
          if (latest.current.directory.has(id)) return
          const meta = await getSession(id).catch(() => undefined)
          if (!active || !current() || latest.current.directory.has(id)) return
          if (meta === null || isArchivedMetadata(meta?.metadata))
            await copy.deleteChats(
              [id],
              Date.now(),
              meta ? 'archived' : 'deleted',
            )
        }),
      )
      return true
    })
    return () => {
      active = false
      if (timer.current) clearTimeout(timer.current)
      timer.current = null
    }
  }, [live])
  useEffect(() => {
    latest.current = { conversations, directory, excludedFromCopy }
    if (!live || timer.current) return
    const since = Date.now() - lastSave.current.at
    const every =
      SAVE_EVERY_MS * 2 ** Math.min(lastSave.current.failures, FAILURES_COUNTED)
    const wait = since >= 0 ? Math.max(0, every - since) : 0
    timer.current = setTimeout(() => {
      timer.current = null
      const { directory, conversations, excludedFromCopy } = latest.current
      const rows = savedListRows(
        conversations.filter(({ id }) => directory.has(id)),
      )
      const excluded = excludedFromCopy?.() ?? new Set<string>()
      const text = JSON.stringify([rows, [...excluded]])
      const now = Date.now()
      lastSave.current.at = now
      if (text === lastSave.current.rows) return
      // Said before it is stored: rows that change back meanwhile are news.
      lastSave.current.rows = text
      void writeSavedCopy((copy) => copy.writeList(rows, now, excluded)).then(
        (done) => {
          if (done && excluded.size) setEvicted(excluded)
          lastSave.current.failures = done ? 0 : lastSave.current.failures + 1
          if (!done && lastSave.current.rows === text)
            lastSave.current.rows = ''
        },
      )
    }, wait)
  }, [live, conversations, directory, excludedFromCopy])

  return {
    evicted,
    copy:
      on &&
      enabled &&
      address?.connectionState === connectionState &&
      (waiting || address.confirmed)
        ? address.copy
        : null,
    saved: on && waiting && (loading || failed) ? saved : null,
    answered,
  }
}
