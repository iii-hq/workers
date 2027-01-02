// The chat card of `iii-cloud::propose` (canvas Chat1): what the agent prepared, drawn from its answer alone. The card
// writes nothing: its main button opens the iii cloud page with the dialog (rollback, retry) or the screen (cancel)
// that the person confirms on, and that reads the deployment again.
import type { Host } from '@iii-dev/console-ui'
import { Button, Card } from '@iii-dev/console-ui'
import { ArrowRight, Cloud, RotateCcw, RotateCw, X } from '@iii-workers/icons'
import { Dot, Notice } from './cardParts'
import { PAGE_ID, sha7, when, workerError } from './model'
import type { Route } from './route'
import type { Proposal } from './types'

export const PROPOSE_ID = 'iii-cloud::propose'

const VERB = { rollback: 'roll back', cancel: 'cancel', retry: 'retry' } as const
const ICON = { rollback: RotateCcw, cancel: X, retry: RotateCw } as const

const list = (items: string[]) => items.join(', ')

/** The words of an error output (`{error: {code, message}}`, an envelope's text, or the text itself), else null. */
export function proposeError(output: unknown): string | null {
  const take = (v: unknown): string | null => {
    if (typeof v === 'string') return v.trim() || null
    if (!v || typeof v !== 'object') return null
    const o = v as Record<string, unknown>
    if (o.error) return take(o.error) ?? 'The proposal failed.'
    if (typeof o.message === 'string') return o.message
    if (o.isError && Array.isArray(o.content)) {
      const t = (o.content as { text?: unknown }[]).map((c) => (typeof c.text === 'string' ? c.text : '')).join(' ')
      return t.trim() || 'The proposal failed.'
    }
    return null
  }
  const m = take(output)
  // The worker's " (HTTP n)" and " Fix: ..." are for the agent, not the card.
  return m ? workerError(null, undefined, m.replace(/^[A-Z][A-Z0-9_]{3,}:\s*/, '')).message : null
}

/** Where the button takes the person: the dialog's page, naming the deployment. */
export function proposeRoute(p: Proposal): Route {
  const env = p.environment_id
  return p.action === 'cancel'
    ? { at: 'deploy', env, deploy: p.deployment.id, cancel: true }
    : { at: 'env', env, propose: { action: p.action, deploy: p.deployment.id } }
}

const STATE = {
  queued: 'waiting to start',
  in_progress: 'running',
  needs_action: 'held until you approve it',
  failed: 'failed',
  canceled: 'canceled',
} as const

export function ProposeCard({ host, p }: { host: Host; p: Proposal }) {
  const { action, environment: env, deployment: d, serving: s, preview } = p
  const Icon = ICON[action]
  const keeps = s ? `${env} keeps serving #${s.number}` : `Nothing is live on ${env}`
  const sentence = {
    rollback: `#${d.number} comes back as a new deployment. ${keeps}${s ? ' until it is live.' : ', so nothing changes for your users.'}`,
    cancel: `iii cloud stops #${d.number} where it is. ${keeps}${s ? '' : ', so nothing changes for your users'}. Nothing is deleted.`,
    retry: `iii cloud deploys #${d.number}'s commit again as a new deployment. ${keeps}${s ? ' until it is live.' : ', so nothing changes for your users.'}`,
  }[action]
  const right = {
    rollback: {
      label: 'Comes back',
      tone: 'ok' as const,
      state: `went live ${d.finished_at ? when(d.finished_at) : 'before'}`,
    },
    cancel: { label: 'Stops', tone: 'warn' as const, state: STATE[d.status as keyof typeof STATE] ?? d.status },
    retry: {
      label: 'Runs again',
      tone: 'alert' as const,
      state: `${STATE[d.status as keyof typeof STATE] ?? d.status}, builds from the start`,
    },
  }[action]
  const open = (route: Route) => host.panels?.open({ pageId: PAGE_ID, context: route })

  return (
    <Card
      className="iii-cloud-pc"
      aria-label={`${action === 'rollback' ? 'A rollback' : `A ${VERB[action]}`}, ready for you`}
    >
      <div className="iii-cloud-pc-head">
        <Cloud size={16} aria-hidden />
        <span className="iii-cloud-desc">{`iii cloud · ${p.project} · ${env}`}</span>
        <span className="iii-cloud-grow" />
        <span className="iii-cloud-mono iii-cloud-desc">{PROPOSE_ID}</span>
      </div>
      <div className="iii-cloud-pc-body">
        <h3 className="iii-cloud-pc-title">
          {
            {
              rollback: `Roll back ${env} to #${d.number}`,
              cancel: `Cancel #${d.number}`,
              retry: `Retry #${d.number}`,
            }[action]
          }
        </h3>
        <p className="iii-cloud-desc">{sentence}</p>
      </div>
      <div className="iii-cloud-rb-pair iii-cloud-pc-pair">
        <div className="iii-cloud-rb-card">
          <span className="iii-cloud-desc">Live now</span>
          {s ? (
            <>
              <span className="iii-cloud-rb-id">
                <span className="iii-cloud-mono iii-cloud-rb-num">#{s.number}</span>
                <span className="iii-cloud-mono iii-cloud-rb-sha">{sha7(s.sha)}</span>
              </span>
              <span className="iii-cloud-rb-state">
                <Dot tone="ok" />
                {s.finished_at ? `live since ${when(s.finished_at)}` : 'live'}
              </span>
            </>
          ) : (
            <span className="iii-cloud-rb-msg">Nothing is live yet</span>
          )}
        </div>
        <span className="iii-cloud-rb-arrow">
          <ArrowRight size={18} aria-hidden />
        </span>
        <div className="iii-cloud-rb-card">
          <span className="iii-cloud-desc">{right.label}</span>
          <span className="iii-cloud-rb-id">
            <span className="iii-cloud-mono iii-cloud-rb-num">#{d.number}</span>
            <span className="iii-cloud-mono iii-cloud-rb-sha">{sha7(d.sha)}</span>
          </span>
          <span className="iii-cloud-rb-state">
            <Dot tone={right.tone} />
            {right.state}
          </span>
        </div>
      </div>
      {preview ? (
        <p className="iii-cloud-pc-lists">
          <strong>Comes back:</strong> {list(preview.returns)}. <strong>Stays:</strong> {list(preview.stays)}.
          {preview.side_effects.map((e) => ` ${e}`)}
          {preview.queue ? ` ${preview.queue}` : null}
        </p>
      ) : null}
      <div className="iii-cloud-pc-foot">
        <span className="iii-cloud-desc iii-cloud-grow">Only you can confirm this. Your agent can't.</span>
        <Button variant="secondary" onClick={() => open({ at: 'env', env: p.environment_id })}>
          {`Open ${env}`}
        </Button>
        <Button variant="primary" onClick={() => open(proposeRoute(p))}>
          <Icon size={16} aria-hidden />
          {`Review and ${VERB[action]}`}
        </Button>
      </div>
    </Card>
  )
}

/** The proposal the worker refused (not eligible, no such deployment): the reason, in the worker's own words. */
export function ProposeRefused({ message }: { message: string }) {
  return (
    <Card className="iii-cloud-pc">
      <div className="iii-cloud-pc-head">
        <Cloud size={16} aria-hidden />
        <span className="iii-cloud-desc">iii cloud</span>
        <span className="iii-cloud-grow" />
        <span className="iii-cloud-mono iii-cloud-desc">{PROPOSE_ID}</span>
      </div>
      <div className="iii-cloud-pc-body">
        <Notice variant="warn" headline="Nothing to confirm" detail={message} />
        <span className="iii-cloud-desc">Nothing was changed.</span>
      </div>
    </Card>
  )
}
