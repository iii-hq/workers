import { useEffect, useMemo, useRef, useState } from 'react'
import { useFunctionCallRenderers } from '@/components/function-call/renderer-registry'
import { useChatDetail } from '@/lib/chat-detail'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { useLiveBackgroundCalls } from './background/background-store'
import {
  callFactsReader,
  chatAtDetail,
  type DetailView,
  hiddenActivity,
  needsResult,
} from './detail-level'
import type { TurnVisualPhase } from './turn-visual-state'

const NONE: ReadonlySet<never> = new Set()

interface DetailLevelOptions {
  messages: Message[]
  phase: TurnVisualPhase
  awaitingQuestionIds: readonly string[]
  /** The message a jump lands on: its turn opens when it is hidden. */
  focusMessageId?: string | null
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
  focusMessageId,
  loadCalls,
}: DetailLevelOptions): DetailView & {
  /** Something is hidden by the level, not by a fold. */
  reduced: boolean
  activity: string | null
  toggleSteps: (markerId: string) => void
} {
  const detail = useChatDetail()
  const renderers = useFunctionCallRenderers()
  const liveBackgroundCalls = useLiveBackgroundCalls()
  const factsOf = useMemo(() => callFactsReader(renderers), [renderers])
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
    ],
  )
  // In the render the request arrives, so the landing finds its row.
  if (focusMessageId && view.hiddenIds.has(focusMessageId)) {
    setOpened(new Set([...opened, focusMessageId]))
  }

  // A page leaves results out, and a failure may be in one. Each placeholder is
  // asked for once, however often the list redraws; one from a later read of
  // the same page is a new object, and asked for again.
  const requestedRef = useRef(new WeakSet<FunctionCallMessage>())
  useEffect(() => {
    if (detail === 'all') return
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
  }, [messages, detail, renderers, loadCalls])

  const toggleSteps = (markerId: string) => {
    const turn = view.steps.get(markerId)
    if (!turn) return
    const next = new Set(opened)
    for (const id of turn.messageIds) {
      if (turn.open) next.delete(id)
      else next.add(id)
    }
    setOpened(next)
  }
  return {
    ...view,
    reduced: detail !== 'all',
    activity: hiddenActivity(messages, view.hiddenIds, phase),
    toggleSteps,
  }
}
