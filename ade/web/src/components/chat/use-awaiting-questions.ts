import { useEffect, useMemo, useState } from 'react'
import type { AskCardState, ChatBackend } from '@/lib/backend/types'
import { type QuestionCardRef, questionCardsIn } from '@/lib/chat-activity'
import type { Message } from '@/types/chat'

/** A question card still waiting on the person, as the notice lists it. */
export type AwaitingQuestion = Pick<
  QuestionCardRef,
  'messageId' | 'questionId' | 'header' | 'title' | 'questionCount' | 'turnId'
> & {
  /** Its agent waits and can't be told of a dismissal. */
  needsAnswer?: boolean
}

export interface AwaitingQuestionsOptions {
  backend: Pick<ChatBackend, 'askStates' | 'onAskChanged'>
  sessionId: string
  messages: readonly Message[]
  /** The chat waits on the person's answer (`isWaitingOnAnswer`); a change
   *  is a turn boundary, which re-reads the harness. */
  waitingOnAnswer: boolean
  /** `harness::ask` question ids being dismissed from the notice: they stop
   *  counting as waiting at once, before the harness confirms it. */
  dismissed?: ReadonlySet<string>
}

/**
 * The question cards (`harness::ask`) in this chat that still wait on the
 * person, oldest first, with what each asks (for the notice's list).
 *
 * What the harness knows wins (`askStates`): an open ask entry waits, a
 * settled one does not, whichever tab or channel settled it. A card it
 * knows nothing about (asked through an agent's own tool path, or the read
 * failed) waits until the person says something after it: a reply in the
 * composer answers it as well as the card would, and an old card the chat
 * has long moved past is not news. A card being dismissed from the notice
 * does not wait either.
 */
export function useAwaitingQuestions({
  backend,
  sessionId,
  messages,
  waitingOnAnswer,
  dismissed,
}: AwaitingQuestionsOptions): readonly AwaitingQuestion[] {
  const cards = useMemo(() => questionCardsIn(messages), [messages])
  const lastUserIndex = useMemo(() => {
    for (let index = messages.length - 1; index >= 0; index--) {
      if (messages[index].role === 'user') return index
    }
    return -1
  }, [messages])
  const cardKey = cards.map((card) => card.questionId).join('\n')
  const [known, setKnown] = useState<ReadonlyMap<string, AskCardState> | null>(
    null,
  )
  const { askStates, onAskChanged } = backend

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new card or a turn boundary is the re-read trigger.
  useEffect(() => {
    if (!askStates || cardKey === '') {
      setKnown(null)
      return
    }
    let live = true
    let request = 0
    const refresh = () => {
      const mine = ++request
      askStates(sessionId).then(
        (states) => {
          if (live && mine === request) setKnown(states)
        },
        () => {
          if (live && mine === request) setKnown(null)
        },
      )
    }
    refresh()
    const off = onAskChanged?.(sessionId, refresh)
    return () => {
      live = false
      off?.()
    }
  }, [askStates, onAskChanged, sessionId, cardKey, waitingOnAnswer])

  const waiting = useMemo(
    () =>
      cards
        .filter((card) => {
          const state = known?.get(card.questionId)
          const waits = state ? state !== 'settled' : card.index > lastUserIndex
          return waits && !dismissed?.has(card.questionId)
        })
        .map((card) => ({
          ...card,
          needsAnswer: known?.get(card.questionId) === 'needs-answer',
        })),
    [cards, known, lastUserIndex, dismissed],
  )
  // One array per distinct answer, so the list's effects only re-run when
  // the set of waiting cards (or what they say) changes.
  const key = waiting
    .map(
      (card) =>
        `${card.messageId}\u0000${card.questionId}\u0000${card.header}\u0000${card.title}\u0000${card.needsAnswer}`,
    )
    .join('\n')
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed by content.
  return useMemo(
    () =>
      waiting.map(
        ({
          messageId,
          questionId,
          header,
          title,
          questionCount,
          turnId,
          needsAnswer,
        }) => ({
          messageId,
          questionId,
          header,
          title,
          questionCount,
          turnId,
          needsAnswer,
        }),
      ),
    [key],
  )
}
