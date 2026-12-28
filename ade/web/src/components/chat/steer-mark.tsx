import { CornerDownRight } from '@iii-workers/icons'
import { createContext, useCallback, useContext, useState } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import type { SteeredMessage, SteeredState } from '@/lib/backend/types'

/** What the agent has read of the messages sent while it worked, by message id. */
export type SteerMarks = ReadonlyMap<string, SteeredState>

const NONE: SteerMarks = new Map()

export const SteerMarksContext = createContext<SteerMarks>(NONE)

const MARKS: Record<SteeredState, { label: string; hint: string }> = {
  joined: {
    label: 'Steer',
    hint: 'Sent into the running turn',
  },
  waiting: {
    label: 'Steer · waiting to be read',
    hint: 'Waiting for the agent to read this. It reads between steps, after a running command finishes.',
  },
  read: {
    label: 'Steer',
    hint: 'Sent into the running turn. The agent has read it.',
  },
  unconfirmed: {
    label: 'Steer · may not have arrived',
    hint: 'The agent did not confirm reading this. It may not have been delivered.',
  },
}

/**
 * The marks of a chat, and what takes in a new reading of them. They come with
 * the queue (`listQueued`): the harness answers and rings for both at once.
 */
export function useSteerMarks(sessionId: string): readonly [
  SteerMarks,
  (steered: readonly SteeredMessage[]) => void,
  /** Nobody can tell any more: what waited is not known, what was read stays. */
  () => void,
] {
  const [found, setFound] = useState({ sessionId, marks: NONE })
  const onRead = useCallback(
    (steered: readonly SteeredMessage[]) => {
      const marks = new Map(steered.map((row) => [row.id, row.state]))
      setFound((was) =>
        was.sessionId === sessionId && same(was.marks, marks)
          ? was
          : { sessionId, marks },
      )
    },
    [sessionId],
  )
  const onLost = useCallback(
    () =>
      setFound((was) => {
        const known = [...was.marks].filter(([, state]) => state !== 'waiting')
        return known.length === was.marks.size
          ? was
          : { ...was, marks: new Map(known) }
      }),
    [],
  )
  return [found.sessionId === sessionId ? found.marks : NONE, onRead, onLost]
}

function same(a: SteerMarks, b: SteerMarks): boolean {
  return a.size === b.size && [...a].every(([id, state]) => b.get(id) === state)
}

/** Under a message that was sent while the agent worked: whether the agent has read it. */
export function SteerMark({ messageId }: { messageId: string }) {
  const state = useContext(SteerMarksContext).get(messageId)
  // Scrolling back mounts old marks again: only a change is news.
  // One that waits is a live region already when its change comes.
  const [first, setFirst] = useState(state)
  if (!first && state) setFirst(state)
  if (!state) return null
  const { label, hint } = MARKS[state]
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <span
            data-steer-mark={state}
            // Said when it changes, the reason with it: a pointer alone reaches
            // the tooltip.
            role={state === 'waiting' || state !== first ? 'status' : undefined}
            className="inline-flex items-center gap-1 pe-1 font-sans text-xs text-ink-faint"
          >
            <CornerDownRight aria-hidden className="size-4 shrink-0" />
            {label}
            <span className="sr-only">. {hint}</span>
          </span>
        }
      />
      <TooltipContent side="top">{hint}</TooltipContent>
    </Tooltip>
  )
}
