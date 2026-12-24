import type { Host } from '@iii-dev/console-ui'
import { Button, ConfirmDialog } from '@iii-dev/console-ui'
import { type ReactNode, useState } from 'react'
import { clearRefusal, useLaunch } from './asked'
import { canOpenChat, chatOf, handOff, handoffTarget, openChatFor, reopenDraft } from './handoff'
import { hubOf, useActions } from './hub'
import { MarkIcon } from './marks'
import { ACTIVE_AGENT, chatDidntStart, envName, unsent } from './model'
import { Dot, ErrorPanel, Notice } from './parts'
import type { AgentRun, Status } from './types'

export type BarMark = 'alert' | 'warn' | 'live' | 'ok' | 'ring' | 'dashed'

/** The mark of a bar or a row: a status dot, or a step's mark (a turning ring: starting or on it now; dashed: next). */
export function StateMark({ mark }: { mark: BarMark }) {
  return mark === 'ring' || mark === 'dashed' ? (
    <MarkIcon mark={mark === 'ring' ? 'work' : 'wait'} size="sm" decorative />
  ) : (
    <Dot tone={mark} />
  )
}

/** Your agent's bar, under a screen's title: its state, what it says or asks, and its actions together on the right. */
export function AgentBar({
  mark,
  title,
  sub,
  acts,
}: {
  mark: BarMark
  title: string
  sub?: ReactNode
  acts?: ReactNode
}) {
  return (
    <section className="iii-cloud-cs-agent" aria-label="Your agent">
      <StateMark mark={mark} />
      <span className="iii-cloud-cs-agenttext">
        <span className="iii-cloud-cs-agenttitle">{title}</span>
        {sub ? <span className="iii-cloud-cs-detail iii-cloud-clamp4">{sub}</span> : null}
      </span>
      <span className="iii-cloud-cs-agentacts">{acts}</span>
    </section>
  )
}

/** Stop, which asks first: the agent's commits so far stay where they are. */
function StopButton({
  host,
  agent,
  branch,
  label,
  variant,
}: {
  host: Host
  agent: AgentRun
  branch?: string | null
  label: string
  variant: 'ghost' | 'secondary'
}) {
  const { busy, error, call } = useActions(host)
  const [confirm, setConfirm] = useState(false)
  return (
    <>
      <Button variant={variant} disabled={busy === 'stop'} onClick={() => setConfirm(true)}>
        {label}
      </Button>
      {error ? <ErrorPanel error={error} /> : null}
      <ConfirmDialog
        open={confirm}
        onOpenChange={setConfirm}
        title="Stop your agent?"
        description={
          branch ? `Its commits so far stay on ${branch}.` : 'Its commits so far stay in its copy of your code.'
        }
        confirmLabel="Stop the agent"
        cancelLabel="Cancel"
        tone="danger"
        onConfirm={async () => {
          const stopped = await call('stop', 'iii-cloud::handoff::stop', { id: agent.handoff_id })
          // The person stopped it: the screen does not start another by itself when the check ends.
          if (stopped !== null) hubOf(host).markStopped(hubOf(host).get().status?.project?.environment?.id ?? '', true)
          setConfirm(false)
        }}
      />
    </>
  )
}

/** The agent's two actions, together: its chat (`chat` is the button's words; false: none) and a visible "Stop". */
export function AgentControls({
  host,
  agent,
  branch,
  chat = 'Open chat',
}: {
  host: Host
  agent: AgentRun
  branch?: string | null
  /** The chat button's label; false when the screen already has a button for it. */
  chat?: string | false
}) {
  const id = chat ? chatOf(agent) : null
  const launching = useLaunch()?.kind === 'launching'
  // A draft this tab lost has no chat to open: the same button hands off again, into a new draft.
  const lost = !!chat && !id && unsent(agent)
  const status = lost ? hubOf(host).get().status : null
  const open =
    id && canOpenChat(host)
      ? () => openChatFor(host, id)
      : status && host.chat?.compose && !launching
        ? () => void reopenDraft(host, status)
        : null
  return (
    <span className="iii-cloud-agent-acts">
      {open ? (
        <Button variant="secondary" onClick={open}>
          {chat}
        </Button>
      ) : null}
      {ACTIVE_AGENT.includes(agent.state) ? (
        <StopButton host={host} agent={agent} branch={branch} label="Stop" variant="secondary" />
      ) : null}
    </span>
  )
}

/** How the last hand-off reached a chat: delivered to the agent's chat, or an error that is never silent. */
export function LaunchNote({ host, check }: { host: Host; check?: string | null }) {
  const raw = useLaunch()
  // What it says is about the check it was pressed for: a newer check (or another environment's) shows nothing.
  const launch =
    raw &&
    (raw.kind === 'sent' || raw.kind === 'told' || raw.kind === 'asks' || raw.kind === 'waiting') &&
    raw.check !== (check ?? undefined)
      ? null
      : raw
  // "Sent" and "waiting" are the agent window's to say (and the screen reader's announcement): no note of their own.
  // Only what leaves the person with something to do is a notice.
  if (launch?.kind === 'asks') {
    return (
      <div className="iii-cloud-body">
        <Notice
          variant="info"
          headline="Your agent has a question"
          detail="Answer it in the chat first, then press this again."
        />
      </div>
    )
  }
  if (launch?.kind === 'told') {
    return (
      <div className="iii-cloud-body">
        <Notice
          variant="info"
          headline="Tell it in the chat"
          detail="Your agent's chat is open, but nothing could be put into it."
        />
      </div>
    )
  }
  if (launch?.kind === 'unsent') {
    return (
      <div className="iii-cloud-body">
        <Notice
          variant="info"
          headline="Send the message to your agent"
          detail="It waits in the chat. Your agent starts once you send it."
        />
      </div>
    )
  }
  if (launch?.kind === 'refused') {
    return (
      <div className="iii-cloud-body">
        <ErrorPanel
          error={launch.error}
          action={
            <Button size="sm" variant="ghost" onClick={clearRefusal}>
              Dismiss
            </Button>
          }
        />
      </div>
    )
  }
  if (launch?.kind === 'model') {
    const open = host.chat?.openDraft
    const setup = host.palette?.open
    return (
      <div className="iii-cloud-body">
        <Notice
          variant="info"
          headline="Set up a model for your agent"
          detail="The Harness has no model to start this agent with. Set up a model, then ask again. The check and deploy remain available without one. Nothing was sent."
          action={
            <span className="iii-cloud-cs-acts-row">
              {setup ? (
                <Button size="sm" variant="secondary" onClick={() => setup({ query: 'Set up models and keys' })}>
                  Set up models
                </Button>
              ) : open ? (
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => void open({ text: '', title: 'Your agent' }, { show: true })}
                >
                  Pick a model in a chat
                </Button>
              ) : null}
              <Button size="sm" variant="secondary" onClick={launch.retry}>
                Ask again
              </Button>
            </span>
          }
        />
      </div>
    )
  }
  if (launch?.kind === 'error') {
    return (
      <div className="iii-cloud-body">
        <Notice
          variant="alert"
          headline="Couldn't open a chat for your agent"
          detail="Open a chat yourself, or try again."
          action={
            <Button size="sm" variant="secondary" onClick={launch.retry}>
              Try again
            </Button>
          }
        />
      </div>
    )
  }
  return null
}

/**
 * A hand-off whose chat never started, for every kind of hand-off (a deploy fix, an import, the check's): the agent got
 * no message, so one notice says it and hands the same thing off again. A ready check needs none.
 */
export function ChatDidntStart({ host, status }: { host: Host; status: Status }) {
  const launching = useLaunch()?.kind === 'launching'
  if (!chatDidntStart(status)) return null
  const { kind, deploy, more } = handoffTarget(status)
  if (kind === 'ready' && status.check?.ready) return null
  return (
    <div className="iii-cloud-body">
      <Notice
        variant="warn"
        headline="The chat didn't start"
        detail={`Your agent${envName(status) ? ` for ${envName(status)}` : ''} never got the message. Hand it off again.`}
        action={
          <Button
            variant="secondary"
            disabled={!host.chat?.compose || launching}
            onClick={() =>
              void handOff(
                host,
                status,
                kind,
                deploy,
                undefined,
                undefined,
                // The whole way goes again as the person chose it.
                more,
              )
            }
          >
            Hand off again
          </Button>
        }
      />
    </div>
  )
}
