// On the card of a check in the chat: the person lets the agent of this same chat deploy to an environment that is not
// production, and ends that here too. The worker decides everything (`iii-cloud::handoff` with `session_id`): it takes
// this only from a screen, and an agent can't call it.
import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useState } from 'react'
import { StopButton } from './AgentRow'
import { hubOf, useStatusSnapshot } from './hub'
import { agentOn, workerError } from './model'
import { Dot } from './parts'
import type { Check } from './types'

export function ChatMayDeploy({ host, check, sessionId }: { host: Host; check: Check; sessionId?: string }) {
  const status = useStatusSnapshot(host)
  const [busy, setBusy] = useState(false)
  const [refusal, setRefusal] = useState<string | null>(null)
  const env = status?.project?.environment
  // Only the card of the newest check: an older one is of a commit nobody means any more.
  if (!sessionId || !status || !env || env.production || status.check?.id !== check.id) return null

  const agent = agentOn(status) && status.agent ? status.agent : null
  const mine = agent?.session_id === sessionId && agent.kind === 'auto' ? agent : null
  if (!mine && !check.ready) return null

  const allow = async () => {
    setBusy(true)
    setRefusal(null)
    try {
      await host.iii.call('iii-cloud::handoff', {
        kind: 'auto',
        // Never placeholders: what is missing is the person's to give.
        mode: 'production',
        check_id: check.id,
        environment_id: env.id,
        session_id: sessionId,
      })
      hubOf(host).markStopped(env.id, false)
      await hubOf(host).refresh(false)
    } catch (e) {
      setRefusal(workerError(e, errorCode(e), errorMessage(e)).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="iii-cloud-fc-may">
      {mine ? (
        <>
          <span className="iii-cloud-fc-line iii-cloud-grow">
            <Dot tone="ok" />
            <span>{`This chat may deploy to ${env.name} until this work is done`}</span>
          </span>
          <StopButton host={host} agent={mine} label="Stop" variant="ghost" />
        </>
      ) : agent && agent.session_id !== sessionId ? (
        <span className="iii-cloud-desc">
          {`An agent in another chat is at work on ${env.name}. When it is done, this chat can deploy too.`}
        </span>
      ) : (
        <>
          <span className="iii-cloud-desc iii-cloud-grow">
            {`The agent checks the commit again and deploys it to ${env.name} by itself. Production stays yours.`}
          </span>
          <Button size="sm" variant="secondary" disabled={busy} onClick={() => void allow()}>
            {`Let this chat deploy to ${env.name}`}
          </Button>
        </>
      )}
      {refusal ? (
        <p className="iii-cloud-fc-refusal" role="alert">
          {refusal}
        </p>
      ) : null}
    </div>
  )
}
