/*
 * The rules follow T3 Code's
 * (packages/client-runtime/src/state/threadActivityAnnouncement.ts).
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { AWAITING_ANSWER_REASON } from '@/lib/chat-activity'
import { formatStopReason } from '@/lib/format-stop-reason'
import type { ConversationStatus } from '@/types/chat'
import type { AwaitingQuestion } from '../use-awaiting-questions'
import { cutText } from './cut-text'

/** The harness's reason for a turn that was stopped. */
const STOPPED_REASON = 'stopped'
const REASON_MAX_LENGTH = 300

export interface TurnSnapshot {
  /** The chat reads as working: a turn runs, or a send is on its way. */
  readonly working: boolean
  /** A command can own the working status between turns. */
  readonly compacting?: boolean
  readonly newTurn?: boolean
  readonly status: ConversationStatus | undefined
  readonly statusReason: string | undefined
  /** When the server last reported the status. */
  readonly statusAt: number | undefined
  /** The question cards that wait on the person. */
  readonly questions: readonly Pick<AwaitingQuestion, 'questionId' | 'title'>[]
}

export interface TurnStatusMemory {
  /**
   * A working status can arrive before the turn or command that owns it.
   * `since` is the first status timestamp, `asked` tracks spoken questions.
   */
  readonly turn: {
    readonly since: number | undefined
    readonly asked: boolean
    readonly activity: 'unknown' | 'turn' | 'compaction'
  } | null
  /** Every question seen, so none is news twice. */
  readonly questions: ReadonlySet<string>
}

export interface TurnNews {
  /** Said politely, after what is being read. */
  readonly status: string | null
  /** Why the turn failed: said at once. */
  readonly failure: string | null
}

/**
 * Decides what a screen reader hears when the open chat's turn changes state.
 * The first look at a chat is a silent baseline, so opening or switching chats
 * never replays what already happened. A call that needs approval is not said
 * here: `ChatView` announces it, by name, the moment the gate reports it.
 */
export function nextTurnStatus(
  previous: TurnStatusMemory | null,
  next: TurnSnapshot,
): { memory: TurnStatusMemory; news: TurnNews } {
  const questions = new Set([
    ...(previous?.questions ?? []),
    ...next.questions.map((question) => question.questionId),
  ])
  const silent = { status: null, failure: null }

  const begun = {
    since: next.statusAt,
    asked: false,
    activity: next.newTurn
      ? 'turn'
      : next.compacting
        ? 'compaction'
        : 'unknown',
  } as const
  if (previous === null) {
    const turn = next.working ? begun : null
    return { memory: { turn, questions }, news: silent }
  }

  const started = previous.turn === null && next.working
  const turn = started ? begun : previous.turn
  // A question found later (an old card the harness still holds open) is history.
  if (turn === null) return { memory: { turn, questions }, news: silent }

  const fresh = next.questions.filter(
    (question) => !previous.questions.has(question.questionId),
  )
  const question =
    fresh.length > 0
      ? `Needs your answer: ${fresh
          .map((item) => cutText(item.title, REASON_MAX_LENGTH))
          .join(' ')}`
      : null
  const asked = turn.asked || question !== null

  if (next.working) {
    // A turn can take over without an idle status in between.
    const advanced = turn.since !== next.statusAt && !next.compacting
    let activity = turn.activity
    if (next.newTurn || asked || advanced) activity = 'turn'
    else if (activity === 'unknown' && next.compacting) activity = 'compaction'
    const start = started && activity !== 'compaction'
    return {
      memory: { turn: { ...turn, activity, asked }, questions },
      news: { status: question ?? (start ? 'Working' : null), failure: null },
    }
  }

  // Stop shows the chat as idle at once; the ending waits for the harness to
  // say how the turn really ended.
  if (next.status === undefined || next.status === 'working') {
    return {
      memory: { turn: { ...turn, asked }, questions },
      news: { status: question, failure: null },
    }
  }

  const memory = { turn: null, questions }
  // The harness restores the previous turn's status after a command.
  if (
    turn.activity === 'compaction' ||
    (turn.activity === 'unknown' && next.compacting)
  ) {
    return { memory, news: silent }
  }
  // Nothing newer from the server: the message never got there, and that is
  // said where the send fails.
  if (next.statusAt === turn.since) return { memory, news: silent }
  if (next.status === 'error') {
    const reason = next.statusReason
      ? cutText(next.statusReason, REASON_MAX_LENGTH)
      : undefined
    return {
      memory,
      news: { status: null, failure: formatStopReason('error', reason) },
    }
  }
  if (next.statusReason === AWAITING_ANSWER_REASON) {
    const status = question ?? (asked ? null : 'Needs your answer')
    return { memory, news: { status, failure: null } }
  }
  if (next.status === 'idle') return { memory, news: silent }
  const status = next.statusReason === STOPPED_REASON ? 'Stopped' : 'Done'
  return { memory, news: { status, failure: null } }
}
