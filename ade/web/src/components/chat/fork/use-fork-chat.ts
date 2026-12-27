import { useCallback, useEffect, useMemo, useRef } from 'react'
import { errText } from '@/lib/errors'
import { openMentionSession } from '@/lib/mentions/open-session'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import type { Conversation } from '@/types/chat'
import {
  copiesOf,
  type ForkLinks,
  isUnfinished,
  originalOf,
  rowOf,
  unfinishedOf,
} from './fork-links'
import { startFork, useForking } from './fork-runs'

export interface ForkChat {
  links: ForkLinks
  /**
   * Forks from the last finished reply. `words` wait in the copy's composer,
   * unsent. `askedAt` is the reply an earlier page asked at. False when the
   * words are the caller's again: `onFailed` said why.
   */
  forkFromHere: (words: string, askedAt?: string) => Promise<boolean>
}

/**
 * Forking for one chat view: the action, and where its originals and copies
 * stand in the transcript. `canFork` is false where a copy can't go on; the
 * links show all the same.
 */
export function useForkChat({
  conversation,
  known,
  canFork,
  working,
  onStarted,
  onFailed,
}: {
  conversation: Conversation
  known: readonly Conversation[] | undefined
  canFork: boolean
  /** A turn runs: what it wrote so far can't be forked. */
  working: boolean
  onStarted: () => void
  onFailed: (why: string) => void
}): ForkChat {
  const { id, messages } = conversation
  // The person went elsewhere while the copy was made: they stay there.
  const shown = useRef<string | null>(null)
  useEffect(() => {
    shown.current = id
    return () => {
      shown.current = null
    }
  }, [id])

  // A message that just joined the turn hides which one runs until it writes
  // again, so it is remembered as long as the chat works.
  const running = useRef<{ id: string; turn: string | null } | null>(null)
  const seen = unfinishedOf(messages, working)
  if (seen && running.current?.id === id) seen.turn ??= running.current.turn
  running.current = seen && { id, turn: seen.turn }
  // Keyed on what they say, so no reply is drawn again while one streams.
  const unfinishedKey = JSON.stringify(seen)
  const originalKey = JSON.stringify(originalOf(conversation))
  const copiesKey = JSON.stringify(copiesOf(conversation, known ?? []))
  const replies = useForking(id)
  const forkingKey = JSON.stringify(
    replies
      .filter(Boolean)
      .map((reply) => [reply, rowOf(messages, reply, Infinity)]),
  )

  const heard = useRef({ onStarted, onFailed, messages, unfinished: seen })
  heard.current = { onStarted, onFailed, messages, unfinished: seen }
  const run = useCallback(
    async (
      entryId?: string,
      words?: string,
      askedAt?: string,
    ): Promise<boolean> => {
      const { messages, unfinished } = heard.current
      let last = ''
      for (const message of messages) {
        const { role, id } = message
        if (role !== 'assistant' || isUnfinished(message, unfinished)) continue
        last = entryIdOfMessage(id)
      }
      const reply = entryId ?? askedAt ?? last
      const fork = startFork(id, { entryId, words, reply })
      if (!fork) {
        heard.current.onFailed(
          'A copy of this chat is being made. Send /fork again when it is there.',
        )
        return false
      }
      heard.current.onStarted()
      try {
        const copy = await fork.made
        if (shown.current === id) openMentionSession(copy)
        return true
      } catch (error) {
        if (fork.joined) return true
        heard.current.onFailed(errText(error))
        return false
      }
    },
    [id],
  )

  const links = useMemo<ForkLinks>(
    () => ({
      ...(canFork ? { fork: (entryId: string) => run(entryId) } : {}),
      forking: new Map(JSON.parse(forkingKey) as [string, string | null][]),
      unfinished: JSON.parse(unfinishedKey) as ForkLinks['unfinished'],
      original: JSON.parse(originalKey) as ForkLinks['original'],
      copies: new Map(JSON.parse(copiesKey) as [string, string[]][]),
    }),
    [canFork, run, forkingKey, unfinishedKey, originalKey, copiesKey],
  )
  const forkFromHere = useCallback(
    async (words: string, askedAt?: string) => {
      if (canFork) return run(undefined, words, askedAt)
      heard.current.onFailed('There is no reply to fork from yet.')
      return false
    },
    [canFork, run],
  )
  return { links, forkFromHere }
}
