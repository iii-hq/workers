// What the page's buttons know of the mini chat: whether it is open, and how to open it. They follow the agent's state:
// "Your agent is on it" (and "Your agent asks you") sit where a button would start the agent, and open the mini chat or
// focus it; when the agent is done the button is the next action, until its work is merged or the person closes it.
import { Button } from '@iii-dev/console-ui'
import { createContext, useContext } from 'react'
import type { FixLine } from './fixLine'
import type { FixWaits } from './fixWaits'
import { MarkIcon } from './marks'
import { heldCall } from './model'
import type { Route } from './route'
import type { Deploy, Status, WorkerError } from './types'

export type Next = { label: string; run: () => void; busy?: boolean }

export const MiniState = createContext<{
  open: boolean
  asks: boolean
  next: Next | null
  /** What waits in Needs you to go live in this environment. */
  fix: FixWaits | null
  /** The fixes that wait for the agent of this environment. */
  /** `problem`: why the line couldn't be read, unless the worker is an older one that has none. */
  line: FixLine & { read: () => Promise<void>; problem: WorkerError | null }
  show: () => void
  go: (r: Route) => void
}>({
  open: false,
  asks: false,
  next: null,
  fix: null,
  line: {
    ready: null,
    carried: [],
    front: null,
    waiting: [],
    left: [],
    tried: [],
    read: async () => undefined,
    problem: null,
  },
  show: () => undefined,
  go: () => undefined,
})

/** The page's button while an agent is at work: it follows the agent's state and opens the mini chat. */
export function OnItButton({ status, turn }: { status: Status /** This fix waits for that agent. */; turn?: string }) {
  const { open, asks, show } = useContext(MiniState)
  // The same words as the bars' phases: a stopped agent isn't "on it", and one that waits says so.
  const state = status.agent?.state
  const held = heldCall(status.agent)
  const word = turn
    ? turn
    : status.agent?.unreachable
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
      <MarkIcon mark={turn ? 'wait' : asks || held ? 'warn' : 'work'} size="sm" decorative />
      {word}
    </Button>
  )
}

/** What waits in Needs you fixes something else than `deploy` (`null`: than what is live). */
export function useOthersFix(deploy: Deploy | null | undefined): boolean {
  const { fix, line } = useContext(MiniState)
  if (!fix || deploy === undefined) return false
  if (!deploy) return !!line.ready?.deploy
  // The line says it best; until it is read, the item says it too.
  const of = line.ready ? (line.ready.deploy ?? 'live') : fix.about
  return !!of && of !== deploy.id && !deploy.fixes?.includes(of)
}

/**
 * The next action the agent's finished work leaves to the person; null while there is none. On a card of `deploy`, or of
 * what is live (`null`), the ready fix of something else is not its next action: it is said beside, with its own button.
 */
export function useNext(deploy?: Deploy | null) {
  const { next, fix } = useContext(MiniState)
  const others = useOthersFix(deploy)
  return others && next === fix?.next ? null : next
}
export const useFix = () => useContext(MiniState).fix

/** The page's button when the agent is done: what Needs you says of its fix, "Merge and deploy on the Check" or "Open the Check". */
export function NextButton({ next }: { next: Next }) {
  return (
    <Button variant="primary" disabled={next.busy} onClick={next.run}>
      {next.label}
    </Button>
  )
}
