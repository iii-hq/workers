import { Button, type Host } from '@iii-dev/console-ui'
import { Bot, Hand } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import {
  type BrowserHandoff,
  type BrowserHolder,
  type BrowserSessionInfo,
  changeBrowserHolder,
  VIEWER,
} from '../lib/browser'
import { cn } from '../lib/cn'
import { HandoffBar } from './HandoffBar'

function whoHasPage(holder: BrowserHolder | null | undefined) {
  if (holder?.kind === 'agent') {
    const name = holder.conversation?.name?.trim()
    return name ? `An agent is using this page in “${name}”` : 'An agent is using this page'
  }
  if (holder?.kind === 'unknown') return "This console can't tell who has the page. It may need an update"
  if (holder?.kind !== 'person') return ''
  const who = holder.viewer_id === VIEWER ? 'You have the page' : 'Someone on another screen has the page'
  return `${who}. Agents can still look`
}

interface Reply {
  session: BrowserSessionInfo
  holder: BrowserHolder | null
}

export function ControlBar({
  host,
  session,
  handoffs,
  refresh,
}: {
  host: Host
  session: BrowserSessionInfo
  handoffs: readonly BrowserHandoff[]
  refresh: () => void
}) {
  const [reply, setReply] = useState<Reply | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  // Use the answer immediately, but never over a newer list from a lifecycle event.
  const holder = reply?.session === session ? reply.holder : session.holder
  const person = holder?.kind === 'person'
  const agent = holder?.kind === 'agent'
  const label = whoHasPage(holder)
  const [wasHeld, setWasHeld] = useState(false)

  useEffect(() => {
    if (label) setWasHeld(true)
  }, [label])
  useEffect(() => {
    if (!error) return
    const timer = window.setTimeout(() => setError(''), 5_000)
    return () => window.clearTimeout(timer)
  }, [error])

  async function change() {
    setBusy(true)
    setError('')
    const failed = person ? "Couldn't give the page back" : "Couldn't take over"
    try {
      const answer = await changeBrowserHolder(host.iii, session.session_id, person ? 'give_back' : 'take')
      if (answer.holder !== undefined) setReply({ session, holder: answer.holder })
      if (!answer.ok) setError(answer.detail?.trim() || failed)
    } catch {
      setError(failed)
    } finally {
      setBusy(false)
      refresh()
    }
  }

  const Icon = person ? Hand : Bot
  const message = [label, error].filter(Boolean).join('. ')
  const released = wasHeld && !holder ? 'The page is free again' : ''
  return (
    <>
      <span className="br-ui-visually-hidden" role="status" aria-atomic="true">
        {handoffs.length ? '' : message || released}
      </span>
      <HandoffBar host={host} sessionId={session.session_id} handoffs={handoffs} heldBy={person ? label : undefined}>
        {message ? (
          <div className={cn('br-ui-control', person && 'is-held')}>
            {person || agent ? <Icon size={16} aria-hidden /> : null}
            <span aria-hidden>{message}</span>
            {person || (agent && !session.read_only) ? (
              <Button
                variant="secondary"
                size="sm"
                aria-label={person ? 'Give it back to agents' : 'Take over the page from agents'}
                disabled={busy}
                onClick={change}
              >
                {person ? 'Give it back' : 'Take over'}
              </Button>
            ) : null}
          </div>
        ) : null}
      </HandoffBar>
    </>
  )
}
