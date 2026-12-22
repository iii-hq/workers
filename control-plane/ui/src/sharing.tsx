/** Sharing: what this machine lets iii cloud see and do, drawn as a boundary (boards A8a to A8i). */

import type { Host } from '@iii-dev/console-ui'
import {
  Badge,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  EmptyState,
  Input,
  SegmentedControl,
  Skeleton,
  StatusPanel,
  Switch,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage, formatRelative } from '@iii-dev/console-ui/format'
import { ArrowLeft, Check, ChevronRight, Cloud, ExternalLink, Key, Lock, Plug, RefreshCw, Share } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  cloudConnection,
  connectCloud,
  fetchCloudRequests,
  fetchFederation,
  fetchSharedView,
  FEDERATION_EVENTS,
  LIVE_EVENTS,
  type SharedViewAnswer,
  setFederation,
} from './api'
import { ChannelsPanel, ChatFromCloudPanel } from './channels'
import { useRead } from './live'
import {
  allowanceAgeMs,
  allowanceState,
  BUDGET_KIND,
  budgetLimit,
  canTurnOn,
  crossingRows,
  crossingText,
  GRANT_EFFECT,
  grantsLine,
  isOffline,
  kindsSettled,
  mask,
  needsDanger,
  pendingWords,
  onlyOffers,
  pickKind,
  recheckWhileVisible,
  requestRow,
  REMOTE_MODES,
  signInState,
  stageOf,
  turnOnChange,
  wasSharing,
  WORK_KINDS,
} from './sharing-model'
import type { ActivitySummary, CloudConnection, Federation, FederationChange, RemoteRequest } from './types'

type Sub = 'main' | 'accept' | 'budgets' | 'history'
type Apply = (change: FederationChange) => Promise<string | null>

const NEVER_LEAVES = ['Commands and arguments', 'URLs', 'Paths', 'Prompts', 'Code', 'Logs', "Senders' addresses and numbers"]
const REQUEST_POLL_MS = 3000

function Retry({ onClick }: { onClick: () => void }) {
  return (
    <Button size="sm" variant="secondary" onClick={onClick}>
      <RefreshCw size={16} />
      Retry
    </Button>
  )
}

// --- the boundary ---------------------------------------------------------------

type Line = 'open' | 'closed' | 'broken' | 'missing'

function Boundary({ machine, line, cloud, side }: { machine: React.ReactNode; line: Line; cloud: React.ReactNode; side?: string }) {
  return (
    <div className="cp-sh-boundary" data-line={line}>
      <section className="cp-sh-side" aria-label="This machine">
        <h3 className="cp-sh-side-h">This machine</h3>
        {machine}
      </section>
      <div className="cp-sh-line" role="img" aria-label={side ?? `The line to iii cloud is ${line}`}>
        <span className="cp-sh-line-rule" />
        {line === 'missing' && <Plug size={16} />}
        {line === 'closed' && <Lock size={16} />}
        {line === 'open' && <Share size={16} />}
      </div>
      <section className="cp-sh-side is-cloud" aria-label="iii cloud">
        <h3 className="cp-sh-side-h">iii cloud</h3>
        {cloud}
      </section>
    </div>
  )
}

function NeverLeaves() {
  return (
    <div className="cp-sh-never">
      <span className="cp-ui-meta">Never leaves</span>
      <ul className="cp-sh-chips">
        {NEVER_LEAVES.map((w) => (
          <li key={w} className="cp-ui-token">
            <Lock size={16} />
            {w}
          </li>
        ))}
      </ul>
    </div>
  )
}

function sharedNames(f: Federation): string[] {
  return f.projects.filter((p) => p.shared).map((p) => p.name)
}

// --- sign in (A8b, A8f) ---------------------------------------------------------

function SignIn({ host, again, onDone }: { host: Host; again: boolean; onDone: () => void }) {
  const [connection, setConnection] = useState<CloudConnection | null>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [now, setNow] = useState(() => Date.now())
  const state = signInState(connection, now, failure)

  const start = useCallback(async () => {
    setBusy(true)
    setFailure(null)
    try {
      setConnection(await connectCloud(host.iii))
    } catch (cause) {
      setFailure(errorMessage(cause))
    } finally {
      setBusy(false)
    }
  }, [host])

  // While the person confirms the code, ask the worker how it went.
  useEffect(() => {
    if (state !== 'waiting') return
    const timer = setInterval(async () => {
      setNow(Date.now())
      try {
        const next = await cloudConnection(host.iii)
        setConnection(next)
        if (next.status === 'connected') onDone()
      } catch {
        // The next tick asks again.
      }
    }, REQUEST_POLL_MS)
    return () => clearInterval(timer)
  }, [state, host, onDone])

  const device = connection?.device
  return (
    <div className="cp-sh-signin">
      <h2 className="cp-sh-title">{again ? 'Signed out of iii cloud' : 'Sign in to iii cloud'}</h2>
      <p className="cp-sh-sub">{again ? 'Nothing leaves this machine until you sign in.' : 'Sharing is off until this machine is signed in.'}</p>
      {state === 'idle' && (
        <Button variant="primary" onClick={start} disabled={busy}>
          <Key size={16} />
          {again ? 'Sign in again' : 'Sign in'}
        </Button>
      )}
      {state === 'waiting' && device && (
        <div className="cp-sh-code" role="status" aria-label="Confirm the code in the browser">
          <span className="cp-ui-meta">Confirm this code in your browser.</span>
          <strong className="cp-sh-code-text">{device.user_code}</strong>
          <a className="cp-sh-link" href={device.verification_uri} target="_blank" rel="noreferrer">
            Open the page
            <ExternalLink size={16} />
          </a>
        </div>
      )}
      {state === 'expired' && (
        <StatusPanel
          variant="warn"
          headline="The code expired"
          detail="Codes last a few minutes."
          action={
            <Button size="sm" variant="secondary" onClick={start} disabled={busy}>
              Get a new code
            </Button>
          }
        />
      )}
      {state === 'failed' && (
        <StatusPanel
          variant="alert"
          role="alert"
          headline="Sign-in didn't finish"
          detail={failure ?? connection?.error?.message ?? 'iii cloud refused it or the browser was closed.'}
          action={
            <Button size="sm" variant="secondary" onClick={start} disabled={busy}>
              Try again
            </Button>
          }
        />
      )}
    </div>
  )
}

// --- not installed (A8a) --------------------------------------------------------

function NotInstalled({ host }: { host: Host }) {
  const open = host.panels?.openScreen
  return (
    <>
      <Boundary
        line="missing"
        side="No bridge yet: the iii cloud worker is not installed"
        machine={<p className="cp-ui-meta">Sharing unavailable · no iii cloud worker</p>}
        cloud={<p className="cp-ui-meta">Faded until the worker is added.</p>}
      />
      <div className="cp-sh-signin">
        <h2 className="cp-sh-title">Add the iii cloud worker</h2>
        <p className="cp-sh-sub">Sharing goes through the iii cloud worker. Add it from Workers, then come back here.</p>
        {open ? (
          <Button variant="primary" onClick={() => open({ screen: 'workers' })}>
            Open Workers
            <ChevronRight size={16} />
          </Button>
        ) : (
          <p className="cp-ui-meta">Workers › iii cloud</p>
        )}
      </div>
    </>
  )
}

// --- what leaves this machine ---------------------------------------------------

function ReadableView({ view, f }: { view: SharedViewAnswer; f: Federation }) {
  const machine = view.machine as { name?: string; health?: string }
  return (
    <dl className="cp-sh-readable">
      <dt>Machine</dt>
      <dd>{`${machine.name ?? f.machine_name}${machine.health ? ` · ${machine.health}` : ''}`}</dd>
      <dt>Projects</dt>
      <dd>{view.projects.map((p) => String((p as { name?: string }).name ?? '')).join(' · ') || 'None'}</dd>
      <dt>Activities</dt>
      <dd>
        {view.activities.length === 0 && 'None running'}
        {view.activities.map((a, i) => {
          const x = a as { id?: string; label?: string; project?: string; observed_state?: string; health?: string }
          return <div key={i}>{`${x.observed_state ?? ''} · ${x.health ?? ''} · ${x.project ?? ''} · ${x.label ?? ''} · id ${mask(x.id ?? '')}`}</div>
        })}
      </dd>
      <dt>Needs you</dt>
      <dd>{view.attention.length === 0 ? 'Nothing' : `${view.attention.length} ${view.attention.length === 1 ? 'item' : 'items'}`}</dd>
      <dt>Names of the work</dt>
      <dd>Sealed for your browsers</dd>
      <dt>Messages</dt>
      <dd>Who, text, context and brief, sealed for your browsers</dd>
      <dt>Grants</dt>
      <dd>{grantsLine(f)}</dd>
    </dl>
  )
}

function LeavesDialog({ host, f, onClose }: { host: Host; f: Federation; onClose: () => void }) {
  const [mode, setMode] = useState<'readable' | 'json'>('readable')
  const read = useCallback(() => fetchSharedView(host.iii), [host])
  const live = useRead(host, 'shared-view', read, LIVE_EVENTS)
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-sh-dialog">
        <DialogTitle>What leaves this machine</DialogTitle>
        <DialogDescription>Exactly what iii cloud receives. Names of the work go sealed; commands and arguments stay here.</DialogDescription>
        <SegmentedControl<'readable' | 'json'>
          aria-label="Format"
          variant="tabs"
          value={mode}
          onChange={setMode}
          options={[
            { value: 'readable', label: 'Readable', icon: false as const },
            { value: 'json', label: 'JSON', icon: false as const },
          ]}
        />
        {live.loading && <Skeleton className="cp-ui-sk is-tile" />}
        {live.error && !live.data && <StatusPanel variant="alert" role="alert" headline="Couldn't read it" detail={live.error} action={<Retry onClick={live.refresh} />} />}
        {live.data && mode === 'readable' && <ReadableView view={live.data} f={f} />}
        {live.data && mode === 'json' && <pre className="cp-sh-json">{JSON.stringify(live.data, null, 2)}</pre>}
        <p className="cp-ui-meta">To prepare the brief, your agent's model reads the message and the project's context.</p>
        <div className="cp-sh-actions">
          <Button variant="secondary" onClick={onClose}>
            Close
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}

/** One row per shared activity: what it is here, and what arrives. */
function Crossing({ view, active }: { view: SharedViewAnswer | null; active: ActivitySummary[] }) {
  if (!view) return null
  const known = new Map(active.map((a) => [a.id, a]))
  const rows = crossingRows(view.activities as { id?: string; label?: string; project?: string; observed_state?: string }[], 6)
  if (rows.length === 0) return <p className="cp-ui-meta">Nothing shared is running. Names appear here as they cross.</p>
  return (
    <ul className="cp-sh-cross" aria-label="Each row crossing the line">
      {rows.map((a, i) => {
        const x = a as { id?: string; label?: string; project?: string; observed_state?: string }
        const local = known.get(x.id ?? '')
        return (
          <li key={i} className="cp-sh-cross-row">
            <span className="cp-ui-trunc">{local?.name ?? x.label ?? 'Activity'}</span>
            <ChevronRight size={16} />
            <span className="cp-ui-trunc cp-ui-meta">{crossingText(x)}</span>
          </li>
        )
      })}
      {view.activities.length > rows.length && <li className="cp-ui-meta">{`and ${view.activities.length - rows.length} more`}</li>}
    </ul>
  )
}

// --- requests from iii cloud ----------------------------------------------------

function RequestsLog({ host, empty, offers }: { host: Host; empty: { title: string; description: string }; offers?: boolean }) {
  const read = useCallback(() => fetchCloudRequests(host.iii), [host])
  const live = useRead(host, 'cloud-requests', read, ['control-plane::on-command-completed', 'control-plane::on-federation-changed'])
  if (live.loading) return <Skeleton className="cp-ui-sk is-tile" />
  if (live.error && !live.data) return <StatusPanel variant="alert" role="alert" headline="Couldn't read the requests" detail={live.error} action={<Retry onClick={live.refresh} />} />
  const rows = (offers ? onlyOffers(live.data ?? []) : (live.data ?? [])).map(requestRow)
  if (rows.length === 0) return <EmptyState icon={Cloud} title={empty.title} description={empty.description} compact />
  return (
    <ul className="cp-sh-log">
      {rows.map((r) => (
        <li key={r.id} className="cp-sh-log-row">
          <span className="cp-ui-tabn">
            <Badge variant={r.tone === 'ok' ? 'ok' : r.tone === 'warn' ? 'warn' : 'alert'}>{r.token}</Badge>
          </span>
          <div className="cp-sh-log-x">
            <span>{r.kind}</span>
            {r.text && <span className="cp-ui-meta">{r.text}</span>}
            {r.detail && <span className="cp-ui-meta">{r.detail}</span>}
            {r.activityId && host.panels?.open && (
              <button type="button" className="cp-sh-link" onClick={() => host.panels?.open({ pageId: 'control-plane-activity', context: { activity_id: r.activityId } })}>
                Open the activity
                <ChevronRight size={16} />
              </button>
            )}
          </div>
          {r.at != null && <span className="cp-ui-meta">{formatRelative(new Date(r.at).toISOString())}</span>}
        </li>
      ))}
    </ul>
  )
}

// --- grants ---------------------------------------------------------------------

function GrantRow({ title, effect, on, onChange, onOpen, disabled }: { title: string; effect: string; on: boolean; onChange: (next: boolean) => void; onOpen?: () => void; disabled?: boolean }) {
  return (
    <li className="cp-sh-grant">
      <div className="cp-sh-grant-text">
        <strong>{title}</strong>
        <span className="cp-ui-meta">{effect}</span>
      </div>
      {onOpen && (
        <Button size="sm" variant="ghost" onClick={onOpen} aria-label={`${title}: details`}>
          Details
          <ChevronRight size={16} />
        </Button>
      )}
      <Switch checked={on} disabled={disabled} aria-label={title} onChange={(e) => onChange(e.target.checked)} />
    </li>
  )
}

function Grants({ f, apply, onOpen }: { f: Federation; apply: Apply; onOpen: (sub: Sub) => void }) {
  const [error, setError] = useState<string | null>(null)
  const run = async (change: FederationChange) => setError(await apply(change))
  const mode = REMOTE_MODES.find((m) => m.value === f.remote_commands) ?? REMOTE_MODES[0]
  return (
    <section className="cp-sh-grants" aria-label="Grants">
      <header className="cp-sh-grants-h">
        <h3 className="cp-sh-h3">Grants</h3>
        <span className="cp-ui-meta">Turning sharing on switched these on. Switch off any you don't want. iii cloud can:</span>
      </header>
      <div className="cp-sh-grant is-remote">
        <div className="cp-sh-grant-text">
          <strong>Remote commands</strong>
          <span className="cp-ui-meta">{mode.effect}</span>
        </div>
        <SegmentedControl<string>
          aria-label="Remote commands"
          variant="tabs"
          value={f.remote_commands}
          onChange={(value) => void run({ remote_commands: value })}
          options={REMOTE_MODES.map((m) => ({ value: m.value, label: m.label, icon: false as const }))}
        />
      </div>
      <ul className="cp-sh-grant-list">
        <GrantRow title="Accept work" effect={GRANT_EFFECT.accept_work} on={f.accept_work.enabled} onChange={(on) => void run({ accept_work: { enabled: on } })} onOpen={() => onOpen('accept')} />
        <GrantRow title="Budgets across machines" effect={GRANT_EFFECT.fleet_budgets} on={f.fleet_budgets} onChange={(on) => void run({ fleet_budgets: on })} onOpen={() => onOpen('budgets')} />
        <GrantRow title="Sync history" effect={GRANT_EFFECT.history_sync} on={f.history_sync} onChange={(on) => void run({ history_sync: on })} onOpen={() => onOpen('history')} />
      </ul>
      {error && <StatusPanel variant="alert" role="alert" headline="Couldn't change that" detail={error} />}
    </section>
  )
}

// --- off: choose projects and name (A8c) ---------------------------------------

function TurnOn({ f, apply }: { f: Federation; apply: Apply }) {
  const [chosen, setChosen] = useState<ReadonlySet<string>>(() => new Set(f.projects.map((p) => p.id)))
  const [name, setName] = useState(f.machine_name)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const gate = canTurnOn(chosen)
  const go = async () => {
    setBusy(true)
    setError(await apply(turnOnChange(chosen, f.projects, name)))
    setBusy(false)
  }
  const toggle = (id: string) =>
    setChosen((cur) => {
      const next = new Set(cur)
      if (!next.delete(id)) next.add(id)
      return next
    })
  return (
    <div className="cp-sh-form">
      <h2 className="cp-sh-title">Sharing off</h2>
      <p className="cp-sh-sub">Nothing leaves this machine.</p>
      <h3 className="cp-sh-h3">1 · Projects to share</h3>
      {f.projects.length === 0 ? (
        <p className="cp-ui-meta">No projects yet. Work in a project on this machine, then share it.</p>
      ) : (
        <ul className="cp-sh-tiles">
          {f.projects.map((p) => (
            <li key={p.id}>
              <button type="button" className="cp-sh-tile" aria-pressed={chosen.has(p.id)} onClick={() => toggle(p.id)}>
                {chosen.has(p.id) && <Check size={16} />}
                <span className="cp-ui-trunc">{p.name}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <h3 className="cp-sh-h3">2 · Name it</h3>
      <label className="cp-ui-field">
        <span className="cp-ui-meta">Machine name</span>
        <Input value={name} onChange={setName} aria-label="Machine name" />
      </label>
      <p className="cp-ui-meta">{`${chosen.size} ${chosen.size === 1 ? 'project' : 'projects'} · this is how the machine will look in iii cloud`}</p>
      <NeverLeaves />
      {error && (
        <StatusPanel variant="alert" role="alert" headline="Couldn't turn on" detail={`${error} Sharing stays off. Nothing was sent.`} action={<Retry onClick={() => void go()} />} />
      )}
      <div className="cp-sh-actions">
        <Button variant="primary" disabled={!gate.ok || busy} onClick={() => void go()}>
          <Share size={16} />
          Turn on sharing
        </Button>
        {gate.why && <span className="cp-ui-meta">{gate.why}</span>}
      </div>
    </div>
  )
}

// --- the sub-pages (A8g, A8h, A8i) ---------------------------------------------

function Back({ onClick }: { onClick: () => void }) {
  return (
    <Button size="sm" variant="ghost" onClick={onClick}>
      <ArrowLeft size={16} />
      Back to Sharing
    </Button>
  )
}

function AcceptWork({ host, f, apply, onBack }: { host: Host; f: Federation; apply: Apply; onBack: () => void }) {
  const { confirm, dialog } = useConfirm()
  const [error, setError] = useState<string | null>(null)
  const saved = f.accept_work.kinds
  // What the person ticked, ahead of the machine's answer: each tick sends the
  // whole list, so a second one before the first is saved must build on it.
  const [wanted, setWanted] = useState<string[] | null>(null)
  const latest = useRef<string[] | null>(null)
  latest.current = wanted
  useEffect(() => {
    if (wanted && kindsSettled(wanted, saved)) setWanted(null)
  }, [wanted, saved])
  const kinds = wanted ?? saved
  const pick = async (kind: string) => {
    if (needsDanger(kind, latest.current ?? saved)) {
      const agreed = await confirm({
        title: 'Accept shell commands?',
        description: "iii cloud will be able to send any command to run as you, in the project's folder.",
        confirmLabel: 'Accept shell commands',
        tone: 'danger',
      })
      if (!agreed) return
    }
    const next = pickKind(latest.current, saved, kind)
    latest.current = next
    setWanted(next)
    const failed = await apply({ accept_work: { kinds: next } })
    if (failed) setWanted(null)
    setError(failed)
  }
  return (
    <div className="cp-sh-sub-page">
      <Back onClick={onBack} />
      <h2 className="cp-sh-title">Accept work</h2>
      <p className="cp-sh-sub">{GRANT_EFFECT.accept_work}</p>
      <GrantRow title="Work from iii cloud" effect={f.accept_work.enabled ? 'On. Only the kinds you tick below.' : 'Off. Offers stop at the line.'} on={f.accept_work.enabled} onChange={async (on) => setError(await apply({ accept_work: { enabled: on } }))} />
      {f.accept_work.enabled && (
        <>
          {kinds.length === 0 && <StatusPanel variant="info" headline="Tick a kind of work" detail="Until then iii cloud offers this machine nothing." />}
          <ul className="cp-sh-tiles" aria-label="Kinds of work">
            {WORK_KINDS.map((k) => (
              <li key={k.kind}>
                <button type="button" className="cp-sh-tile" aria-pressed={kinds.includes(k.kind)} onClick={() => void pick(k.kind)}>
                  {kinds.includes(k.kind) && <Check size={16} />}
                  {k.label}
                </button>
              </li>
            ))}
          </ul>
          <ul className="cp-sh-chips">
            {['Only shared projects', "This machine's limits and approvals", 'Encrypted for this machine'].map((w) => (
              <li key={w} className="cp-ui-token">
                <Lock size={16} />
                {w}
              </li>
            ))}
          </ul>
        </>
      )}
      {error && <StatusPanel variant="alert" role="alert" headline="Couldn't change that" detail={error} />}
      <h3 className="cp-sh-h3">Work offers</h3>
      <RequestsLog host={host} offers empty={{ title: 'No offers yet', description: 'No work sent from iii cloud yet.' }} />
      {dialog}
    </div>
  )
}

function Budgets({ f, apply, onBack, onRetry }: { f: Federation; apply: Apply; onBack: () => void; onRetry: () => void }) {
  const [error, setError] = useState<string | null>(null)
  const now = Date.now()
  const state = allowanceState(f, now)
  const age = allowanceAgeMs(f.fleet_allowance, now)
  return (
    <div className="cp-sh-sub-page">
      <Back onClick={onBack} />
      <h2 className="cp-sh-title">Budgets across machines</h2>
      <p className="cp-sh-sub">{GRANT_EFFECT.fleet_budgets}</p>
      <GrantRow title="Count this machine in budgets across my machines" effect={state === 'off' ? "This machine's limits only." : 'Counted with your other machines.'} on={f.fleet_budgets} onChange={async (on) => setError(await apply({ fleet_budgets: on }))} />
      {error && <StatusPanel variant="alert" role="alert" headline="Couldn't change that" detail={error} />}
      {state === 'stale' && <StatusPanel variant="warn" headline="Out of date" detail="Using only this machine's limits: budgets across machines are out of date." action={<Retry onClick={onRetry} />} />}
      {state === 'none' && <EmptyState icon={Cloud} title="No budgets across machines yet" description="Set them in iii cloud. Until then this machine's own limits apply." compact />}
      {(state === 'fresh' || state === 'stale') && (
        <>
          {age != null && <span className="cp-ui-meta">{`Updated ${formatRelative(new Date(Date.now() - age).toISOString())}`}</span>}
          <ul className="cp-sh-budgets">
            {(f.fleet_allowance?.budgets ?? []).map((b, i) => {
              const share = b.limit > 0 ? Math.min(100, Math.round((b.used_elsewhere / b.limit) * 100)) : 0
              return (
                <li key={i} className="cp-sh-budget">
                  <strong>{BUDGET_KIND[b.kind] ?? b.kind}</strong>
                  <span className="cp-ui-meta">{`${b.scope === '*' ? 'All projects' : b.scope} · ${budgetLimit(b.kind, b.limit)}`}</span>
                  <span className="cp-ui-bar-track" role="img" aria-label={`${share}% used on your other machines`}>
                    <i style={{ width: `${share}%` }} />
                  </span>
                  <span className="cp-ui-meta">{`${b.kind === 'daily_cost_usd' ? `$${b.used_elsewhere.toFixed(2)}` : b.used_elsewhere} on your other machines · only tightens`}</span>
                </li>
              )
            })}
          </ul>
        </>
      )}
    </div>
  )
}

function SyncHistory({ f, apply, onBack }: { f: Federation; apply: Apply; onBack: () => void }) {
  const { confirm, dialog } = useConfirm()
  const [error, setError] = useState<string | null>(null)
  const waiting = f.link.pending.includes('history_deletion')
  const deleteAll = async () => {
    const agreed = await confirm({
      title: 'Delete synced history?',
      description: 'iii cloud deletes every entry this machine sent. History here stays. Sync history turns off; turn it on again to sync from then on.',
      confirmLabel: 'Delete and turn off',
      tone: 'danger',
    })
    if (agreed) setError(await apply({ history_sync: false }))
  }
  return (
    <div className="cp-sh-sub-page">
      <Back onClick={onBack} />
      <h2 className="cp-sh-title">Sync history</h2>
      <p className="cp-sh-sub">{GRANT_EFFECT.history_sync}</p>
      <GrantRow title="Synced history" effect={f.history_sync ? 'On. It started when you turned it on: nothing from before.' : 'Off. Turning it off deletes it in iii cloud too.'} on={f.history_sync} onChange={async (on) => setError(await apply({ history_sync: on }))} />
      {error && <StatusPanel variant="alert" role="alert" headline="Couldn't change that" detail={error} />}
      <div className="cp-sh-two">
        <div>
          <h3 className="cp-sh-h3">Synced</h3>
          <ul className="cp-sh-chips">
            {['Types', 'States', 'Who did what', 'Names, sealed'].map((w) => (
              <li key={w} className="cp-ui-token">
                <Check size={16} />
                {w}
              </li>
            ))}
          </ul>
        </div>
        <div>
          <h3 className="cp-sh-h3">Never synced</h3>
          <ul className="cp-sh-chips">
            {['Commands', 'Any text', 'Before the flag'].map((w) => (
              <li key={w} className="cp-ui-token">
                <Lock size={16} />
                {w}
              </li>
            ))}
          </ul>
        </div>
      </div>
      {waiting && <StatusPanel variant="warn" headline="Offline: the deletion waits" detail="iii cloud deletes it once this machine is back online." />}
      {f.history_sync && (
        <div className="cp-sh-actions">
          <Button variant="destructive" onClick={() => void deleteAll()}>
            Delete synced history
          </Button>
        </div>
      )}
      {dialog}
    </div>
  )
}

// --- the view -------------------------------------------------------------------

function useApply(host: Host, refresh: () => void): Apply {
  return useCallback(
    async (change) => {
      try {
        await setFederation(host.iii, change)
        refresh()
        return null
      } catch (cause) {
        return errorMessage(cause)
      }
    },
    [host, refresh],
  )
}

function SharingOn({ host, f, apply, active, onOpen }: { host: Host; f: Federation; apply: Apply; active: ActivitySummary[]; onOpen: (s: Sub) => void }) {
  const { confirm, dialog } = useConfirm()
  const [leaves, setLeaves] = useState(false)
  const read = useCallback(() => fetchSharedView(host.iii), [host])
  const view = useRead(host, 'shared-view', read, LIVE_EVENTS)
  const offline = isOffline(f)
  const names = sharedNames(f)
  const stop = async () => {
    const agreed = await confirm({
      title: 'Stop sharing?',
      description: 'iii cloud deletes what this machine sent, history included. Work here keeps running.',
      confirmLabel: 'Stop sharing',
      tone: 'danger',
    })
    if (agreed) await apply({ sharing: false })
  }
  const sent = f.link.last_push_at ? `Last sent ${formatRelative(f.link.last_push_at)}` : 'Last sent —'
  return (
    <>
      <header className="cp-sh-head">
        <div>
          <h2 className="cp-sh-title">Sharing on</h2>
          <p className="cp-sh-sub">{`${names.length} ${names.length === 1 ? 'project' : 'projects'} · ${sent}`}</p>
        </div>
        <div className="cp-sh-actions">
          <Button variant="secondary" onClick={() => setLeaves(true)}>
            What leaves this machine
          </Button>
          <Button variant="destructive" onClick={() => void stop()}>
            Stop sharing
          </Button>
        </div>
      </header>
      {offline && <StatusPanel variant="warn" headline={`${f.machine_name} · Offline`} detail="Sharing is off here. iii cloud deletes what it has once this machine is back online." />}
      {pendingWords(f.link.pending).length > 0 && (
        <ul className="cp-ui-tokens" aria-label="Waiting for the connection">
          {pendingWords(f.link.pending).map((w) => (
            <li key={w} className="cp-ui-token">
              {w} · waits
            </li>
          ))}
        </ul>
      )}
      <Boundary
        line={offline ? 'broken' : 'open'}
        machine={
          <>
            <strong>{f.machine_name}</strong>
            <ul className="cp-sh-chips">
              {names.map((n) => (
                <li key={n} className="cp-ui-token">
                  {n}
                </li>
              ))}
            </ul>
            <NeverLeaves />
          </>
        }
        cloud={
          <>
            <strong>{f.machine_name}</strong>
            <span className="cp-ui-meta">{sent}</span>
            <Crossing view={view.data} active={active} />
          </>
        }
      />
      <Grants f={f} apply={apply} onOpen={onOpen} />
      <section aria-label="Requests from iii cloud">
        <h3 className="cp-sh-h3">Requests from iii cloud</h3>
        <RequestsLog host={host} empty={{ title: 'No requests yet', description: 'Requests from iii cloud, accepted or refused with why, show here.' }} />
      </section>
      {leaves && <LeavesDialog host={host} f={f} onClose={() => setLeaves(false)} />}
      {dialog}
    </>
  )
}

export function SharingView({ host, active }: { host: Host; active: ActivitySummary[] }) {
  const read = useCallback(() => fetchFederation(host.iii), [host])
  const live = useRead(host, 'federation', read, FEDERATION_EVENTS)
  const apply = useApply(host, live.refresh)
  // Choosing projects comes after signing in: the worker's own answer, not the link's.
  const cloud = useRead(host, 'cloud-connection', useCallback(() => cloudConnection(host.iii), [host]), ['iii-cloud::on-change'])
  const recheck = useRef(cloud.refresh)
  recheck.current = cloud.refresh
  useEffect(() => recheckWhileVisible(() => recheck.current(), () => document.visibilityState === 'visible'), [])
  const [sub, setSub] = useState<Sub>('main')
  const [restart, setRestart] = useState(false)
  const f = live.data

  const body = useMemo(() => {
    if (!f) return null
    const stage = stageOf(f)
    if (stage === 'not_installed') return <NotInstalled host={host} />
    if (stage === 'signed_out') {
      const again = wasSharing(f)
      return (
        <>
          <Boundary
            line="closed"
            machine={<strong>{f.machine_name}</strong>}
            cloud={again ? <span className="cp-ui-meta">{`${sharedNames(f).join(' · ') || 'Projects'} · Offline`}</span> : <span className="cp-ui-meta">Faded until you sign in.</span>}
            side="The line is closed until this machine signs in"
          />
          <SignIn host={host} again={again} onDone={live.refresh} />
        </>
      )
    }
    if (stage === 'removed' && !restart) {
      return <EmptyState icon={Share} title="Sharing stopped" description="iii cloud deleted what this machine sent." action={{ label: 'Share again', onClick: () => setRestart(true) }} />
    }
    const needsSignIn = cloud.data != null && cloud.data.status !== 'connected'
    const choose = needsSignIn ? (
      <>
        <Boundary line="closed" machine={<strong>{f.machine_name}</strong>} cloud={<span className="cp-ui-meta">Faded until you sign in.</span>} side="The line is closed until this machine signs in" />
        <SignIn host={host} again={false} onDone={cloud.refresh} />
      </>
    ) : (
      <TurnOn f={f} apply={apply} />
    )
    if (stage === 'removed') return choose
    if (stage === 'linking') {
      return (
        <>
          <Boundary line="closed" machine={<strong>{f.machine_name}</strong>} cloud={<span className="cp-ui-meta">Connecting to iii cloud…</span>} side="The bridge is forming" />
          <p className="cp-ui-meta" role="status">Connecting to iii cloud…</p>
        </>
      )
    }
    if (stage === 'error') {
      return (
        <>
          <Boundary line="broken" machine={<strong>{f.machine_name}</strong>} cloud={<span className="cp-ui-meta">Unreachable</span>} />
          <StatusPanel variant="alert" role="alert" headline="The link to iii cloud failed" detail={f.link.error ?? 'iii cloud did not answer.'} action={<Retry onClick={live.refresh} />} />
          {f.sharing && <Grants f={f} apply={apply} onOpen={setSub} />}
        </>
      )
    }
    if (stage === 'off') return choose
    if (sub === 'accept') return <AcceptWork host={host} f={f} apply={apply} onBack={() => setSub('main')} />
    if (sub === 'budgets') return <Budgets f={f} apply={apply} onBack={() => setSub('main')} onRetry={live.refresh} />
    if (sub === 'history') return <SyncHistory f={f} apply={apply} onBack={() => setSub('main')} />
    return <SharingOn host={host} f={f} apply={apply} active={active} onOpen={setSub} />
  }, [f, host, apply, sub, restart, active, live.refresh, cloud.data, cloud.refresh])

  if (live.loading) return <Skeleton className="cp-ui-sk is-tile" />
  if (live.error && !f) {
    return <StatusPanel variant="alert" role="alert" headline="Couldn't read sharing" detail={`${live.error} Your work keeps running.`} action={<Retry onClick={live.refresh} />} />
  }
  // Channels leave this machine on their own, whatever the state of sharing; chat from iii cloud needs the link.
  const showChannels = f != null && sub === 'main'
  const chatKey = f != null && stageOf(f) === 'on' && sub === 'main'
  return (
    <div className="cp-sh">
      {body}
      {showChannels && <ChannelsPanel host={host} />}
      {chatKey && f && <ChatFromCloudPanel host={host} federation={f} apply={apply} />}
    </div>
  )
}
