/**
 * The archive the engine keeps (`session::archive`): what is in it, a page at a
 * time, and moving chats in and out. The records are the conversation store's
 * own, so an event about one from anywhere shows here at once.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { type ArchiveResult, createArchiveCalls } from '@/lib/archive-calls'
import {
  getChatCapabilities,
  refreshChatCapabilities,
  useKnownChatCapabilities,
} from '@/lib/chat-capabilities'
import {
  getSession,
  listArchivedSessions,
  setSessionArchived,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Conversation } from '@/types/chat'

export interface ArchivedConversations {
  /** The engine keeps an archive. Without one, chats are filed per browser.
   *  `undefined` until the engine has said what it can do. */
  available: boolean | undefined
  /** The archived chats read so far, the one archived last first. */
  chats: Conversation[]
  /** What this client holds of their sub-agents and side chats. */
  below: Conversation[]
  hasMore: boolean
  loading: boolean
  /** The last page could not be read; `load` asks for it again. */
  failed: boolean
  /** Read the next page. Does nothing while one is on its way. */
  load: () => void
  /** Archive a chat, or bring it back; `null` where the engine keeps no archive. */
  set: (id: string, archived: boolean) => Promise<ArchiveResult | null>
  /** Bring chats back, one after the other, and say which stayed archived. */
  bringBack: (ids: readonly string[]) => Promise<string[]>
}

interface ArchiveHost {
  enabled: boolean
  conversations: readonly Conversation[]
  /** Those of them that are not in the archive, nor below a chat in it. */
  listed: readonly Conversation[]
  /** How often the list was read from its top: the archive follows it. */
  listReads: number
  isArchived: (id: string) => boolean
  /** The newest word on a chat, over any read that began before it. */
  note: (id: string, archived: boolean) => void
  /** Begin to read a page of the archive; what comes back adds its chats. */
  beginRead: () => (metas: readonly SessionMeta[]) => void
  /** A chat came back: its sub-agents and side chats are read. */
  onUnarchived: (id: string) => void
  /** Read one chat again: nothing here says any more what became of it. */
  readAgain: (id: string) => void
}

const archivedAt = (metadata: Conversation['sessionMetadata']) =>
  typeof metadata?.archived_at === 'number' ? metadata.archived_at : undefined

type Page = Pick<ArchivedConversations, 'hasMore' | 'loading' | 'failed'>
const UNREAD: Page = { hasMore: false, loading: false, failed: false }

export function useArchivedConversations(host: ArchiveHost) {
  const { enabled, conversations, listed, listReads, isArchived } = host
  const hostRef = useRef(host)
  hostRef.current = host
  const known = useKnownChatCapabilities()
  const available = enabled && (known.loaded ? known.archive : undefined)

  /** When this tab archived a chat, until its session says so. */
  const askedAt = useRef(new Map<string, number>())
  /** The chats the pages held, with the time each was archived. */
  const paged = useRef(new Map<string, number>())
  /** Those of the first page, which every read from the top asks about again. */
  const top = useRef<ReadonlySet<string>>(new Set())
  const cursor = useRef<string | null>(null)
  /** The read whose answer counts: a newer one from the top overtakes it. */
  const reading = useRef(0)
  const [page, setPage] = useState(UNREAD)

  const read = useCallback((from: string | null) => {
    const mine = ++reading.current
    const add = hostRef.current.beginRead()
    // Should this one fail, trying again starts from the top too.
    if (from === null) cursor.current = null
    setPage((now) => ({ ...now, loading: true, failed: false }))
    listArchivedSessions(from ?? undefined).then(
      ({ sessions: answered, end }) => {
        if (mine !== reading.current) return
        // An engine swapped for an older one answers with every chat.
        const sessions = answered.filter(
          (meta) => archivedAt(meta.metadata) !== undefined,
        )
        const before = from === null ? paged.current : undefined
        if (from === null) paged.current = new Map()
        for (const meta of sessions)
          paged.current.set(meta.session_id, archivedAt(meta.metadata) ?? 0)
        if (from === null) top.current = new Set(paged.current.keys())
        cursor.current = end
        add(sessions)
        setPage({ hasMore: end !== null, loading: false, failed: false })
        // One that should be on this page and isn't has left the archive.
        const oldest = Math.min(...paged.current.values())
        for (const [id, at] of before ?? [])
          if (!paged.current.has(id) && (end === null || at > oldest))
            hostRef.current.readAgain(id)
      },
      () => {
        if (mine !== reading.current) return
        setPage((now) => ({ ...now, loading: false, failed: true }))
      },
    )
  }, [])

  // An engine without the archive ignores the word and answers with all chats.
  useEffect(() => {
    if (available && listReads > 0) read(null)
  }, [available, listReads, read])

  const load = useCallback(() => {
    if (!page.loading) read(cursor.current)
  }, [page.loading, read])

  /** Chats an event said otherwise about while their call was on its way. */
  const contradicted = useRef(new Set<string>())
  /** Chats on their way back together: one read of the list serves them all. */
  const together = useRef(new Set<string>())
  const [calls] = useState(() =>
    createArchiveCalls({
      write: setSessionArchived,
      read: async (id) => {
        const meta = await getSession(id)
        if (!meta) throw new Error('the chat is gone')
        return archivedAt(meta.metadata) !== undefined
      },
      settled: (id, { archived }) => {
        hostRef.current.note(id, archived)
        if (!archived) {
          askedAt.current.delete(id)
          if (!together.current.has(id)) hostRef.current.onUnarchived(id)
        }
        // Ours, or another device's: only the session knows which came last.
        if (contradicted.current.delete(id)) hostRef.current.readAgain(id)
      },
    }),
  )
  /** What was asked last for each chat. One that waits for what the engine can
   *  do goes on with that, or it would undo the undo it was overtaken by. */
  const newest = useRef(new Map<string, boolean>())
  const set = useCallback(
    async (id: string, archived: boolean): Promise<ArchiveResult | null> => {
      if (!hostRef.current.enabled) return null
      newest.current.set(id, archived)
      const now = getChatCapabilities()
      const { loaded, archive } = now.loaded
        ? now
        : await refreshChatCapabilities()
      const wanted = newest.current.get(id) ?? archived
      if (!loaded)
        return {
          archived: !wanted,
          error: new Error('the engine could not be asked'),
        }
      // Overtaken, it is not to be filed in this browser either.
      if (!archive) return wanted === archived ? null : { archived: wanted }
      if (wanted) askedAt.current.set(id, Date.now())
      hostRef.current.note(id, wanted)
      return calls.set(id, wanted)
    },
    [calls],
  )
  const bringBack = useCallback(
    async (ids: readonly string[]) => {
      const still: string[] = []
      let back: string | undefined
      for (const id of ids) {
        together.current.add(id)
        const result = await set(id, false)
        together.current.delete(id)
        if (result && !result.archived) back = id
        else still.push(id)
      }
      if (back !== undefined) hostRef.current.onUnarchived(back)
      return still
    },
    [set],
  )

  /** Whether what an event says of a chat gives way to a call on its way. */
  const outweighs = useCallback(
    (id: string, heard: boolean) => {
      const wanted = calls.wanted(id)
      if (wanted === undefined || wanted === heard) return false
      contradicted.current.add(id)
      return true
    },
    [calls],
  )
  /** What a read from the top asks about by itself. */
  const readFromTop = useCallback(() => top.current, [])

  const hidden = useMemo(() => {
    const shown = new Set(listed.map((c) => c.id))
    return conversations.filter((c) => !c.draft && !shown.has(c.id))
  }, [conversations, listed])
  const chats = useMemo(() => {
    const since = (c: Conversation) =>
      archivedAt(c.sessionMetadata) ??
      askedAt.current.get(c.id) ??
      paged.current.get(c.id) ??
      0
    return hidden
      .filter((c) => isArchived(c.id))
      .sort((a, b) => since(b) - since(a))
  }, [hidden, isArchived])
  const below = useMemo(
    () => hidden.filter((c) => !isArchived(c.id)),
    [hidden, isArchived],
  )

  const archived = useMemo<ArchivedConversations>(
    () => ({ available, chats, below, ...page, load, set, bringBack }),
    [available, chats, below, page, load, set, bringBack],
  )
  return { archived, outweighs, readFromTop }
}
