/*
 * From T3 Code (apps/web/src/components/chat/ThreadActivityAnnouncer.tsx),
 * adapted to this chat.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { memo, useEffect, useRef } from 'react'
import { useFunctionCallRenderers } from '@/components/function-call/renderer-registry'
import { useLiveRegion } from '@/hooks/use-live-region'
import { markdownPlainText } from '@/lib/markdown-plain-text'
import {
  type ScreenReaderLevel,
  useScreenReaderLevel,
} from '@/lib/screen-reader-level'
import type { Conversation, Message } from '@/types/chat'
import { compactCommand, observeCompactions } from './compaction'
import { cutText } from './cut-text'
import { stepWords } from './step-words'
import { type TurnRows, turnDetail } from './turn-detail'
import {
  nextTurnStatus,
  type TurnSnapshot,
  type TurnStatusMemory,
} from './turn-status'

// Long enough for a screen reader to finish a short label before the next one.
const STEP_GAP_MS = 2_000
// A polite region queues what it can't say yet, so steps written while a
// message is still being read would all be heard late. They wait this long.
const HOLD_MS_PER_CHARACTER = 50
const HOLD_MAX_MS = 15_000

const STEP_MAX_LENGTH = 120
// Parsing is synchronous, and nobody listens to a longer message through a
// live region.
const MESSAGE_MAX_LENGTH = 2_000

function holdAfter(text: string): number {
  return Math.min(
    HOLD_MAX_MS,
    Math.max(STEP_GAP_MS, text.length * HOLD_MS_PER_CHARACTER),
  )
}

function messageWords(markdown: string): string | null {
  const cut = markdown.length > MESSAGE_MAX_LENGTH
  const text = markdownPlainText(
    cut ? markdown.slice(0, MESSAGE_MAX_LENGTH) : markdown,
  )
  if (!text) return null
  return `Agent: ${text}${cut ? '… More in the chat.' : ''}`
}

/** One write, since a second write to a region replaces the first unheard. */
function asOneAnnouncement(texts: readonly string[]): string {
  return texts
    .map((text, index) =>
      index === texts.length - 1 || /[.!?:…]$/.test(text) ? text : `${text}.`,
    )
    .join(' ')
}

/** The transcript ends in a failure notice, though the turn completed. One
 *  above a newer reply is of an earlier try. */
function endedInFailure(messages: readonly Message[]): boolean {
  for (let index = messages.length - 1; index >= 0; index--) {
    const message = messages[index]
    if (message.role !== 'system') return false
    if (message.kind === 'turn-failure') return true
  }
  return false
}

interface Memory {
  chat: string
  level: ScreenReaderLevel
  status: TurnStatusMemory
  lastRow?: string
  pendingCommand?: string
  /** The turn's rows at the last look; null at the `status` level. */
  rows: TurnRows | null
  /** The chat was opened and its transcript is not here yet. */
  loading: boolean
}

/**
 * What a screen reader hears of the open chat's turns, at the level the person
 * picked in Settings. It reads the transcript itself, so what the chat hides on
 * screen changes nothing here. Status has a region of its own, so one that
 * lands a moment after a message doesn't replace it unheard.
 */
export const TurnAnnouncer = memo(function TurnAnnouncer({
  conversation,
  messages,
  working,
  questions,
  onFailure,
}: {
  conversation: Conversation
  messages: readonly Message[]
  working: boolean
  questions: TurnSnapshot['questions']
  /** Says why a turn failed, at once. */
  onFailure: (text: string) => void
}) {
  const level = useScreenReaderLevel()
  const renderers = useFunctionCallRenderers()
  const statusRegion = useLiveRegion()
  const detailRegion = useLiveRegion()
  const memoryRef = useRef<Memory | null>(null)
  /** The step last said (or there at the first look), and when the next may be. */
  const stepRef = useRef<{ said: string | null; quietUntil: number }>({
    said: null,
    quietUntil: 0,
  })

  const { id: chat, status, statusReason } = conversation
  const statusAt = conversation.serverStatusUpdatedAt
  const unread = conversation.hydrated === false
  const sending = !!conversation.awaitedTurn

  useEffect(() => {
    return observeCompactions(chat, (words, event, sawStart) => {
      const memory = memoryRef.current
      if (memory?.chat !== chat) return
      // Automatic compaction still belongs to the turn.
      if (event.trigger === 'command') {
        const turn = memory.status.turn
        // The start can follow the working status. A late completion
        // must leave the next turn alone.
        if (
          turn?.activity === 'unknown' &&
          !sawStart &&
          event.status !== 'busy'
        ) {
          memory.status = {
            ...memory.status,
            turn: { ...turn, activity: 'compaction' },
          }
        }
        if (!turn && event.phase === 'started') {
          memory.pendingCommand = event.compaction_id
        } else if (memory.pendingCommand === event.compaction_id) {
          memory.pendingCommand = undefined
        }
      }
      statusRegion.announce(words)
    })
  }, [chat, statusRegion])

  useEffect(() => {
    const step = stepRef.current
    const memory = memoryRef.current?.chat === chat ? memoryRef.current : null
    // While a chat loads, a turn that was not known to run is no news.
    const previous =
      memory?.loading && memory.status.turn === null ? null : memory
    const last = messages.at(-1)
    const compacting = !!memory?.pendingCommand || compactCommand(messages)
    const newTurn =
      sending ||
      (!!previous &&
        !previous.loading &&
        last?.role === 'user' &&
        !last.command &&
        last.id !== previous.lastRow)
    const snapshot = {
      working,
      compacting,
      newTurn,
      status,
      statusReason,
      statusAt,
      questions,
    }
    const pendingCommand = working ? undefined : memory?.pendingCommand
    // The first look at the rows waits for the transcript; the status is known
    // without it, and a turn may end before it is here. A chat already followed
    // goes on: its first send, or a reconnect, only has it read again.
    if (previous === null && unread) {
      memoryRef.current = {
        chat,
        level,
        status: nextTurnStatus(null, snapshot).memory,
        lastRow: last?.id,
        pendingCommand,
        rows: null,
        loading: true,
      }
      stepRef.current = { said: null, quietUntil: 0 }
      statusRegion.clear()
      detailRegion.clear()
      return
    }
    const turn = nextTurnStatus(previous?.status ?? null, snapshot)
    // A new level starts from what the turn already holds, so raising it
    // mid-turn replays nothing.
    const known = previous?.level === level ? previous.rows : null
    const detail = level === 'status' ? null : turnDetail(messages, known)
    memoryRef.current = {
      chat,
      level,
      status: turn.memory,
      lastRow: last?.id,
      pendingCommand,
      // Rows of a transcript that is not here yet are no baseline.
      rows: unread && known === null ? null : (detail?.rows ?? null),
      loading: unread && previous?.loading === true,
    }
    if (known === null) step.said = detail?.step?.id ?? null
    if (previous === null) {
      step.quietUntil = 0
      statusRegion.clear()
      detailRegion.clear()
      return
    }

    if (turn.news.failure !== null) onFailure(turn.news.failure)
    // A turn that ended without what was asked of it has a failure notice of
    // its own, said where it lands: "Done" after it would take it back.
    const said =
      turn.news.status === 'Done' && endedInFailure(messages)
        ? null
        : turn.news.status
    // A turn that already ended is history, however late its rows arrive.
    const live = working || previous.status.turn !== null
    const written = live
      ? (detail?.messages ?? [])
          .map(messageWords)
          .filter((text) => text !== null)
      : []
    if (written.length > 0) {
      // NVDA reads two regions written in the same frame in either order, so a
      // status that lands with a message is read as its last sentence.
      const text = asOneAnnouncement(
        said === null ? written : [...written, said],
      )
      detailRegion.announce(text)
      step.quietUntil = Date.now() + holdAfter(text)
    } else if (said !== null) {
      statusRegion.announce(said)
      step.quietUntil = Math.max(step.quietUntil, Date.now() + holdAfter(said))
    }

    const next = level === 'everything' && working ? detail?.step : null
    if (!next || next.id === step.said) return
    const speak = () => {
      const words = next.call ? stepWords(next.call, renderers) : 'Thinking'
      const text = cutText(words, STEP_MAX_LENGTH)
      detailRegion.announce(text)
      step.said = next.id
      step.quietUntil = Date.now() + holdAfter(text)
    }
    const wait = step.quietUntil - Date.now()
    if (wait <= 0) {
      speak()
      return
    }
    // The next look takes the step over, or a newer one replaces it.
    const timer = setTimeout(speak, wait)
    return () => clearTimeout(timer)
  }, [
    chat,
    unread,
    sending,
    level,
    messages,
    working,
    status,
    statusReason,
    statusAt,
    questions,
    onFailure,
    renderers,
    statusRegion,
    detailRegion,
  ])

  // No role="status": Orca 50 maps it to a status bar in Chromium and drops
  // its updates.
  return (
    <>
      <div
        ref={detailRegion.attach}
        data-turn-announcer="detail"
        aria-live="polite"
        className="sr-only"
      />
      <div
        ref={statusRegion.attach}
        data-turn-announcer="status"
        aria-live="polite"
        className="sr-only"
      />
    </>
  )
})
