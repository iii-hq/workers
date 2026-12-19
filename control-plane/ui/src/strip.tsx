import { Chip, Skeleton, StatusDot, Toolbar } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { Info } from '@iii-workers/icons'
import type { StripView } from './model'
import { MemBar, Slots, Sparkline } from './ui'

/** The machine strip on top of every view: health, CPU, memory, agents, cost today. */
export function MachineStrip({ view, cpu, loading }: { view: StripView; cpu: number[]; loading: boolean }) {
  if (loading) {
    return (
      <Toolbar className="cp-ui-strip" aria-label="Loading this machine's numbers" role="status">
        <span className="cp-ui-mi">
          <Skeleton className="cp-ui-sk is-dot" />
          <Skeleton className="cp-ui-sk" style={{ width: 52 }} />
        </span>
        <span className="cp-ui-mi">
          <span className="cp-ui-k">CPU</span>
          <Skeleton className="cp-ui-sk" style={{ width: 44 }} />
        </span>
        <span className="cp-ui-mi">
          <span className="cp-ui-k">Memory</span>
          <Skeleton className="cp-ui-sk" style={{ width: 96 }} />
        </span>
        <span className="cp-ui-mi">
          <span className="cp-ui-k">Agents</span>
          <Skeleton className="cp-ui-sk" style={{ width: 30 }} />
        </span>
      </Toolbar>
    )
  }
  const tone = view.tone === 'ok' ? 'ok' : view.tone === 'warn' ? 'warn' : 'ghost'
  return (
    <Toolbar className="cp-ui-strip" aria-label="This machine">
      <span className="cp-ui-mi">
        <StatusDot tone={tone} />
        <span>{view.label}</span>
      </span>
      <span className="cp-ui-mi">
        <span className="cp-ui-k">CPU</span>
        <Sparkline values={cpu} label="CPU over the readings since you opened this page" />
        <span className="cp-ui-v">{view.cpu != null ? `${Math.round(view.cpu)}%` : '—'}</span>
      </span>
      <span className="cp-ui-mi">
        <span className="cp-ui-k">Memory</span>
        <MemBar fraction={view.memoryFraction} warn={view.pressure} />
        <span className="cp-ui-v">
          {view.memoryUsed != null && view.memoryTotal != null
            ? `${formatBytes(view.memoryUsed)} of ${formatBytes(view.memoryTotal)}`
            : '—'}
        </span>
      </span>
      <span className="cp-ui-mi">
        <span className="cp-ui-k">Agents</span>
        <Slots count={view.agents} />
        <span className="cp-ui-v">{view.agents}</span>
      </span>
      {view.cost && (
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
