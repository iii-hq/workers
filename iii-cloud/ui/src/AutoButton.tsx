// "Do it for me": one button hands the agent the whole way (import, readiness, the local run, the deploy of an
// environment that is not production). It asks one thing first: how far to go. Production stays the person's.
import type { Host } from '@iii-dev/console-ui'
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle } from '@iii-dev/console-ui'
import { useState } from 'react'
import { useLaunch } from './asked'
import { handOff } from './handoff'
import { recommendedMode } from './model'
import type { AutoMode, Status } from './types'

const CHOICES: Record<AutoMode, { label: string; what: string }> = {
  test: {
    label: 'Just test the deploy',
    what: 'Your agent fills the names the app needs with generated secrets or marked placeholders, in an environment that is not production only, so you can see it deploy. Nothing real is used.',
  },
  production: {
    label: 'Get it production-ready',
    what: 'Your agent fixes what is its to fix and asks you for every real value. It never deploys production: you do, on this page.',
  },
}

export function AutoButton({
  host,
  status,
  candidate,
  size,
}: {
  host: Host
  status: Status
  /** Setup's add-project steps: the folder being added, not the project in use. */
  candidate?: boolean
  size?: 'sm'
}) {
  const [asking, setAsking] = useState(false)
  const launching = useLaunch()?.kind === 'launching'
  const best = recommendedMode(status)
  const order: AutoMode[] = best === 'test' ? ['test', 'production'] : ['production', 'test']
  const pick = (mode: AutoMode) => {
    setAsking(false)
    // The person's click is the go-ahead: the message is sent, not left in the chat to send.
    void handOff(host, status, 'auto', undefined, undefined, undefined, { auto: true, mode, candidate })
  }
  return (
    <>
      <Button
        size={size}
        variant="secondary"
        disabled={!host.chat?.compose || launching}
        onClick={() => setAsking(true)}
      >
        Do it for me
      </Button>
      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent>
          <DialogTitle>How far should your agent go?</DialogTitle>
          <DialogDescription>It takes the project to iii cloud from where it is now.</DialogDescription>
          {order.map((mode) => (
            <div key={mode} className="iii-cloud-auto-choice">
              <Button variant={mode === best ? 'primary' : 'secondary'} onClick={() => pick(mode)}>
                {CHOICES[mode].label}
                {mode === best ? ' (recommended)' : ''}
              </Button>
              <span className="iii-cloud-desc">{CHOICES[mode].what}</span>
            </div>
          ))}
          <Button variant="ghost" onClick={() => setAsking(false)}>
            Cancel
          </Button>
        </DialogContent>
      </Dialog>
    </>
  )
}
