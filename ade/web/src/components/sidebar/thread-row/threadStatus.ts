/**
 * From T3 Code (packages/client-runtime/src/state/threadStatus.ts, and the
 * provider stack and working time of state/models.ts, `hasUnseenRunFailure` of
 * state/threadSettled.ts and `resolveThreadActivityTimestamp` of
 * state/threadSort.ts, at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the thread holds only the fields a row reads
 * (`conversation-thread.ts` fills them), so a row has no connection of its own,
 * no guest messages and no background tasks. Words are plain English.
 */

export type ThreadListStatus =
  | 'approval'
  | 'input'
  | 'form'
  | 'action'
  | 'preparing'
  | 'working'
  | 'waiting'
  | 'failed'
  | 'limited'
  | 'ready'

export interface ThreadRuntimeSummary {
  readonly status:
    | 'preparing'
    | 'queued'
    | 'starting'
    | 'running'
    | 'waiting'
    | 'idle'
    | 'failed'
    | 'completed'
  /** The harness that runs the thread now. */
  readonly providerInstanceId: string
  /** When the current work began (ISO); null when nobody can say. */
  readonly activityStartedAt: string | null
  readonly lastError: string | null
  readonly lastErrorClass: 'usage_limit' | null
  /** When a used-up limit resets (ISO), when the provider said it. */
  readonly limitResetsAt?: string | null
  /** When it goes on by itself (ISO), for one that waits for its limit. */
  readonly carriesOnAt?: string | null
}

interface ThreadRunSummary {
  readonly status:
    | 'running'
    | 'completed'
    | 'interrupted'
    | 'cancelled'
    | 'failed'
  readonly completedAt: string | null
}

/** What a row knows of its thread. Times are ISO strings. */
export interface SidebarThreadSummary {
  readonly id: string
  readonly title: string
  /** Every harness that ran the thread, the last one at the end. */
  readonly providerInstanceHistory: ReadonlyArray<string>
  readonly modelSelection: {
    readonly instanceId: string
    readonly model: string | null
  }
  readonly runtime: ThreadRuntimeSummary | null
  readonly latestRun: ThreadRunSummary | null
  readonly updatedAt: string
  readonly lastVisitedAt: string | null
  readonly hasPendingApprovals: boolean
  readonly hasPendingUserInput: boolean
  readonly hasPendingForm: boolean
  /** The agent waits on work only the user can finish. */
  readonly hasPendingUserAction: boolean
  /** Its turn is open, but only waits for another thread or call. */
  readonly blockedOnThreadWait: boolean
  readonly runningSubagentCount: number
}

export function hasUnseenCompletion(
  thread: Pick<SidebarThreadSummary, 'latestRun' | 'lastVisitedAt'>,
): boolean {
  const completedAt = thread.latestRun?.completedAt
  if (!completedAt) return false
  if (
    thread.latestRun?.status === 'interrupted' ||
    thread.latestRun?.status === 'cancelled'
  ) {
    return false
  }
  const completedAtMs = Date.parse(completedAt)
  if (Number.isNaN(completedAtMs)) return false
  if (!thread.lastVisitedAt) return false
  const lastVisitedAtMs = Date.parse(thread.lastVisitedAt)
  if (Number.isNaN(lastVisitedAtMs)) return true
  return completedAtMs > lastVisitedAtMs
}

function hasUnseenRunFailure(
  thread: Pick<SidebarThreadSummary, 'latestRun' | 'lastVisitedAt'>,
): boolean {
  const run = thread.latestRun
  if (run?.status !== 'failed') return false
  if (!thread.lastVisitedAt) return true
  const failedAtMs = Date.parse(run.completedAt ?? '')
  const lastVisitedAtMs = Date.parse(thread.lastVisitedAt)
  if (Number.isNaN(failedAtMs) || Number.isNaN(lastVisitedAtMs)) return true
  return failedAtMs > lastVisitedAtMs
}

export function resolveThreadListStatus(
  thread: Pick<
    SidebarThreadSummary,
    | 'hasPendingApprovals'
    | 'hasPendingUserInput'
    | 'hasPendingForm'
    | 'hasPendingUserAction'
    | 'blockedOnThreadWait'
    | 'runtime'
  >,
): ThreadListStatus {
  if (thread.hasPendingApprovals) return 'approval'
  if (thread.hasPendingForm) return 'form'
  if (thread.hasPendingUserInput) return 'input'
  if (thread.hasPendingUserAction) return 'action'
  if (thread.runtime?.status === 'running' && thread.blockedOnThreadWait) {
    return 'waiting'
  }
  if (thread.runtime?.status === 'preparing') {
    return 'preparing'
  }
  if (
    thread.runtime !== null &&
    ['queued', 'starting', 'running', 'waiting'].includes(thread.runtime.status)
  ) {
    return 'working'
  }
  if (thread.runtime?.status === 'idle') {
    return 'waiting'
  }
  if (thread.runtime?.status === 'failed') {
    return thread.runtime.lastErrorClass === 'usage_limit'
      ? 'limited'
      : 'failed'
  }
  return 'ready'
}

/** Row status: a failure the user has already opened settles to ready, like Done. */
export function resolveThreadListRowStatus(
  thread: SidebarThreadSummary,
): ThreadListStatus {
  const status = resolveThreadListStatus(thread)
  // A runtime failure without a failed run has nothing to date it, so it stays.
  if (status !== 'failed' || thread.latestRun?.status !== 'failed')
    return status
  return hasUnseenRunFailure(thread) ? status : 'ready'
}

/** Whether a row steps back visually: it is busy, or it is read and has nothing
 *  new. One that waits for the person never does. */
export function shouldRecedeThreadListRow(input: {
  readonly status: ThreadListStatus
  readonly isUnread: boolean
  readonly isActive: boolean
}): boolean {
  if (
    input.isActive ||
    input.status === 'input' ||
    input.status === 'form' ||
    input.status === 'action' ||
    input.status === 'approval'
  ) {
    return false
  }
  if (
    input.status === 'preparing' ||
    input.status === 'working' ||
    input.status === 'waiting'
  ) {
    return true
  }
  return input.status === 'ready' && !input.isUnread
}

const THREAD_PROVIDER_STACK_LIMIT = 3

export function resolveThreadProviderStack(
  thread: Pick<
    SidebarThreadSummary,
    'providerInstanceHistory' | 'modelSelection' | 'runtime'
  >,
): ReadonlyArray<string> {
  const current =
    thread.runtime?.providerInstanceId ?? thread.modelSelection.instanceId
  const previous = thread.providerInstanceHistory.filter(
    (instanceId) => instanceId !== current,
  )
  return [...previous.slice(-(THREAD_PROVIDER_STACK_LIMIT - 1)), current]
}

export function resolveThreadActivityTimestamp(
  thread: Pick<SidebarThreadSummary, 'latestRun' | 'updatedAt'>,
): string {
  return thread.latestRun?.completedAt ?? thread.updatedAt
}

export function formatWorkingDurationLabel(elapsedMs: number): string {
  const seconds = Number.isFinite(elapsedMs)
    ? Math.max(0, Math.floor(elapsedMs / 1000))
    : 0
  if (seconds < 60) return `${seconds}s`
  const minutes = Math.floor(seconds / 60)
  if (minutes < 60) return `${minutes}m`
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`
}
