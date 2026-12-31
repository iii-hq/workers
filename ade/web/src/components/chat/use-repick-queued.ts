import {
  type Dispatch,
  type SetStateAction,
  useCallback,
  useEffect,
  useRef,
  useState,
} from 'react'
import { toThinkingLevel } from '@/lib/backend/real'
import type {
  ChatBackend,
  PickedModel,
  QueuedMessagePreview,
} from '@/lib/backend/types'
import { errText } from '@/lib/errors'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import { THINKING_LOWEST } from '@/types/chat'

export interface RepickQueuedInput {
  conversationId: string
  harnessId: string
  /** What the composer shows, and what a send would name. */
  picked: PickedModel
  /** Counts what the person picked in this view: a new number is a new pick. */
  picks: number
  /** The harness's queue as it was last read. */
  rows: readonly QueuedMessagePreview[]
  setRows: Dispatch<SetStateAction<QueuedMessagePreview[]>>
  /** Messages whose send has not answered yet, a new set at each change. */
  pending: ReadonlySet<string>
  /** Absent where a waiting message keeps the model it was sent with. */
  repickQueued: ChatBackend['repickQueued']
  warn: (text: string) => void
}

/** `row` once it runs on what was picked. */
export function rowOn(
  row: QueuedMessagePreview,
  { model, thinkingLevel: level }: PickedModel,
  harnessId: string,
): QueuedMessagePreview {
  if (!row.follows || !model) return row
  // A command has no effort, and `lowest` is only known to the harness.
  const kept = row.effort === null || !level || level === THINKING_LOWEST
  const named = level === 'default' ? undefined : level
  const effort =
    harnessId === DEFAULT_HARNESS_ID ? named : toThinkingLevel(named)
  return { ...row, model, effort: kept ? row.effort : effort }
}

/**
 * The person picks another model, effort or speed while messages wait: those that follow
 * the conversation's run on it too (`harness::repick_queued`). One call at a time, and the
 * last pick counts. A message still on its way was sent with the pick before, so it is
 * asked for again once it is there.
 */
export function useRepickQueued(input: RepickQueuedInput) {
  const latest = useRef(input)
  latest.current = input
  const { conversationId, picks, pending } = input
  const [onItsWay, setOnItsWay] = useState<PickedModel | null>(null)
  const job = useRef<{ due: boolean; running: Promise<void> | null }>({
    due: false,
    running: null,
  })
  const run = useCallback(() => {
    const { current } = job
    current.due = true
    const work = async () => {
      while (current.due) {
        current.due = false
        const { conversationId, harnessId, picked, repickQueued } =
          latest.current
        if (!repickQueued || !picked.model) break
        const isHere = () => latest.current.conversationId === conversationId
        setOnItsWay(picked)
        try {
          await repickQueued(conversationId, picked)
          if (isHere()) {
            latest.current.setRows((rows) =>
              rows.map((row) => rowOn(row, picked, harnessId)),
            )
          }
        } catch (error) {
          if (isHere()) {
            latest.current.warn(
              `your waiting messages keep the model they show: ${errText(error)}`,
            )
          }
        }
      }
      current.running = null
      setOnItsWay(null)
    }
    current.running ??= work()
  }, [])

  const seen = useRef({ conversationId, picks })
  const arriving = useRef<ReadonlySet<string>>(new Set())
  useEffect(() => {
    const before = seen.current
    seen.current = { conversationId, picks }
    if (before.conversationId !== conversationId) {
      arriving.current = new Set()
      return
    }
    if (before.picks === picks) return
    arriving.current = latest.current.pending
    if (latest.current.rows.some((row) => row.follows)) run()
  }, [conversationId, picks, run])
  useEffect(() => {
    const { current: ids } = arriving
    if (ids.size === 0 || [...ids].some((id) => pending.has(id))) return
    arriving.current = new Set()
    run()
  }, [pending, run])

  return {
    /** Shown already, not answered yet. */
    onItsWay,
    /** What lets waiting messages go comes after this; `null`: nothing is on its way. */
    settled: useCallback(() => job.current.running, []),
  }
}
