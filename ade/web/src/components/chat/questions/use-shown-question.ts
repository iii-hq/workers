import {
  type RefObject,
  useCallback,
  useLayoutEffect,
  useState,
  useSyncExternalStore,
} from 'react'
import type { AskEntry } from '@/lib/backend/ask-questions'
import {
  type AnswerDraft,
  draftKey,
  isClosed,
  readDraft,
  shownIndex,
  subscribeDrafts,
} from './answer-drafts'
import { isAboveBox, isAnswerBox, isInComposer } from './question-keys'
import type { ComposerTypingGuard } from './useComposerTypingGuard'

/** The question on screen, and what its answer box starts with. */
export interface ShownQuestion {
  /** Names this answer box; `''` while there is no question. */
  stamp: string
  questionId: string | null
  index: number
  sending: boolean
  seed: AnswerDraft
  /** Whether the composer that comes now takes the caret; `undefined` leaves
   *  it to the chat. */
  focus: boolean | undefined
  /** It came over a message somebody was writing. Its box waits for a click or
   *  the Tab key: what they type on is not their answer. */
  aside: boolean
  /** The message this began with: one written into since has a composer of its
   *  own, and `focus` isn't about that. */
  generation: number
  /** The person was in this composer or its question, also while it was
   *  locked and could hold no focus. */
  here: boolean
  locked: boolean
}

const NOTHING: ShownQuestion = {
  stamp: '',
  questionId: null,
  index: 0,
  sending: false,
  seed: {},
  focus: undefined,
  aside: false,
  generation: 0,
  here: false,
  locked: false,
}

/** What is on screen, kept until something else is: read while drawing, so the
 *  same question has to be the same object. */
function createView() {
  let shown = NOTHING
  return {
    last: () => shown,
    show: (stamp: string, next: (before: ShownQuestion) => ShownQuestion) => {
      if (shown.stamp !== stamp) shown = next(shown)
      return shown
    },
  }
}

/**
 * The first question that is the person's to answer now, once the typing guard
 * lets it through. Changes only with what replaces the composer, never at a
 * letter typed.
 */
export function useShownQuestion({
  entries,
  enabled,
  guard: { seen, held, onRequests },
  sessionId,
  chatRef,
  generation,
  reseeds,
  touch,
  hasMessage,
}: {
  entries: readonly AskEntry[] | null
  enabled: boolean
  guard: ComposerTypingGuard
  sessionId: string
  chatRef: RefObject<HTMLElement | null>
  /** Goes up whenever the chat writes into the unsent message itself. */
  generation: number
  /** Goes up when this view alone has to show its answer anew. */
  reseeds: number
  /** A caret brings up a keyboard here. */
  touch: boolean
  /** Whether the chat has an unsent message. */
  hasMessage: () => boolean
}): {
  shown: ShownQuestion
  read: () => ShownQuestion
  /** One waits until the person pauses. */
  waiting: boolean
} {
  const [view] = useState(createView)
  const first = useCallback(
    () =>
      (enabled &&
        entries?.find(
          ({ phase, questionId, waitsOnAgent }) =>
            phase === 'waiting' &&
            !waitsOnAgent &&
            !isClosed(draftKey(sessionId, questionId)),
        )) ||
      null,
    [entries, enabled, sessionId],
  )
  const read = useCallback(() => {
    const entry = first()
    // Not asked about yet (below): nothing changes before the guard has.
    if (entry && !seen.has(entry.questionId)) return view.last()
    if (!entry || held.has(entry.questionId)) {
      return view.show('', (before) => ({
        ...NOTHING,
        generation,
        ...focusAfter(before, chatRef.current, true, touch),
      }))
    }
    const { questionId, questions } = entry
    const draft = readDraft(draftKey(sessionId, questionId))
    const index = shownIndex(draft, questions)
    const { sending, seed } = draft
    const stamp = JSON.stringify([questionId, index, sending, seed, reseeds])
    return view.show(stamp, (before) => {
      const chat = chatRef.current
      const locked = sending || !questions[index].freeText
      const after = focusAfter(before, chat, false, touch)
      const aside =
        !locked && after.here && staysAside(before, chat, hasMessage)
      return {
        stamp,
        questionId,
        index,
        sending,
        seed: draft.answers[index] ?? {},
        generation,
        locked,
        ...after,
        aside,
        focus: after.focus && !aside,
      }
    })
  }, [
    first,
    seen,
    held,
    sessionId,
    chatRef,
    generation,
    reseeds,
    touch,
    view,
    hasMessage,
  ])
  const shown = useSyncExternalStore(subscribeDrafts, read, () => NOTHING)

  // One question at a time meets the guard: one behind another arrives when
  // its turn comes, and may find the person typing then.
  const firstId = useCallback(() => first()?.questionId ?? null, [first])
  const next = useSyncExternalStore(subscribeDrafts, firstId, () => null)
  useLayoutEffect(
    () => onRequests(next === null ? [] : [next]),
    [next, onRequests],
  )
  return { shown, read, waiting: next !== null && held.has(next) }
}

/** Whether the answer box that comes leaves the caret alone. */
function staysAside(
  before: ShownQuestion,
  chat: Element | null,
  hasMessage: () => boolean,
): boolean {
  const active = document.activeElement
  if (before.questionId !== null) {
    // Until they go to the question themselves.
    return (
      before.aside &&
      (active === document.body || !!active?.matches('.composer-shell'))
    )
  }
  // The box may not have handed over its last letters yet.
  const words = isAnswerBox(active, chat) ? active?.textContent : ''
  return hasMessage() || Boolean(words?.trim())
}

/**
 * The composer that goes is still on the page. The next one takes the caret
 * only when the person was here, so a question never takes the keyboard from
 * another pane. On the options the panel keeps the focus itself, and after the
 * last answer a phone's keyboard closes.
 */
function focusAfter(
  before: ShownQuestion,
  chat: Element | null,
  done: boolean,
  touch: boolean,
): Pick<ShownQuestion, 'focus' | 'here'> {
  const active = document.activeElement
  const here =
    before.locked && active === document.body
      ? before.here
      : isInComposer(active, chat) || isAboveBox(active, chat)
  if (done && touch) return { here, focus: false }
  const onOptions = !done && active?.closest('[data-question-panel]') != null
  return { here, focus: here && !onOptions }
}
