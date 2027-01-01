/**
 * How far a folder is that a worker makes for a chat, such as its git
 * worktree: the steps, in order, as the worker tells them. The worker names
 * its steps, so a new one shows without a change here.
 *
 * Adapted from T3 Code (packages/contracts/src/worktreeSetup.ts), Copyright
 * (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 */
export type SetupStepStatus =
  | 'pending'
  | 'running'
  | 'done'
  | 'skipped'
  | 'warning'
  | 'failed'
export type SetupPhase = 'running' | 'done' | 'failed' | 'cancelled'

export interface SetupStep {
  id: string
  label: string
  status: SetupStepStatus
  startedAt?: number
  endedAt?: number
  /** Of this step, 0 to 100. */
  percent?: number
  /** A few words beside it: a branch, or why it was skipped. */
  detail?: string
  /** The last lines of what it printed. */
  tail?: string[]
}

export interface FolderSetup {
  id: string
  /** Goes up with every change; an older one is never shown over a newer. */
  revision: number
  phase: SetupPhase
  startedAt: number
  endedAt?: number
  branch?: string
  base?: string
  path?: string
  steps: SetupStep[]
  error?: string
}

const STATUSES: ReadonlySet<unknown> = new Set<SetupStepStatus>([
  'pending',
  'running',
  'done',
  'skipped',
  'warning',
  'failed',
])
const PHASES: ReadonlySet<unknown> = new Set<SetupPhase>([
  'running',
  'done',
  'failed',
  'cancelled',
])

type Wire = Record<string, unknown>
const record = (raw: unknown): Wire | null =>
  raw && typeof raw === 'object' && !Array.isArray(raw) ? (raw as Wire) : null
const text = (value: unknown) =>
  typeof value === 'string' && value.trim() ? value : undefined
const number = (value: unknown) =>
  typeof value === 'number' && Number.isFinite(value) ? value : undefined

function parseStep(raw: unknown): SetupStep[] {
  const wire = record(raw)
  const id = text(wire?.id)
  if (!wire || !id || !STATUSES.has(wire.status)) return []
  const percent = number(wire.percent)
  return [
    {
      id,
      label: text(wire.label) ?? id,
      status: wire.status as SetupStepStatus,
      startedAt: number(wire.started_at_ms),
      endedAt: number(wire.ended_at_ms),
      percent:
        percent === undefined
          ? undefined
          : Math.min(100, Math.max(0, Math.floor(percent))),
      detail: text(wire.detail),
      tail: Array.isArray(wire.tail)
        ? wire.tail.filter((line) => typeof line === 'string')
        : undefined,
    },
  ]
}

/** What a worker says about it, or null when it says nothing usable. */
export function parseFolderSetup(raw: unknown): FolderSetup | null {
  const wire = record(raw)
  const id = text(wire?.id)
  const startedAt = number(wire?.started_at_ms)
  if (!wire || !id || startedAt === undefined || !PHASES.has(wire.phase))
    return null
  return {
    id,
    revision: number(wire.revision) ?? 0,
    phase: wire.phase as SetupPhase,
    startedAt,
    endedAt: number(wire.ended_at_ms),
    branch: text(wire.branch),
    base: text(wire.base),
    path: text(wire.path),
    steps: Array.isArray(wire.steps) ? wire.steps.flatMap(parseStep) : [],
    error: text(wire.error),
  }
}

/** The newer one of two: news can arrive out of order. */
export function newerSetup(
  held: FolderSetup | null,
  next: FolderSetup,
): FolderSetup {
  return held && held.id === next.id && held.revision > next.revision
    ? held
    : next
}
