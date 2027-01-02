/**
 * From T3 Code (apps/web/src/components/chat/AgentElapsed.tsx,
 * apps/web/src/lib/tickTextContent.ts and `deriveSubagentElapsedMs` of
 * packages/shared/src/orchestrationTiming.ts at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: milliseconds for ISO times, and a timer of its own for
 * T3's shared clock.
 */
import type { ThreadShell } from './threadRelationships'

function formatElapsedSeconds(totalSeconds: number): string {
  const seconds = Math.max(0, Math.floor(totalSeconds))
  const minutes = Math.floor(seconds / 60)
  if (minutes === 0) return `${seconds}s`
  const hours = Math.floor(minutes / 60)
  if (hours === 0)
    return `${minutes}m ${String(seconds % 60).padStart(2, '0')}s`
  return `${hours}h ${String(minutes % 60).padStart(2, '0')}m`
}

function formatCompactElapsedSeconds(totalSeconds: number): string {
  const seconds = Math.max(0, Math.floor(totalSeconds))
  if (seconds < 60) return `${seconds}s`
  const minutes = Math.floor(seconds / 60)
  if (minutes < 60) return `${minutes}m`
  if (minutes >= 600) return `${Math.floor(minutes / 60)}h`
  return formatElapsedSeconds(seconds)
}

type Timing = Pick<ThreadShell, 'status' | 'startedAt' | 'completedAt'>

const isWorkActive = (status: string) =>
  status === 'running' || status === 'pending' || status === 'waiting'

/** Null when it cannot be said: a start or an end nobody recorded. */
export function deriveSubagentElapsedMs(
  { status, startedAt, completedAt }: Timing,
  nowMs: number,
): number | null {
  if (startedAt === null) return null
  const end = isWorkActive(status) ? nowMs : completedAt
  return end === null ? null : Math.max(0, end - startedAt)
}

/**
 * Ref callback that writes the formatted time into a node and, while `live`,
 * rewrites it every second. Running timers update through the DOM, so a
 * ticking label never renders the list around it.
 */
function tickTextContent(format: (nowMs: number) => string, live: boolean) {
  return (node: HTMLElement | null) => {
    if (!node) return
    const write = () => {
      const text = format(Date.now())
      if (node.textContent !== text) node.textContent = text
    }
    write()
    if (!live) return
    const timer = window.setInterval(() => {
      if (!node.ownerDocument.hidden) write()
    }, 1_000)
    return () => window.clearInterval(timer)
  }
}

export function AgentElapsed({
  agent,
  compact = false,
}: {
  agent: Timing
  compact?: boolean
}) {
  const format = compact ? formatCompactElapsedSeconds : formatElapsedSeconds
  if (deriveSubagentElapsedMs(agent, 0) === null) return null
  return (
    <span
      ref={tickTextContent((nowMs) => {
        const elapsedMs = deriveSubagentElapsedMs(agent, nowMs)
        return elapsedMs === null ? '' : format(elapsedMs / 1000)
      }, isWorkActive(agent.status))}
      className="tabular-nums"
    />
  )
}
