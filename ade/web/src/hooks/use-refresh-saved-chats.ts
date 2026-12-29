import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useRef } from 'react'
import { isSavedChat, savedMessages } from '@/lib/saved-copy/chat'
import { writeSavedCopy } from '@/lib/saved-copy/current'
import type { SavedCopy } from '@/lib/saved-copy/store'
import {
  fetchTranscriptTail,
  TRANSCRIPT_TAIL_PAGE_LIMIT,
} from '@/lib/sessions/api'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { Conversation } from '@/types/chat'

/** The list's updated_at, then the time of the last status event. */
export function chatRevision(chat: Conversation): number {
  return chat.serverStatusUpdatedAt ?? chat.updatedAt
}

function refused(error: unknown): boolean {
  const code = errorCode(error)
  const reason =
    !code || code === 'invocation_failed' || code === 'handler_error'
      ? errorMessage(error).split(':')[0]
      : code
  return /^(session\/)?(not_found|forbidden|unauthorized|permission_denied|access_denied|unauthenticated)$/i.test(
    reason,
  )
}

async function refresh(
  copy: SavedCopy,
  id: string,
  revision: number,
  current: () => boolean,
) {
  const at = Date.now()
  try {
    const { items } = await fetchTranscriptTail(id, {
      limit: TRANSCRIPT_TAIL_PAGE_LIMIT,
      timeoutMs: 5_000,
    })
    if (!current()) return
    const messages = savedMessages(transcriptToMessages(items, id))
    await copy.writeChat(id, messages, at, { revision, refresh: true })
  } catch (error) {
    // A timeout says nothing about whether the chat is still there.
    if (current() && refused(error)) await copy.deleteChats([id], at)
  }
}

/** The directory hears about every turn. Only open panels hear the words. */
export function useRefreshSavedChats(
  enabled: boolean,
  conversations: readonly Conversation[],
  watchedIds?: ReadonlySet<string>,
) {
  const update = useRef<(idle: Map<string, number>) => void>(null)
  const inFlight = useRef(Promise.resolve())
  useEffect(() => {
    if (!enabled) return
    let active = true
    let idle = new Map<string, number>()
    const arrivals = new Set<string>()
    const pending = new Set<string>()
    let draining = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const ready = () => active && !document.hidden

    const drain = async () => {
      if (!ready() || !pending.size) return
      await writeSavedCopy(async (copy, connected) => {
        while (ready() && pending.size) {
          // A different tab can save or evict the next chat during a read.
          const saved = await copy.chatRevisions()
          if (!ready() || !connected()) return false
          for (const id of pending) {
            pending.delete(id)
            const revision = idle.get(id)
            if (revision === undefined || !saved.has(id)) continue
            if ((saved.get(id) ?? -Infinity) >= revision) continue
            await refresh(
              copy,
              id,
              revision,
              () => active && connected() && idle.get(id) === revision,
            )
            break
          }
        }
        return true
      })
    }

    const schedule = () => {
      if (timer || !ready()) return
      if (!arrivals.size && (draining || !pending.size)) return
      timer = setTimeout(() => {
        timer = undefined
        // A read in progress can take the next batch only once it is due.
        for (const id of arrivals) pending.add(id)
        arrivals.clear()
        if (draining || !pending.size) return
        draining = true
        inFlight.current = inFlight.current.then(drain).finally(() => {
          draining = false
        })
      }, 500)
    }
    update.current = (next) => {
      for (const id of arrivals) if (!next.has(id)) arrivals.delete(id)
      for (const id of pending)
        if (idle.get(id) !== next.get(id)) pending.delete(id)
      for (const [id, revision] of next)
        if (idle.get(id) !== revision) arrivals.add(id)
      idle = next
      schedule()
    }
    document.addEventListener('visibilitychange', schedule)
    return () => {
      active = false
      update.current = null
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', schedule)
    }
  }, [enabled])

  useEffect(() => {
    if (!enabled) return
    const idle = new Map<string, number>()
    for (const chat of conversations) {
      if (
        chat.hydrated === false &&
        !watchedIds?.has(chat.id) &&
        chat.status !== 'working' &&
        isSavedChat(chat)
      )
        idle.set(chat.id, chatRevision(chat))
    }
    update.current?.(idle)
  }, [enabled, conversations, watchedIds])
}
