import { Chip, Skeleton, StatusDot, Toolbar } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { ArrowDown, Gauge, Info, LoaderCircle } from '@iii-workers/icons'
import { type ReactNode, useEffect } from 'react'
import { CoreRuler } from './coreruler'
import type { HeavyChip } from './heavy'
import { Button } from './held'
import type { StripView } from './model'
import type { Heavy } from './types'
import { MemBar, Slots } from './ui'

/** How long the strip says what it stopped before it goes back to the machine's health. */
const STOPPED_MS = 12_000

export interface MachineStripProps {
  view: StripView
  /** Each core's own load, when the system worker says it. */
  perCore: readonly number[] | null
  /** What is heavy now, in one chip. */
  heavy: HeavyChip | null
  /** The question about the heavy thing, in the place of the numbers. */
  line: ReactNode | null
  /** The name of what is stopping, or of what just stopped. */
  stopping: string | null
  stopped: { headline: string; clear: () => void } | null
  /** Work is ordered by CPU. */
  sorted: boolean
  loading: boolean
  phone: boolean
  /** What it says is from before: grey, and nothing in it answers a click. */
  old: boolean
  onSort: () => void
  onShow: (sort: 'cpu' | 'memory') => void
  onStop: (heavy: Heavy) => void
  onOpenHistory: () => void
}

/** The machine strip on top of every view: what is heavy or its health, then CPU in cores, memory, agents and cost. */
export function MachineStrip({ view, perCore, heavy, line, stopping, stopped, sorted, loading, phone, old, onSort, onShow, onStop, onOpenHistory }: MachineStripProps) {
  const clear = stopped?.clear
  useEffect(() => {
    if (!clear) return
    const timer = setTimeout(clear, STOPPED_MS)
    return () => clearTimeout(timer)
  }, [clear])
  const cls = `cp-ui-strip ${phone ? 'is-narrow' : ''} ${old ? 'is-old' : ''}`
  if (loading) {
    return (
      <Toolbar className={cls} aria-label="Loading this machine's numbers" role="status">
        <span className="cp-ui-mi">
          <Skeleton className="cp-ui-sk is-dot" />
          <Skeleton className="cp-ui-sk" style={{ width: 52 }} />
        </span>
        <span className="cp-ui-mi">
          <span className="cp-ui-k">CPU</span>
          <Skeleton className="cp-ui-sk" style={{ width: 64 }} />
        </span>
        <span className="cp-ui-mi">
          <span className="cp-ui-k">Memory</span>
          <Skeleton className="cp-ui-sk" style={{ width: 96 }} />
        </span>
        {!phone && (
          <span className="cp-ui-mi">
            <span className="cp-ui-k">Agents</span>
            <Skeleton className="cp-ui-sk" style={{ width: 30 }} />
          </span>
        )}
      </Toolbar>
    )
  }
  if (line)
    return (
      <Toolbar className={cls} aria-label="This machine">
        {line}
      </Toolbar>
    )
  const hot = stopping ? (
    <span className="cp-hot" role="status">
      <LoaderCircle size={16} className="iii-ui-spin" />
      <b>Stopping {stopping}</b>
    </span>
  ) : heavy && !stopped ? (
    <span className="cp-hot">
      <Gauge size={16} aria-hidden="true" />
      <b>{heavy.title}</b>
      <span className="cp-hot-n">{heavy.amount}</span>
      <Button acts={heavy.stop != null} size={phone ? 'lg' : 'sm'} variant="primary" onClick={() => (heavy.stop ? onStop(heavy.stop) : onShow(heavy.sort))}>
        {heavy.stop ? 'Stop' : 'Show'}
      </Button>
    </span>
  ) : null
  // On a phone what is heavy takes the strip: it is what matters now, and the numbers are one tap away.
  if (hot && phone)
    return (
      <Toolbar className={`${cls} is-hot`} aria-label="This machine">
        {hot}
      </Toolbar>
    )
  const byCpu = heavy?.sort === 'cpu'
  const cpu = view.cores != null && view.cpuCount ? `${view.cores.toFixed(1)}${phone ? '' : ` of ${view.cpuCount} cores`}` : '—'
  return (
    <Toolbar className={cls} aria-label="This machine">
      {hot ??
        (stopped ? (
          <span className="cp-ui-mi" role="status">
            <StatusDot tone="ok" />
            <span>{stopped.headline}</span>
            {!phone && (
              <Button size="sm" variant="ghost" onClick={onOpenHistory}>
                Open History
              </Button>
            )}
          </span>
        ) : (
          <span className="cp-ui-mi">
            <StatusDot tone={old ? 'ghost' : view.tone} />
            <span>{old ? 'Not answering' : view.label}</span>
          </span>
        ))}
      <button type="button" className="cp-ui-mi cp-ui-mib" aria-pressed={sorted} aria-label={`CPU ${view.cores != null && view.cpuCount ? `${view.cores.toFixed(1)} of ${view.cpuCount} cores` : 'not measured'}. Sort Work by CPU`} onClick={onSort}>
        <span className="cp-ui-k">CPU</span>
        <CoreRuler cores={view.cores} cpuCount={view.cpuCount} perCore={perCore} size="md" warn={byCpu ? 'hot' : false} />
        <span className="cp-ui-v">{cpu}</span>
        {sorted && <ArrowDown size={16} aria-hidden="true" />}
      </button>
      <span className="cp-ui-mi">
        <span className="cp-ui-k">Memory</span>
        <MemBar fraction={view.memoryFraction} warn={view.pressure || heavy?.sort === 'memory'} />
        <span className="cp-ui-v">
          {view.memoryUsed != null && view.memoryTotal != null ? `${formatBytes(view.memoryUsed)}${phone ? '' : ` of ${formatBytes(view.memoryTotal)}`}` : '—'}
        </span>
      </span>
      {!phone && (
        <span className="cp-ui-mi">
          <span className="cp-ui-k">Agents</span>
          <Slots count={view.agents ?? 0} working={view.agentsWorking} />
          <span className="cp-ui-v">{view.agents ?? '—'}</span>
        </span>
      )}
      {!phone && view.cost && (
        <span className="cp-ui-mi">
          <span className="cp-ui-k">Cost today</span>
          <span className="cp-ui-v">{view.cost}</span>
        </span>
      )}
      {view.needsSystemWorker && (
        <Chip>
          <Info size={16} />
          CPU and memory need the system worker
        </Chip>
      )}
    </Toolbar>
  )
}
