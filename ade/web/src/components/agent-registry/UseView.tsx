import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import * as W from '@/lib/agent-registry-words'
import {
  type InstalledAgent,
  type InstalledVersion,
  takeVersion,
} from '@/lib/backend/acp-registry'
import { type AcpAgentRow, probeAcpAgent } from '@/lib/backend/acp-sign-in'
import { errText } from '@/lib/errors'
import { Actions, Scrolled, Waiting } from './parts'

/**
 * A version that is installed, and that no chat uses before the person said
 * so here. Then its state: ready, or signed out with the way to sign in.
 */
export function UseView({
  agent,
  version,
  onTake,
  onUsed,
  onSignIn,
  onClose,
}: {
  agent: InstalledAgent
  version: InstalledVersion
  /** The yes is on its way: the window stays with this version. */
  onTake: () => void
  /** Chats use it now: what lists it has to be read again. */
  onUsed: () => Promise<void>
  onSignIn: (row: AcpAgentRow) => void
  onClose: () => void
}) {
  const [state, setState] = useState<
    'waits' | 'takes' | { used: AcpAgentRow | null }
  >('waits')
  const [error, setError] = useState<string | null>(null)
  // As it was when this opened: afterwards the version before is another one.
  const [now] = useState(agent.now?.version ?? null)
  const [changed] = useState(agent.changed)
  const { name } = version

  const take = async () => {
    setState('takes')
    onTake()
    setError(null)
    try {
      await takeVersion(agent.id, version.fingerprint)
    } catch (failure) {
      setError(errText(failure))
      setState('waits')
      return
    }
    // It is in use, whatever the reads after it say.
    const row = await probeAcpAgent(agent.agent).catch(() => null)
    await onUsed().catch(() => {})
    setState({ used: row })
  }

  if (typeof state === 'object') {
    const { used } = state
    const row = used?.canSignIn ? used : null
    return (
      <>
        <Scrolled label={name}>
          <p role="status" className="text-sm text-ink">
            {row
              ? W.signIn(name)
              : used?.state === 'ready'
                ? W.inChats(name)
                : W.NOT_READY}
          </p>
          {!row && used?.state !== 'ready' && used?.detail ? (
            <p className="mt-1 text-pretty text-sm text-ink-faint">
              {used.detail}
            </p>
          ) : null}
        </Scrolled>
        <Actions>
          <Button
            type="button"
            variant={row ? 'outline' : 'default'}
            onClick={onClose}
          >
            {row ? 'Later' : 'Done'}
          </Button>
          {row ? (
            <Button type="button" onClick={() => onSignIn(row)}>
              Sign in
            </Button>
          ) : null}
        </Actions>
      </>
    )
  }
  const takes = state === 'takes'
  return (
    <>
      <Scrolled label={name}>
        {takes ? (
          <Waiting>{`Asking ${name} for its models…`}</Waiting>
        ) : (
          <p className="text-pretty text-sm text-ink">
            {now
              ? W.nextWaits(version.version, now, changed)
              : W.firstWaits(name)}
          </p>
        )}
        <p className="mt-2 text-sm text-ink-faint [overflow-wrap:anywhere]">
          {version.signed ? `Signed by ${version.signed}. ` : ''}
          From {version.address}
        </p>
        {error ? (
          <p role="alert" className="mt-2 text-sm text-alert">
            {error}
          </p>
        ) : null}
      </Scrolled>
      <Actions>
        <Button type="button" variant="outline" onClick={onClose}>
          {takes ? 'Close' : 'Not now'}
        </Button>
        <Button
          type="button"
          disabled={takes}
          data-agent-confirm={W.letsChatsUse(
            name,
            version.version,
            version.address,
          )}
          onClick={() => void take()}
        >
          {W.takeLabel(version.version, now)}
        </Button>
      </Actions>
    </>
  )
}
