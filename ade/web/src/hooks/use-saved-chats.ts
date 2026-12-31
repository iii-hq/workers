import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import type { IIIConnectionState } from '@/lib/iii-client'
import { isSavedChat, savedMessages } from '@/lib/saved-copy/chat'
import {
  isSavedCopyInDoubt,
  onSavedCopyInDoubt,
  writeSavedCopy,
} from '@/lib/saved-copy/current'
import { useSavedCopyOn } from '@/lib/saved-copy/setting'
import type { SavedCopy } from '@/lib/saved-copy/store'
import type { Conversation, Message } from '@/types/chat'
import { chatRevision, useRefreshSavedChats } from './use-refresh-saved-chats'

/** At most this often. */
const SAVE_EVERY_MS = 2_000
/** Half as often after each refusal, down to once in about a minute. */
const REFUSALS_COUNTED = 5

/**
 * Keeps the end of each chat that is on screen, and says where the ends from
 * the last visit may be read: `null` once that isn't sure any more. A chat
 * whose agent is working is saved when it is done.
 */
export function useSavedChats({
  copy,
  directory,
  evicted,
  listed,
  watchedIds,
  loadErrors,
  connectionState,
  conversations,
}: {
  /** What `useSavedChatList` was allowed to show. */
  copy: SavedCopy | null
  directory?: ReadonlySet<string>
  evicted?: ReadonlySet<string>
  /** The engine has answered with its own list. */
  listed: boolean
  watchedIds?: ReadonlySet<string>
  loadErrors?: Readonly<Record<string, string>>
  connectionState: IIIConnectionState
  conversations: readonly Conversation[]
}): SavedCopy | null {
  const on = useSavedCopyOn()
  const doubted = useSyncExternalStore(onSavedCopyInDoubt, isSavedCopyInDoubt)

  // Once the live list has arrived, a later connection may belong to a
  // different project. Never show the old transcript again after a break.
  const [listedOnce, setListedOnce] = useState(false)
  const [lost, setLost] = useState(false)
  if (listed && !listedOnce) setListedOnce(true)
  if (listedOnce && connectionState !== 'connected' && !lost) setLost(true)

  useRefreshSavedChats(
    on && listed && !doubted && connectionState === 'connected',
    conversations,
    watchedIds,
  )

  const latest = useRef({ conversations, loadErrors, directory })
  const saved = useRef(new Map<string, readonly Message[]>())
  useEffect(() => {
    // A pinned chat can return with the same messages after an unarchive.
    if (evicted) for (const id of evicted) saved.current.delete(id)
  }, [evicted])
  /** What was refused of each chat, and when it is asked for again: broken
   *  storage stays broken, and one that isn't in the saved list stays out. */
  const refused = useRef(
    new Map<
      string,
      { messages: readonly Message[]; times: number; until: number }
    >(),
  )
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  useEffect(() => {
    void connectionState
    // What failed on the connection before says nothing about this one.
    refused.current.clear()
  }, [connectionState])
  useEffect(() => {
    latest.current = { conversations, loadErrors, directory }
    if (!on) {
      saved.current.clear()
      refused.current.clear()
    }
    const isPaused = ({ id, messages }: Conversation) => {
      const last = refused.current.get(id)
      return last?.messages === messages && Date.now() < last.until
    }
    const waits = (conversation: Conversation) =>
      (latest.current.directory?.has(conversation.id) ?? true) &&
      isSavedChat(conversation) &&
      conversation.hydrated !== false &&
      // A failed read also ends hydration, with just the messages on hand.
      !latest.current.loadErrors?.[conversation.id] &&
      conversation.status !== 'working' &&
      // Empty is news only of a chat that wasn't: its one message failed.
      (conversation.messages.length > 0 ||
        saved.current.has(conversation.id)) &&
      saved.current.get(conversation.id) !== conversation.messages &&
      !isPaused(conversation)
    if (!on || !listed || timer.current || !conversations.some(waits)) return
    timer.current = setTimeout(() => {
      timer.current = null
      const now = Date.now()
      for (const conversation of latest.current.conversations.filter(waits)) {
        const { id, messages } = conversation
        // Asked for once; what was refused is asked for at a later change.
        saved.current.set(id, messages)
        void writeSavedCopy(async (copy) => {
          // While waiting for the engine id this chat may have been archived.
          if (!latest.current.conversations.some((chat) => chat.id === id))
            return false
          return copy.writeChat(id, savedMessages(messages), now, {
            revision: chatRevision(conversation),
            confirmed: latest.current.directory?.has(id),
          })
        }).then((written) => {
          if (written) return void refused.current.delete(id)
          if (saved.current.get(id) === messages) saved.current.delete(id)
          const times = refused.current.get(id)?.times ?? 0
          const pause = SAVE_EVERY_MS * (2 ** times - 1)
          refused.current.set(id, {
            messages,
            times: Math.min(times + 1, REFUSALS_COUNTED),
            until: Date.now() + pause,
          })
        })
      }
    }, SAVE_EVERY_MS)
  }, [on, listed, conversations, loadErrors, directory])
  useEffect(() => {
    // An answer that is taken back was somebody's who is gone.
    if (listed || !timer.current) return
    clearTimeout(timer.current)
    timer.current = null
  }, [listed])
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current)
      timer.current = null
    },
    [],
  )

  return on && !lost && !doubted ? copy : null
}
