// The mark is T3 Code's: Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.

import { Redo2 } from '@iii-workers/icons'
import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useState,
} from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import type { SteeredMessage, SteeredState } from '@/lib/backend/types'
import { cn } from '@/lib/utils'
import type { Message } from '@/types/chat'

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

/** One mark says it for messages that follow each other and say the same. */
export function useOncePerRun(
  messages: readonly Pick<Message, 'id' | 'role'>[],
  marks: SteerMarks,
): SteerMarks {
  // An answer that streams in changes the messages, never their order.
  const order =
    marks.size < 2
      ? ''
      : messages.map(({ id, role }) => (role === 'user' ? id : '')).join('\n')
  return useMemo(() => {
    if (!order) return marks
    let before: SteeredState | undefined
    const shown = order.split('\n').flatMap((id) => {
      const state = marks.get(id)
      const again = state !== undefined && state === before
      before = state
      return state && !again ? [[id, state] as const] : []
    })
    return new Map(shown)
  }, [order, marks])
}

/** Above a message that was sent while the agent worked: whether the agent has read it. */
export function SteerMark({
  messageId,
  side,
}: {
  messageId: string
  side?: 'start' | 'end'
}) {
  const state = useContext(SteerMarksContext).get(messageId)
  // Scrolling back mounts old marks again: only a change is news.
  // One that waits is a live region already when its change comes.
  const [first, setFirst] = useState(state)
  if (!first && state) setFirst(state)
  if (!state) return null
  return (
    // Said when it changes, the reason with it: a pointer alone reaches the tooltip.
    <SteerLabel
      state={state}
      news={state === 'waiting' || state !== first}
      side={side}
    />
  )
}

export function SteerLabel({
  state,
  news = false,
  side = 'end',
}: {
  state: SteeredState
  news?: boolean
  /** Where what it stands above begins or ends: a person's words are on the right. */
  side?: 'start' | 'end'
}) {
  const { label, hint } = MARKS[state]
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <span
            data-steer-mark={state}
            role={news ? 'status' : undefined}
            className={cn(
              'flex items-center gap-1 font-sans text-xs text-ink-faint leading-none',
              side === 'end' ? 'me-1 justify-end' : 'ms-1',
            )}
          >
            <Redo2 aria-hidden className="size-4 shrink-0" />
            {label}
            <span className="sr-only">. {hint}</span>
          </span>
        }
      />
      <TooltipContent side="top">{hint}</TooltipContent>
    </Tooltip>
  )
}
