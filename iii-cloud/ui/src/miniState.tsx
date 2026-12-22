// What the page's buttons know of the mini chat: whether it is open, and how to open it. They follow the agent's state:
// "Your agent is on it" (and "Your agent asks you") sit where a button would start the agent, and open the mini chat or
// focus it; when the agent is done the button is the next action, until its work is merged or the person closes it.
import { Button } from '@iii-dev/console-ui'
import { createContext, useContext } from 'react'
import type { FixWaits } from './fixWaits'
import { MarkIcon } from './marks'
import { heldCall } from './model'
import type { Status } from './types'

export type Next = { label: string; run: () => void; busy?: boolean }

export const MiniState = createContext<{
  open: boolean
  asks: boolean
  next: Next | null
  /** What waits in Needs you to go live in this environment. */
  fix: FixWaits | null
  show: () => void
}>({
  open: false,
  asks: false,
  next: null,
  fix: null,
  show: () => undefined,
})

/** The page's button while an agent is at work: it follows the agent's state and opens the mini chat. */
export function OnItButton({ status }: { status: Status }) {
  const { open, asks, show } = useContext(MiniState)
  // The same words as the bars' phases: a stopped agent isn't "on it", and one that waits says so.
  const state = status.agent?.state
  const held = heldCall(status.agent)
  const word = status.agent?.unreachable
    ? "Can't reach your agent"
    : held
      ? "Review your agent's request"
      : asks
        ? 'Your agent asks you'
        : state === 'stalled'
          ? 'Your agent stopped'
          : state === 'waiting'
            ? 'Your agent waits'
            : status.agent?.intent === 'investigate' && !status.agent.studying
              ? 'Investigating'
              : status.agent?.intent === 'ask'
                ? 'Questions only'
                : 'Your agent is on it'
  return (
    <Button variant="secondary" className="iii-cloud-onit" aria-pressed={open} onClick={show}>
      <MarkIcon mark={asks || held ? 'warn' : 'work'} size="sm" decorative />
      {word}
    </Button>
  )
}

/** The next action the agent's finished work leaves to the person; null while there is none. */
export const useNext = () => useContext(MiniState).next
export const useFix = () => useContext(MiniState).fix

/** The page's button when the agent is done: what Needs you says of its fix, "Merge and deploy on the Check" or "Open the Check". */
export function NextButton({ next }: { next: Next }) {
  return (
    <Button variant="primary" disabled={next.busy} onClick={next.run}>
      {next.label}
    </Button>
  )
}
