import type { ReactNode } from 'react'
import { PrivateText } from '@/components/ui/PrivateText'
import {
  safeParseRequest,
  safeParseResponse,
  type WorkerSummary,
  type WorkersListRequest,
  workersListRequestSchema,
  workersListResponseSchema,
} from './parsers'
import { FilterChip, ListHeader } from './shared'

interface WorkersListViewProps {
  input: unknown
  output: unknown
  running?: boolean
}

export function WorkersListView({
  input,
  output,
  running,
}: WorkersListViewProps) {
  const req = safeParseRequest(workersListRequestSchema, input)

  if (running) {
    return (
      <div className="border-t border-border">
        <ListHeader
          count={0}
          noun="workers"
          tone="default"
          filters={<RequestFilters req={req ?? undefined} />}
        />
        <div className="px-3 py-3 font-mono text-body text-ink-ghost animate-pulse">
          · listing workers
        </div>
      </div>
    )
  }

  const resp = safeParseResponse(workersListResponseSchema, output)
  if (!resp) return null

  return (
    <div className="border-t border-border">
      <ListHeader
        count={resp.workers.length}
        noun="workers"
        filters={<RequestFilters req={req ?? undefined} />}
      />
      {resp.workers.length === 0 ? (
        <div className="px-3 py-4 font-mono text-body text-ink-ghost">
          · no workers connected
        </div>
      ) : (
        <ul className="divide-y divide-border">
          {resp.workers.map((w) => (
            <WorkerRow key={w.id} worker={w} />
          ))}
        </ul>
      )}
    </div>
  )
}

function WorkerRow({ worker }: { worker: WorkerSummary }) {
  return (
    <li className="px-3 py-2 flex flex-col gap-1">
      <div className="flex items-baseline gap-2 flex-wrap">
        <span className="font-mono text-body text-accent-ink break-all">
          {worker.name ?? worker.id}
        </span>
        <StatusBadge status={worker.status} />
        {worker.runtime ? (
          <SmallChip>
            <span className="iii-ui-eyebrow">runtime</span>
            <span className="ml-1 text-ink">{worker.runtime}</span>
          </SmallChip>
        ) : null}
        {worker.os ? (
          <SmallChip>
            <span className="iii-ui-eyebrow">os</span>
            <span className="ml-1 text-ink">{worker.os}</span>
          </SmallChip>
        ) : null}
        {worker.isolation ? (
          <SmallChip>
            <span className="iii-ui-eyebrow">isolation</span>
            <span className="ml-1 text-ink">{worker.isolation}</span>
          </SmallChip>
        ) : null}
      </div>
      <div className="flex items-baseline gap-2 flex-wrap font-mono text-meta text-ink-faint">
        <span title={worker.id}>id: {shortenId(worker.id)}</span>
        {worker.version ? <span>· v{worker.version}</span> : null}
        <span>
          · <span className="tabular-nums">{worker.function_count}</span>{' '}
          {worker.function_count === 1 ? 'fn' : 'fns'}
        </span>
        {worker.active_invocations > 0 ? (
          <span className="text-accent-ink">
            · <span className="tabular-nums">{worker.active_invocations}</span>{' '}
            active
          </span>
        ) : null}
        {worker.ip_address ? (
          <span className="inline-flex items-baseline gap-1">
            · <PrivateText value={worker.ip_address} what="IP address" />
          </span>
        ) : null}
        <span>· {formatConnectedFor(worker.connected_at_ms)}</span>
      </div>
      {worker.description ? (
        <div className="font-mono text-xs text-ink-faint leading-[1.55]">
          {worker.description}
        </div>
      ) : null}
    </li>
  )
}

function StatusBadge({ status }: { status: string }) {
  const variant = statusToVariant(status)
  return (
    <span className={`font-mono text-meta rounded-sm px-1.5 py-0.5 ${variant}`}>
      {status}
    </span>
  )
}

function statusToVariant(status: string): string {
  const s = status.toLowerCase()
  if (s === 'connected' || s === 'active' || s === 'ready') {
    return 'bg-accent-muted text-accent-ink'
  }
  if (s === 'disconnected' || s === 'stopped' || s === 'down') {
    return 'bg-paper-2 text-ink-faint'
  }
  return 'bg-warn-muted text-warn'
}

function SmallChip({ children }: { children: ReactNode }) {
  return (
    <span className="font-mono text-meta rounded-sm bg-paper-2 px-1.5 py-0.5">
      {children}
    </span>
  )
}

function shortenId(id: string): string {
  if (id.length <= 14) return id
  return `${id.slice(0, 8)}…${id.slice(-4)}`
}

function formatConnectedFor(connectedAtMs: number): string {
  const now = Date.now()
  const ms = Math.max(0, now - connectedAtMs)
  if (ms < 60_000) return `${Math.floor(ms / 1000)}s up`
  if (ms < 3_600_000) return `${Math.floor(ms / 60_000)}m up`
  if (ms < 86_400_000) return `${Math.floor(ms / 3_600_000)}h up`
  return `${Math.floor(ms / 86_400_000)}d up`
}

function RequestFilters({ req }: { req?: WorkersListRequest }) {
  if (!req) return null
  const chips: ReactNode[] = []
  if (req.runtime) {
    chips.push(<FilterChip key="runtime" label="runtime" value={req.runtime} />)
  }
  if (req.status) {
    chips.push(<FilterChip key="status" label="status" value={req.status} />)
  }
  if (req.search) {
    chips.push(<FilterChip key="search" label="search" value={req.search} />)
  }
  return chips.length > 0 ? chips : null
}
