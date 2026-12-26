// "Do it for me": one button hands the agent the whole way (import, readiness, the local run, the deploy of an
// environment that is not production). It asks one thing first: how far to go. Production stays the person's.
import type { Host } from '@iii-dev/console-ui'
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle } from '@iii-dev/console-ui'
import { Bot } from '@iii-workers/icons'
import { useState } from 'react'
import { isLaunching, setLaunch, useLaunch } from './asked'
import { retryPayload } from './CheckStage'
import { handOff, openUnsent, publish } from './handoff'
import { hubOf, useActions } from './hub'
import { NextButton, OnItButton, useNext } from './miniState'
import { agentOn, recommendedMode, unsent } from './model'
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

/**
 * The status with a check of the selected environment, for a hand-off that starts from one (the worker refuses it
 * without). A new environment has none yet (canvas Ov18): read iii cloud's plan for it here, the run is the agent's
 * first step. Through the hub, as Check now: the compose file the person picked, the wait a check gets, and its
 * refusal kept for the page. Null when the read was refused (the page says why).
 */
export async function withCheck(
  host: Host,
  status: Status,
  actions: ReturnType<typeof useActions>,
): Promise<Status | null> {
  const envId = status.project?.environment?.id ?? ''
  if (status.check?.environment_id === envId) return status
  setLaunch({ kind: 'launching' })
  const check = await actions.call<Check>('check', 'iii-cloud::check', { ...retryPayload(host, status), run: false })
  const refused = check ? null : hubOf(host).checkError(envId)
  // The hand-off sets its own launch, and refuses while one is going.
  setLaunch(refused ? { kind: 'refused', error: refused } : null)
  return check ? { ...status, check } : null
}

/** `onCheck`: on the Check its own head is the next action, so a done agent leaves no button here. */
export function AutoButton({ host, status, onCheck }: { host: Host; status: Status; onCheck?: boolean }) {
  const next = useNext()
  // Its message was left in the chat and not sent: nobody is on it yet.
  if (unsent(status.agent))
    return (
      <Button variant="secondary" onClick={() => void openUnsent(host, status)}>
        Open chat
      </Button>
    )
  if (agentOn(status)) return <OnItButton status={status} />
  if (next) return onCheck ? null : <NextButton next={next} />
  return <AskAuto host={host} status={status} />
}

export const PUBLISH = 'Publish with your agent'

/**
 * The commits of the person's folder to production, in one press: the request iii cloud makes for them. The agent
 * brings them into its copy, checks them and opens the pull request; it waits in Needs you with Deploy.
 */
export function PublishButton({ host, status, size }: { host: Host; status: Status; size?: 'sm' }) {
  const launching = useLaunch()?.kind === 'launching'
  const env = status.project?.environment
  // No agent here: the way that is always there.
  if (!host.chat?.compose)
    return (
      <p className="iii-cloud-desc">{`Push them and open a pull request into ${env?.branch ?? 'its branch'}: ${env?.name ?? 'it'} deploys when it is merged.`}</p>
    )
  return (
    <Button size={size} disabled={launching} onClick={() => void publish(host, status)}>
      <Bot aria-hidden />
      {PUBLISH}
    </Button>
  )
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
    const from = await withCheck(host, status, actions)
    if (!from) return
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
