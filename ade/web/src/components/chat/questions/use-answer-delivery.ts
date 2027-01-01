import { useCallback, useRef, useState } from 'react'
import { useStableCallback } from '@/hooks/use-stable-callback'
import type { AskAnswer, AskEntry } from '@/lib/backend/ask-questions'
import { errText } from '@/lib/errors'
import {
  draftKey,
  draftKeysOf,
  readDraft,
  settleDraft,
  type Unsent,
  writeDraft,
} from './answer-drafts'

/** Answers on their way, whichever view of the chat sent them. */
const onTheirWay = new Set<string>()

/** The chats on screen, to read their questions again once one is through or
 *  has failed: the view that sent it may be gone by then. */
const views = new Set<{ sessionId: string; refresh: () => void }>()

export function onDelivered(
  sessionId: string,
  refresh: () => void,
): () => void {
  const view = { sessionId, refresh }
  views.add(view)
  return () => void views.delete(view)
}

/** `null` is a dismissal. */
type Sent = readonly AskAnswer[] | null

const sayingOf = (answers: Sent) =>
  JSON.stringify(
    answers?.map(({ choice, choices, other, attachments }) => [
      [...(choices ?? (choice ? [choice] : []))].sort(),
      other?.trim() ?? '',
      (attachments ?? []).map((block) => block.attachment_id).sort(),
    ]) ?? null,
  )

/** Whether the closed question got what was sent here, though the reply said
 *  otherwise or never came. */
function counted(sent: Sent, entry: AskEntry | undefined): boolean {
  const dismissed = entry?.outcome === 'dismissed'
  if (sent === null) return dismissed
  return !dismissed && sayingOf(sent) === sayingOf(entry?.answers ?? null)
}

/** The card's words for it (`harness/ui`). */
const LATE = 'Already settled. Your last choice was not sent.'
const CLOSED = 'The question closed. What you typed is with your message.'

/**
 * Hands answers and dismissals to the harness, one per question, and clears up
 * after questions that closed: what the agent never got comes back through
 * `giveBack`.
 */
export function useAnswerDelivery({
  sessionId,
  giveBack,
  notify,
}: {
  sessionId: string
  giveBack: (unsent: Unsent) => void
  notify: (text: string) => void
}) {
  const attempts = useRef(new Map<string, Sent>())
  /** Whether the last question to close was answered or dismissed here. */
  const settledHere = useRef(false)
  /** What became of a question that closed other than the person meant. */
  const [notice, setNotice] = useState<string | null>(null)

  const closeUp = useStableCallback(
    (key: string, entry: AskEntry | undefined) => {
      const sent = attempts.current.get(key)
      attempts.current.delete(key)
      settledHere.current = sent !== undefined && counted(sent, entry)
      const unsent = settleDraft(key, entry)
      if (sent !== undefined) {
        if (!counted(sent, entry)) setNotice(LATE)
      } else if (unsent.text || unsent.attachments.length > 0) {
        setNotice(CLOSED)
      }
      giveBack(unsent)
    },
  )

  /** Bring this chat's drafts in line with what the harness says. */
  const onEntries = useCallback(
    (entries: readonly AskEntry[]) => {
      const byKey = new Map(
        entries.map((entry) => [draftKey(sessionId, entry.questionId), entry]),
      )
      const keys = [...draftKeysOf(sessionId), ...attempts.current.keys()]
      for (const key of new Set(keys)) {
        const entry = byKey.get(key)
        // An answer on its way can still fail to arrive.
        if (entry?.phase === 'settling') continue
        if (entry?.phase !== 'waiting') closeUp(key, entry)
        // The harness never got the answer whose reply went missing.
        else if (readDraft(key).sending && !onTheirWay.has(key)) {
          writeDraft(key, { sending: false })
        }
      }
    },
    [sessionId, closeUp],
  )

  const deliver = useStableCallback(
    async (
      key: string,
      prepare: () => Promise<Sent>,
      call: (sent: Sent) => Promise<AskEntry>,
    ) => {
      if (onTheirWay.has(key) || readDraft(key).sending) return
      onTheirWay.add(key)
      setNotice(null)
      writeDraft(key, { sending: true, error: null })
      try {
        const sent = await prepare()
        attempts.current.set(key, sent)
        const settled = await call(sent)
        attempts.current.delete(key)
        settledHere.current = true
        giveBack(settleDraft(key, settled))
        if (settled.outcome === 'not_delivered') {
          notify('Your answer did not reach the agent: it had stopped waiting.')
        }
      } catch (error) {
        // Whether it got through is the harness's to say: the next read either
        // closes the question or opens it for another try.
        writeDraft(key, { error: errText(error) })
      } finally {
        onTheirWay.delete(key)
        for (const view of views) {
          if (view.sessionId === sessionId) view.refresh()
        }
      }
    },
  )

  return {
    notice,
    forgetNotice: useCallback(() => setNotice(null), []),
    onEntries,
    deliver,
    closedHere: useCallback(() => settledHere.current, []),
  }
}
