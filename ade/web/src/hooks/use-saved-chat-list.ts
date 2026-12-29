import { useEffect, useRef, useState } from 'react'
import type { IIIConnectionState } from '@/lib/iii-client'
import {
  isSavedCopyInDoubt,
  onSavedCopyInDoubt,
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
import type { Conversation } from '@/types/chat'
import { conversationFromMeta } from './use-conversations'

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
  onCopy,
}: {
  /** On an engine with a session-manager. */
  enabled: boolean
  connectionState: IIIConnectionState
  loading: boolean
  /** The list could not be read: what is on screen is not the engine's list. */
  failed: boolean
  conversations: readonly Conversation[]
  /** The copy that may be shown, each time the address was asked. */
  onCopy?: (copy: SavedCopy | null) => void
}): { saved: SavedChatList | null; answered: boolean } {
  const on = useSavedCopyOn()
  const [saved, setSaved] = useState<SavedChatList | null>(null)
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

  const waiting = enabled && !answeredOnce
  useEffect(() => onSavedCopyInDoubt(() => setSaved(null)), [])
  useEffect(() => {
    if (!waiting) return
    // Turned off, the copy is gone, also from here.
    if (!on) {
      setSaved(null)
      return
    }
    // Every change of the connection may be another project's doing: the copy
    // stays only while the address still says that it is this one's.
    void connectionState
    let active = true
    savedCopyToShow()
      .then((copy) => {
        if (active) onCopy?.(copy)
        return copy?.readList<SavedListRow>()
      })
      .then((list) => {
        if (!active) return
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
  }, [waiting, on, connectionState, onCopy])

  const latest = useRef(conversations)
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const lastSave = useRef({
    at: Number.NEGATIVE_INFINITY,
    rows: '',
    failures: 0,
  })
  useEffect(() => {
    void connectionState
    // What failed on the connection before says nothing about this one.
    lastSave.current.failures = 0
    // Turned off, the copy is gone: the same rows are news again after that.
    if (!on) lastSave.current.rows = ''
    if (timer.current) clearTimeout(timer.current)
    timer.current = null
  }, [on, connectionState])
  useEffect(() => {
    void connectionState
    latest.current = conversations
    if (!on || !answered || timer.current) return
    const since = Date.now() - lastSave.current.at
    const every =
      SAVE_EVERY_MS * 2 ** Math.min(lastSave.current.failures, FAILURES_COUNTED)
    const wait = since >= 0 ? Math.max(0, every - since) : 0
    timer.current = setTimeout(() => {
      timer.current = null
      const rows = savedListRows(latest.current)
      const text = JSON.stringify(rows)
      const now = Date.now()
      lastSave.current.at = now
      if (text === lastSave.current.rows) return
      // Said before it is stored: rows that change back meanwhile are news.
      lastSave.current.rows = text
      void writeSavedCopy((copy) => copy.writeList(rows, now)).then((done) => {
        lastSave.current.failures = done ? 0 : lastSave.current.failures + 1
        if (!done && lastSave.current.rows === text) lastSave.current.rows = ''
      })
    }, wait)
  }, [on, answered, connectionState, conversations])
  useEffect(() => {
    // An answer that is taken back was somebody's who is gone.
    if (answered || !timer.current) return
    clearTimeout(timer.current)
    timer.current = null
  }, [answered])
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current)
      timer.current = null
    },
    [],
  )

  return {
    saved: on && waiting && (loading || failed) ? saved : null,
    answered,
  }
}
