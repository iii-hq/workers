import { useState } from 'react'
import { AcpSignInDialog } from './AcpSignInDialog'

/**
 * The sign-ins to agents that a page began. By agent, and kept after their
 * window closes: each reads on until its sign-in ends.
 */
export function useAgentSignIns(
  /** It ended, however: the agent's row needs reading again. */
  onEnded: (agent: string, done: boolean) => void,
) {
  const [signIns, setSignIns] = useState<
    Record<string, { agent: string; name: string }>
  >({})
  const [shown, setShown] = useState<string | null>(null)
  return {
    signIn: (agent: string, name: string) => {
      setSignIns((all) => ({ ...all, [agent]: { agent, name } }))
      setShown(agent)
    },
    dialogs: Object.values(signIns).map((target) => (
      <AcpSignInDialog
        key={target.agent}
        target={target}
        open={shown === target.agent}
        onOpenChange={(open) => setShown(open ? target.agent : null)}
        onEnded={(done) => onEnded(target.agent, done)}
      />
    )),
  }
}
