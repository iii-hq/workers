import { CornerDownRight } from 'lucide-react'
import { createContext, useContext, useEffect, useState } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import type { ChatBackend, SteeredState } from '@/lib/backend/types'

/** What the agent has read of the messages sent while it worked, by message id. */
export type SteerMarks = ReadonlyMap<string, SteeredState>

const NONE: SteerMarks = new Map()

export const SteerMarksContext = createContext<SteerMarks>(NONE)

const MARKS: Record<SteeredState, { label: string; hint: string }> = {
  joined: {
    label: 'Steer',
    hint: 'Sent into the running turn',
  },
  unread: {
    label: 'Steer · waiting to be read',
    hint: 'Waiting for the agent to read this. It reads between steps, after a running command finishes.',
  },
  read: {
    label: 'Steer',
    hint: 'Sent into the running turn. The agent has read it.',
  },
  unconfirmed: {
    label: 'Steer · may not have arrived',
    hint: 'The turn ended before the agent confirmed reading this. It may not have been delivered.',
  },
}

/**
 * The marks of a chat another harness runs. In iii's own a message is in the
 * queue until the turn reads it, so there is nothing to tell and nothing to ask.
 */
export function useSteerMarks({
  sessionId,
  enabled,
  running,
  listSteered,
  onQueuedMessage,
}: {
  sessionId: string
  enabled: boolean
  /** Read again when a turn starts or ends: an unread message then becomes an unconfirmed one. */
  running: boolean
  listSteered: ChatBackend['listSteered']
  onQueuedMessage: ChatBackend['onQueuedMessage']
}): SteerMarks {
  const [found, setFound] = useState({ sessionId, marks: NONE })
  // biome-ignore lint/correctness/useExhaustiveDependencies: `running` is the signal to read again
  useEffect(() => {
    if (!enabled || !listSteered) return
    // Only the newest read counts. One that fails leaves what is shown: the
    // next signal, or the next connection, reads again.
    let newest = 0
    const refresh = () => {
      const mine = ++newest
      listSteered(sessionId).then(
        (rows) => {
          if (mine !== newest) return
          const marks = new Map(rows.map((row) => [row.id, row.state]))
          setFound((was) =>
            was.sessionId === sessionId && same(was.marks, marks)
              ? was
              : { sessionId, marks },
          )
        },
        () => {},
      )
    }
    refresh()
    const off = onQueuedMessage?.(sessionId, refresh)
    return () => {
      newest += 1
      off?.()
    }
  }, [sessionId, enabled, running, listSteered, onQueuedMessage])
  return enabled && found.sessionId === sessionId ? found.marks : NONE
}

function same(a: SteerMarks, b: SteerMarks): boolean {
  return a.size === b.size && [...a].every(([id, state]) => b.get(id) === state)
}

/** Under a message that was sent while the agent worked: whether the agent has read it. */
export function SteerMark({ messageId }: { messageId: string }) {
  const state = useContext(SteerMarksContext).get(messageId)
  if (!state) return null
  const { label, hint } = MARKS[state]
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <span
            data-steer-mark={state}
            className="inline-flex items-center gap-1 pe-1 font-sans text-xs text-ink-faint"
          >
            <CornerDownRight aria-hidden className="size-3 shrink-0" />
            {label}
          </span>
        }
      />
      <TooltipContent side="top">{hint}</TooltipContent>
    </Tooltip>
  )
}
