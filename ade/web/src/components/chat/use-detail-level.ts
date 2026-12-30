import { useEffect, useMemo, useRef, useState } from 'react'
import { useFunctionCallRenderers } from '@/components/function-call/renderer-registry'
import { leavesOut, useChatDetail } from '@/lib/chat-detail'
import type { FunctionCallMessage, Message } from '@/types/chat'
import {
  type callFactsReader,
  chatAtDetail,
  createWiderFolds,
  type DetailView,
  hiddenActivity,
  needsResult,
} from './detail-level'
import type { Fold } from './turn-folds'
import type { TurnVisualPhase } from './turn-visual-state'

const NONE: ReadonlySet<never> = new Set()

interface DetailLevelOptions {
  messages: Message[]
  phase: TurnVisualPhase
  awaitingQuestionIds: readonly string[]
  factsOf: ReturnType<typeof callFactsReader>
  liveBackgroundCalls: ReadonlySet<string>
  /** The lines of finished turns and of replaced updates: what is behind them
   *  the level leaves to them. */
  folds: readonly Fold[]
  /** The message a jump lands on: its turn opens when it is hidden. */
  focusMessageId?: string | null
  /** Somebody else asks which calls failed, also where the level leaves nothing
   *  out. */
  readsResults?: boolean
  /** Reads the whole entries of placeholder calls. */
  loadCalls?: (
    calls: readonly FunctionCallMessage[],
  ) => Promise<boolean> | undefined
}

/** The transcript at the chosen detail level (`detail-level.ts`), and what the
 *  reader opened in it. */
export function useDetailLevel({
  messages,
  phase,
  awaitingQuestionIds,
  factsOf,
  liveBackgroundCalls,
  folds,
  focusMessageId,
  readsResults = false,
  loadCalls,
}: DetailLevelOptions): Omit<DetailView, 'besides'> & {
  /** The chat may show less than there is. */
  reduced: boolean
  /** The lines, with what the level hides besides. */
  folds: readonly Fold[]
  activity: string | null
  toggleSteps: (markerId: string) => void
  /** Shows these messages at every level, or leaves them to it again. */
  setTurnOpen: (messageIds: Iterable<string>, open: boolean) => void
} {
  const detail = useChatDetail()
  const renderers = useFunctionCallRenderers()
  const [opened, setOpened] = useState<ReadonlySet<string>>(NONE)
  const [asked, setAsked] = useState<ReadonlySet<FunctionCallMessage>>(NONE)
  const turnActive = phase !== 'idle'
  const view = useMemo(
    () =>
      chatAtDetail(messages, detail, {
        factsOf,
        turnActive,
        awaitingQuestionIds: new Set(awaitingQuestionIds),
        liveBackgroundCalls,
        asked,
        opened,
        folds,
      }),
    [
      messages,
      detail,
      factsOf,
      turnActive,
      awaitingQuestionIds,
      liveBackgroundCalls,
      asked,
      opened,
      folds,
    ],
  )
  const [widerFolds] = useState(createWiderFolds)
  // In the render the request arrives, so the landing finds its row.
  if (focusMessageId && view.hiddenIds.has(focusMessageId)) {
    setOpened(new Set([...opened, focusMessageId]))
  }

  // A page leaves results out, and a failure may be in one. Each placeholder is
  // asked for once, however often the list redraws; one from a later read of
  // the same page is a new object, and asked for again.
  const requestedRef = useRef(new WeakSet<FunctionCallMessage>())
  useEffect(() => {
    if (!leavesOut(detail) && !readsResults) return
    const calls = messages.filter(
      (message): message is FunctionCallMessage =>
        message.role === 'function-call' &&
        !requestedRef.current.has(message) &&
        needsResult(message, renderers),
    )
    if (calls.length === 0) return
    for (const call of calls) requestedRef.current.add(call)
    void Promise.resolve(loadCalls?.(calls))
      .catch(() => false)
      .then(() => setAsked((current) => new Set([...current, ...calls])))
  }, [messages, detail, readsResults, renderers, loadCalls])

  const setTurnOpen = (messageIds: Iterable<string>, open: boolean) => {
    const next = new Set(opened)
    for (const id of messageIds) {
      if (open) next.add(id)
      else next.delete(id)
    }
    setOpened(next)
  }
  const toggleSteps = (markerId: string) => {
    const turn = view.steps.get(markerId)
    if (turn) setTurnOpen(turn.messageIds, !turn.open)
  }
  return {
    messages: view.messages,
    steps: view.steps,
    hiddenIds: view.hiddenIds,
    folds: widerFolds(folds, view.besides),
    reduced: leavesOut(detail),
    activity: hiddenActivity(messages, view.hiddenIds, phase),
    toggleSteps,
    setTurnOpen,
  }
}
