// The Machines tab (canvas b00, the console's Machines page): the engine, the groups with their size, replicas,
// workers and usage, what autoscaling did, and the person's own changes: restart a group or the engine, stop and
// start the environment, each asked first. Sizes and replica counts are the customer's choice, made in iii cloud:
// this page shows them and links there, it never sets them. Every read is a GET through `iii-cloud::api`; a read
// that fails hides its part (a meter says "No reading"), only the machines themselves stop the page.

import type { Host } from '@iii-dev/console-ui'
import { Button, ConfirmDialog, EmptyState, Eyebrow, Skeleton } from '@iii-dev/console-ui'
import { ChevronDown } from 'lucide-react'
import { useState } from 'react'
import { CloudLink, ReadError, SkelRows } from './CloudBits'
import * as cl from './cloud'
import {
  restartEngine,
  restartGroup,
  startEnvironment,
  stopEnvironment,
  useEnvHealth,
  useEnvMachines,
  useMachineUsage,
  useScaleEvents,
} from './cloudData'
import { LOCKED_WHY, useLocked } from './hub'
import { ago, cap, envPageUrl, plainMessage, plural, projectName } from './model'
import { NewTabHint } from './parts'
import type { EnvHealth, EnvMachines, MachineGroup, MachineSize, MachineUsagePoint, ScaleEvent, Status } from './types'

/** The scale events the panel lists (its count says the same number). */
const SCALE_ROWS = 10

// ---- What the numbers mean --------------------------------------------------------------------------------------

/** What a replica of each size may use: memory in bytes, CPU in millicores (as the console's `LIMITS`). */
export const SIZE_LIMITS: Record<MachineSize, { memory: number; cpu: number }> = {
  '0.25x': { memory: 500 * 2 ** 20, cpu: 250 },
  '0.5x': { memory: 2 ** 30, cpu: 500 },
  '1x': { memory: 2 * 2 ** 30, cpu: 1000 },
  '2x': { memory: 4 * 2 ** 30, cpu: 2000 },
  '4x': { memory: 8 * 2 ** 30, cpu: 4000 },
}

/** Amber from 90 % of the size (CLOUD-DESIGN §4): a high reading alone is never red; only a crash loop is. */
export const NEAR = 0.9
export const near = (share: number | null) => share !== null && share >= NEAR

/** 310 MiB, 1.5 GiB. */
export const bytes = (n: number) =>
  n < 2 ** 30 ? `${Math.round(n / 2 ** 20)} MiB` : `${(n / 2 ** 30).toFixed(1).replace(/\.0$/, '')} GiB`
/** 0.08 vCPU, 0.5 vCPU, 2 vCPU. */
export const vcpu = (millicores: number) => {
  const n = millicores / 1000
  return `${Number.isInteger(n) ? n : n.toFixed(2).replace(/0$/, '')} vCPU`
}

export type Meter = { used: number; limit: number; share: number }
const meter = (used: number | null | undefined, limit: number | undefined): Meter | null =>
  used === null || used === undefined || !limit ? null : { used, limit, share: used / limit }

/** The sizes a group runs at: what its replicas run now, else what is saved. */
export const sizeOf = (g: MachineGroup): MachineSize => g.effective_size ?? g.size

/** At most `n` bars of `values`, the highest of each slice (a spike must show). */
export function downsample(values: number[], n: number): number[] {
  if (values.length <= n) return values
  const step = values.length / n
  return Array.from({ length: n }, (_, i) =>
    Math.max(...values.slice(Math.floor(i * step), Math.floor((i + 1) * step))),
  )
}

export type Use = {
  cpu: Meter | null
  memory: Meter | null
  cpuSeries: number[]
  memorySeries: number[]
}
/** A group's latest reading of its busiest replica against its size, and the series for its sparklines. */
export function usageOf(points: MachineUsagePoint[] | undefined, size: MachineSize): Use {
  const last = points?.at(-1)
  const lim = SIZE_LIMITS[size]
  return {
    cpu: meter(last?.replica_cpu_millicores, lim?.cpu),
    memory: meter(last?.replica_memory_bytes, lim?.memory),
    cpuSeries: downsample(points?.map((p) => p.replica_cpu_millicores / lim.cpu) ?? [], 24),
    memorySeries: downsample(points?.map((p) => (p.replica_memory_bytes ?? 0) / lim.memory) ?? [], 24),
  }
}

type Tone = 'ok' | 'warn' | 'alert' | 'info' | 'idle'
export type GroupState = { tone: Tone; label: string; detail?: string }
const few = (names: string[]) =>
  names.length > 3 ? `${names.slice(0, 2).join(', ')} and ${names.length - 2} more` : and(names)
const and = (xs: string[]) => (xs.length < 2 ? (xs[0] ?? '') : `${xs.slice(0, -1).join(', ')} and ${xs.at(-1)}`)

/**
 * What a group's workers report: red only for a crash loop, amber for a worker not ready or a size being applied,
 * a word and a dot for the rest. A group no worker reported for has no state of its own ("Not reported").
 */
export function groupState(g: MachineGroup, health: EnvHealth | null, stopped: boolean): GroupState {
  if (stopped) return { tone: 'idle', label: 'Stopped' }
  const mine = health?.workers.filter((w) => w.group === g.name) ?? []
  const crashing = mine.filter((w) => w.crashloop).map((w) => w.worker)
  if (crashing.length) return { tone: 'alert', label: 'Crash loop', detail: `${few(crashing)} in a crash loop` }
  const down = mine.filter((w) => !w.ready).map((w) => w.worker)
  if (down.length) return { tone: 'warn', label: 'Degraded', detail: `${few(down)} not ready` }
  const op = g.operation
  if (op && (op.state === 'queued' || op.state === 'applying'))
    return { tone: 'info', label: 'Resizing', detail: `Applying ${op.requested_size}` }
  if (op?.state === 'failed')
    return { tone: 'warn', label: 'Resize failed', detail: `${op.requested_size} was not applied` }
  if (g.waiting_for_machine) return { tone: 'info', label: 'Waiting for a machine' }
  if (mine.length === 0) return { tone: 'idle', label: 'Not reported' }
  return { tone: 'ok', label: 'Running' }
}

const ENGINE: Record<EnvMachines['engine']['status'], { tone: Tone; label: string }> = {
  ready: { tone: 'ok', label: 'Running' },
  restarting: { tone: 'warn', label: 'Restarting' },
  down: { tone: 'alert', label: 'Down' },
  stopped: { tone: 'idle', label: 'Stopped' },
}

/** Restarts and crash loops the probe listed in the last day. */
export function restartsIn24h(health: EnvHealth | null, now = Date.now()): number {
  return (
    health?.events?.filter(
      (e) => (e.type === 'restart' || e.type === 'crashloop') && now - Date.parse(e.at) < 86_400_000,
    ).length ?? 0
  )
}

/** The group with the highest share of one meter, for the KPI. */
function busiest(rows: { g: MachineGroup; use: Use }[], key: 'cpu' | 'memory') {
  return rows.reduce<{ g: MachineGroup; m: Meter } | null>((a, { g, use }) => {
    const m = use[key]
    return m && (!a || m.share > a.m.share) ? { g, m } : a
  }, null)
}

// ---- What a change says ------------------------------------------------------------------------------------------

type Ask = { title: string; description: string; label: string; tone?: 'danger'; run: () => Promise<unknown> }

/** iii cloud restarts a group, never one worker: the dialog names every worker that restarts with it. */
export function restartGroupAsk(envName: string, group: string, workers: string[], run: () => Promise<unknown>): Ask {
  const many = workers.length > 1
  return {
    title: `Restart ${group} on ${envName}?`,
    description: `${many ? `${and(workers)} restart together and read` : `${workers[0] ?? group} restarts and reads`} the environment's variables and secrets again. Calls to ${many ? 'them' : 'it'} fail until ${many ? 'they are' : 'it is'} back.`,
    label: 'Restart',
    run,
  }
}
const engineAsk = (envName: string, run: () => Promise<unknown>): Ask => ({
  title: `Restart the engine on ${envName}?`,
  description: 'Calls fail for a few seconds while it restarts. The workers reconnect on their own.',
  label: 'Restart',
  run,
})
const stopAsk = (envName: string, run: () => Promise<unknown>): Ask => ({
  title: `Stop ${envName}?`,
  description:
    'Every group and the engine stop, and nothing answers until you start it again. Its resources and data stay.',
  label: 'Stop',
  tone: 'danger',
  run,
})
const startAsk = (envName: string, run: () => Promise<unknown>): Ask => ({
  title: `Start ${envName}?`,
  description: 'The engine and the current deployment start again, and autoscaling resumes.',
  label: 'Start',
  run,
})

// ---- The page ---------------------------------------------------------------------------------------------------

const MeterCell = ({ label, m, series, text }: { label: string; m: Meter | null; series: number[]; text: string }) => (
  <span className="cl-mch-meter" data-near={near(m?.share ?? null) || undefined}>
    {m ? (
      <>
        <span className="cl-mch-meter-line">
          <span className="cl-mch-meter-num">{`${Math.round(m.share * 100)}%`}</span>
          <span className="cl-mch-meter-text">{text}</span>
        </span>
        <span className="cl-mch-track" role="img" aria-label={`${label}: ${Math.round(m.share * 100)}%, ${text}`}>
          <span className="cl-mch-fill" style={{ width: `${Math.min(100, m.share * 100)}%` }} />
        </span>
        {series.length > 1 ? (
          <span className="cl-mch-spark" role="img" aria-label={`${label}, recent readings`}>
            {series.map((v, i) => (
              <span
                key={i}
                className="cl-mch-spark-bar"
                data-near={near(v) || undefined}
                style={{ height: `${Math.max(6, Math.min(100, v * 100))}%` }}
              />
            ))}
          </span>
        ) : null}
      </>
    ) : (
      <span className="cl-mch-meter-text">No reading</span>
    )}
  </span>
)

/** The Machines place of an environment. */
export function MachinesPlace({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const machines = useEnvMachines(host, status, envId)
  const health = useEnvHealth(host, status, envId)
  const usage = useMachineUsage(host, status, envId)
  const events = useScaleEvents(host, status, envId)
  const locked = useLocked(host, status)
  const [open, setOpen] = useState<string | null>(null)
  const [ask, setAsk] = useState<Ask | null>(null)
  const envName = status.project?.environments.find((e) => e.id === envId)?.name ?? ''
  const eyebrow = [projectName(status), envName].filter(Boolean).join(' · ')
  const sizeUrl = envPageUrl(status, 'machines', envName)

  const m = machines.data
  const refresh = () => {
    machines.refetch()
    health.refetch()
    events.refetch()
  }
  // One idempotency key per ask (each opening of a dialog), kept across its retries so a timeout then Retry does it
  // once; an answered refusal ends that ask, so the next try is a new one.
  const change = (call: (key: string) => Promise<unknown>) => {
    let key = crypto.randomUUID()
    return async () => {
      try {
        await call(key)
      } catch (err) {
        const answered = (err as { status?: number }).status
        if (typeof answered === 'number' && answered >= 400 && answered < 500) key = crypto.randomUUID()
        throw err
      }
      refresh()
    }
  }
  const dialog = (
    <ConfirmDialog
      open={ask !== null}
      onOpenChange={(o) => (o ? undefined : setAsk(null))}
      title={ask?.title ?? ''}
      description={ask?.description}
      confirmLabel={ask?.label}
      cancelLabel="Cancel"
      tone={ask?.tone}
      onConfirm={async () => {
        await ask?.run()
        setAsk(null)
      }}
    />
  )

  if (!m) {
    return (
      <div className="cl-ov cl-mch">
        <cl.PageHead eyebrow={eyebrow} title="Machines" />
        {machines.error ? (
          <ReadError
            headline="iii cloud didn't answer"
            detail={`${plainMessage(machines.error)} The machines of ${envName || 'this environment'} are not shown until it does.`}
            retry={machines.refetch}
          />
        ) : (
          <>
            <cl.KpiStrip label="Machines">
              {['Groups', 'Replicas running', 'Busiest CPU', 'Busiest memory', 'Restarts · 24h'].map((t) => (
                <cl.Kpi key={t} label={t} value={<Skeleton className="cl-mch-skel-kpi" />} />
              ))}
            </cl.KpiStrip>
            <cl.Panel title="Groups" role="region" aria-label="Groups" flush>
              <SkelRows rows={3} />
            </cl.Panel>
            <cl.Panel title="Scale events" role="region" aria-label="Scale events" flush>
              <SkelRows rows={2} />
            </cl.Panel>
          </>
        )}
      </div>
    )
  }

  const stopped = m.status === 'stopped' || m.engine.status === 'stopped'
  const engine = ENGINE[m.engine.status]
  const h = health.data
  const rows = m.groups.map((g) => ({
    g,
    use: usageOf(usage.data?.groups.find((u) => u.name === g.name)?.points, sizeOf(g)),
    state: groupState(g, h, stopped),
  }))
  const mine = rows.filter((r) => !r.g.platform)
  const replicas = m.groups.reduce((n, g) => n + g.replicas.current, 0)
  const cpu = busiest(rows, 'cpu')
  const mem = busiest(rows, 'memory')
  const restarts = restartsIn24h(h)
  const crashing = rows.find((r) => r.state.tone === 'alert')
  const restartedAt = m.engine.restarted_at
  const doEngine = () =>
    setAsk(
      engineAsk(
        envName,
        change((key) => restartEngine(host, status, envId, key)),
      ),
    )
  const doStop = () =>
    setAsk(
      stopAsk(
        envName,
        change((key) => stopEnvironment(host, status, envId, key)),
      ),
    )
  const doStart = () =>
    setAsk(
      startAsk(
        envName,
        change((key) => startEnvironment(host, status, envId, key)),
      ),
    )
  const doGroup = (g: MachineGroup) =>
    setAsk(
      restartGroupAsk(
        envName,
        g.name,
        [...new Set([...(g.current_workers ?? []), ...g.workers])],
        change((key) => restartGroup(host, status, envId, g.name, key)),
      ),
    )
  const why = locked ? LOCKED_WHY : undefined

  return (
    <div className="cl-ov cl-mch">
      <cl.PageHead
        eyebrow={eyebrow}
        title="Machines"
        pill={<cl.StatePill tone={engine.tone}>{engine.label}</cl.StatePill>}
        sub={
          <span className="cl-ov-written">
            {[`iii ${m.engine.version}`, restartedAt ? `engine restarted ${ago(restartedAt)}` : null]
              .filter(Boolean)
              .join(' · ')}
          </span>
        }
        actions={
          stopped ? (
            <Button disabled={locked} title={why} onClick={doStart}>
              {`Start ${envName}`}
            </Button>
          ) : (
            <>
              <Button variant="secondary" disabled={locked} title={why} onClick={doEngine}>
                Restart the engine
              </Button>
              <Button variant="secondary" disabled={locked} title={why} onClick={doStop}>
                {`Stop ${envName}`}
              </Button>
            </>
          )
        }
      />

      {stopped ? (
        <EmptyState
          title={`${envName} is stopped`}
          description="Nothing answers until it starts again. Its resources and data are kept."
        />
      ) : m.groups.length === 0 ? (
        <EmptyState
          title={m.current_deployment_id ? `Nothing runs in ${envName}` : 'Nothing runs yet'}
          description="The first deployment runs your workers in one group, app, at 1 replica."
        />
      ) : (
        <>
          <cl.KpiStrip label="Machines">
            <cl.Kpi label="Groups" value={mine.length} unit={`of ${m.limits.groups}`} />
            <cl.Kpi label="Replicas running" value={replicas} sub={`across ${plural(m.groups.length, 'group')}`} />
            <cl.Kpi
              label="Busiest CPU"
              value={cpu ? Math.round(cpu.m.share * 100) : '–'}
              unit={cpu ? '%' : undefined}
              tone={near(cpu?.m.share ?? null) ? 'warn' : undefined}
              sub={cpu ? `${cpu.g.name} · ${vcpu(cpu.m.used)} of ${vcpu(cpu.m.limit)}` : 'No reading yet'}
            />
            <cl.Kpi
              label="Busiest memory"
              value={mem ? Math.round(mem.m.share * 100) : '–'}
              unit={mem ? '%' : undefined}
              tone={near(mem?.m.share ?? null) ? 'warn' : undefined}
              sub={mem ? `${mem.g.name} · ${bytes(mem.m.used)} of ${bytes(mem.m.limit)}` : 'No reading yet'}
            />
            <cl.Kpi
              label="Restarts · 24h"
              value={restarts}
              tone={crashing ? 'alert' : undefined}
              sub={crashing ? `a crash loop in ${crashing.g.name}` : restarts ? 'none looping' : 'none'}
            />
          </cl.KpiStrip>

          <cl.Panel
            title="Groups"
            count={m.groups.length}
            role="region"
            aria-label="Groups"
            flush
            end={sizeUrl ? <CloudLink href={sizeUrl}>Change size in iii cloud</CloudLink> : null}
          >
            <div className="cl-mch-table">
              <div className="cl-mch-row cl-mch-head" aria-hidden="true">
                {['Group', 'Size', 'Replicas', 'Workers', 'CPU', 'Memory', 'State', ''].map((t, i) => (
                  <span key={i}>
                    <Eyebrow>{t}</Eyebrow>
                  </span>
                ))}
              </div>
              <ul className="cl-mch-list" aria-label="Machine groups">
                {rows.map(({ g, use, state }) => {
                  const shown = open === g.name
                  const size = sizeOf(g)
                  const lim = SIZE_LIMITS[size]
                  const workers = [...new Set([...(g.current_workers ?? []), ...g.workers])]
                  const mineEvents = (events.data?.events ?? []).filter((e) => e.group === g.name).slice(0, 4)
                  return (
                    <li key={g.name} className="cl-mch-group" data-open={shown || undefined}>
                      <div className="cl-mch-row">
                        <span className="cl-mch-name">
                          <span className="iii-cloud-mono">{g.name}</span>
                          {g.platform ? <cl.Stamp>Platform</cl.Stamp> : null}
                          {g.pending ? <cl.Stamp tone="info">Next deployment</cl.Stamp> : null}
                        </span>
                        <span className="cl-mch-size">
                          <span className="iii-cloud-mono">{size}</span>
                          {lim ? <span className="cl-mch-sub">{`${vcpu(lim.cpu)} · ${bytes(lim.memory)}`}</span> : null}
                        </span>
                        <span className="cl-mch-reps">{plural(g.replicas.current, 'replica')}</span>
                        <span className="cl-mch-chips">
                          {workers.map((w) => (
                            <cl.Chip key={w}>{w}</cl.Chip>
                          ))}
                        </span>
                        <span className="cl-mch-cell" data-label="CPU">
                          <MeterCell
                            label={`${g.name} CPU`}
                            m={use.cpu}
                            series={use.cpuSeries}
                            text={use.cpu ? `${vcpu(use.cpu.used)} of ${vcpu(use.cpu.limit)}` : ''}
                          />
                        </span>
                        <span className="cl-mch-cell" data-label="Memory">
                          <MeterCell
                            label={`${g.name} memory`}
                            m={use.memory}
                            series={use.memorySeries}
                            text={use.memory ? `${bytes(use.memory.used)} of ${bytes(use.memory.limit)}` : ''}
                          />
                        </span>
                        <span className="cl-mch-state">
                          <span className="cl-mch-state-word">
                            <cl.Dot tone={state.tone} ring={state.tone === 'idle'} />
                            {state.label}
                          </span>
                          {state.detail ? <span className="cl-mch-sub">{state.detail}</span> : null}
                        </span>
                        <span className="cl-mch-more">
                          <button
                            type="button"
                            className="cl-mch-chev"
                            aria-expanded={shown}
                            aria-label={`${shown ? 'Hide' : 'Show'} ${g.name}`}
                            onClick={() => setOpen(shown ? null : g.name)}
                          >
                            <ChevronDown size={16} aria-hidden />
                          </button>
                        </span>
                      </div>
                      {shown ? (
                        <>
                          <cl.PeekColumns>
                            <cl.PeekColumn label="Workers">
                              <span className="cl-mch-chips">
                                {workers.map((w) => (
                                  <cl.Chip key={w}>{w}</cl.Chip>
                                ))}
                              </span>
                              {g.pending || (g.current_workers && g.workers.join() !== g.current_workers.join()) ? (
                                <span className="cl-mch-sub">The saved workers start with the next deployment.</span>
                              ) : null}
                              {g.platform ? (
                                <span className="cl-mch-sub">The platform's own pod: nothing to size or restart.</span>
                              ) : null}
                            </cl.PeekColumn>
                            <cl.PeekColumn label="Recent scale events">
                              {mineEvents.length ? (
                                mineEvents.map((e) => <EventLine key={`${e.at}${e.to}`} e={e} />)
                              ) : (
                                <span className="cl-mch-sub">No scale events.</span>
                              )}
                            </cl.PeekColumn>
                          </cl.PeekColumns>
                          {g.platform ? null : (
                            <cl.PeekActions>
                              <Button
                                size="sm"
                                variant="secondary"
                                disabled={locked}
                                title={why}
                                aria-label={`Restart ${g.name}`}
                                onClick={() => doGroup(g)}
                              >
                                Restart
                              </Button>
                            </cl.PeekActions>
                          )}
                        </>
                      ) : null}
                    </li>
                  )
                })}
              </ul>
            </div>
            <p className="iii-cloud-desc cl-mch-foot">
              Sizes and replica counts are yours to set, in iii cloud. This page shows them.
            </p>
          </cl.Panel>

          <cl.Panel
            title="Scale events"
            count={events.data ? Math.min(events.data.events.length, SCALE_ROWS) : undefined}
            role="region"
            aria-label="Scale events"
            flush
          >
            {events.error ? (
              <p className="iii-cloud-desc cl-mch-foot" role="status">
                {`${plainMessage(events.error)} The scale events are not shown.`}
              </p>
            ) : events.data?.events.length ? (
              <ul className="cl-mch-events">
                {events.data.events.slice(0, SCALE_ROWS).map((e) => (
                  <li key={`${e.at}${e.group}${e.to}`}>
                    <EventLine e={e} group />
                  </li>
                ))}
              </ul>
            ) : (
              <p className="iii-cloud-desc cl-mch-foot">Autoscaling has not changed a replica count yet.</p>
            )}
            {events.data?.next_cursor && sizeUrl ? (
              <p className="iii-cloud-desc cl-mch-foot">
                {'Older events are in '}
                <a className="iii-cloud-linkbtn" href={sizeUrl} target="_blank" rel="noreferrer">
                  iii cloud
                  <NewTabHint />
                </a>
                .
              </p>
            ) : null}
          </cl.Panel>
        </>
      )}
      {dialog}
    </div>
  )
}

/** "From 1 to 0 replicas · replicas changed", with the group and when. */
function EventLine({ e, group }: { e: ScaleEvent; group?: boolean }) {
  return (
    <span className="cl-mch-event">
      <span className="cl-mch-sub">{ago(e.at)}</span>
      {group ? <span className="iii-cloud-mono">{e.group}</span> : null}
      <span>{`${e.from} → ${plural(e.to, 'replica')}`}</span>
      {/^replicas? changed$/i.test(e.reason) ? null : <span className="cl-mch-sub">{cap(e.reason)}</span>}
    </span>
  )
}
