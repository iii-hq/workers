// "Do it for me": one button hands the agent the whole way (import, readiness, the local run, the deploy of an
// environment that is not production). It asks one thing first: how far to go. Production stays the person's.
import type { Host } from '@iii-dev/console-ui'
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle } from '@iii-dev/console-ui'
import { Bot } from 'lucide-react'
import { useState } from 'react'
import { OnItButton } from './AgentFloat'
import { isLaunching, setLaunch, useLaunch } from './asked'
import { retryPayload } from './CheckStage'
import { handOff } from './handoff'
import { hubOf, useActions } from './hub'
import { agentOn, recommendedMode } from './model'
import type { AutoMode, Check, Status } from './types'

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

export function AutoButton({ host, status }: { host: Host; status: Status }) {
  return agentOn(status) ? <OnItButton /> : <AskAuto host={host} status={status} />
}

function AskAuto({ host, status }: { host: Host; status: Status }) {
  const [asking, setAsking] = useState(false)
  const actions = useActions(host)
  const launching = useLaunch()?.kind === 'launching'
  const best = recommendedMode(status)
  const order: AutoMode[] = best === 'test' ? ['test', 'production'] : ['production', 'test']
  const pick = async (mode: AutoMode) => {
    // A second click while the first is going would hand off twice.
    if (isLaunching()) return
    setAsking(false)
    let from = status
    // The whole way starts from a check of the environment (the worker refuses it without one). A new environment has
    // none yet (canvas Ov18): read iii cloud's plan for it here, the run is the agent's first step. Through the hub, as
    // Check now: the compose file the person picked, the wait a check gets, and its refusal kept for the page.
    const envId = status.project?.environment?.id ?? ''
    if (status.check?.environment_id !== envId) {
      setLaunch({ kind: 'launching' })
      const check = await actions.call<Check>('check', 'iii-cloud::check', {
        ...retryPayload(host, status),
        run: false,
      })
      const refused = check ? null : hubOf(host).checkError(envId)
      // The hand-off below sets its own launch, and refuses while one is going.
      setLaunch(refused ? { kind: 'refused', error: refused } : null)
      if (!check) return
      from = { ...status, check }
    }
    // The click path: the chat opens in front with the message ready, so the person picks the model and sends it.
    void handOff(host, from, 'auto', undefined, undefined, undefined, { mode })
  }
  return (
    <>
      <Button variant="secondary" disabled={!host.chat?.compose || launching} onClick={() => setAsking(true)}>
        <Bot aria-hidden />
        Do it for me
      </Button>
      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent>
          <DialogTitle>How far should your agent go?</DialogTitle>
          <DialogDescription>It takes this environment from its latest check to a deploy.</DialogDescription>
          {order.map((mode) => (
            <div key={mode} className="iii-cloud-auto-choice">
              <Button
                variant={mode === best ? 'primary' : 'secondary'}
                aria-describedby={`iii-cloud-auto-${mode}`}
                onClick={() => pick(mode)}
              >
                {CHOICES[mode].label}
                {mode === best ? ' (recommended)' : ''}
              </Button>
              <span id={`iii-cloud-auto-${mode}`} className="iii-cloud-desc">
                {CHOICES[mode].what}
              </span>
            </div>
          ))}
          <p className="iii-cloud-desc">The chat opens with the message ready: pick its model, then send it.</p>
          <Button variant="ghost" onClick={() => setAsking(false)}>
            Cancel
          </Button>
        </DialogContent>
      </Dialog>
    </>
  )
}
