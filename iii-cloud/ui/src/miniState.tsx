// What the page's buttons know of the mini chat: whether it is open, and how to open it. "Your agent is on it" (and
// "Your agent asks you") sit where a button would start the agent; pressing one opens the mini chat, or focuses it.
import { Button } from '@iii-dev/console-ui'
import { createContext, useContext } from 'react'
import { MarkIcon } from './marks'

export const MiniState = createContext<{ open: boolean; asks: boolean; show: () => void }>({
  open: false,
  asks: false,
  show: () => undefined,
})

/** The page's button while an agent is at work: it follows the agent's state and opens the mini chat. */
export function OnItButton() {
  const { open, asks, show } = useContext(MiniState)
  return (
    <Button variant="secondary" className="iii-cloud-onit" aria-pressed={open} onClick={show}>
      <MarkIcon mark={asks ? 'warn' : 'work'} size="sm" decorative />
      {asks ? 'Your agent asks you' : 'Your agent is on it'}
    </Button>
  )
}
