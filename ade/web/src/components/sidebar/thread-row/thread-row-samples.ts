import { DEFAULT_SIDEBAR_ROW_LAYOUT } from '@/lib/sidebar-row-layout'
import type { SidebarThreadSummary } from './threadStatus'
import type { SidebarThreadRowProps } from './types'

/* A thread and its row, for the tests of the row's parts. */

export const NOW = 1_700_000_000_000
export const MIN = 60_000
export const iso = (ms: number) => new Date(ms).toISOString()

export const sample = (
  extra: Partial<SidebarThreadSummary> = {},
): SidebarThreadSummary => ({
  id: 't1',
  title: 'Port the parser',
  providerInstanceHistory: [],
  modelSelection: { instanceId: 'codex', model: null },
  runtime: null,
  latestRun: null,
  updatedAt: iso(NOW - 5 * MIN),
  lastVisitedAt: null,
  hasPendingApprovals: false,
  hasPendingUserInput: false,
  hasPendingForm: false,
  hasPendingUserAction: false,
  blockedOnThreadWait: false,
  runningSubagentCount: 0,
  ...extra,
})
export const runtime = (
  status: 'running' | 'idle' | 'failed',
  startedMs: number | null = null,
) => ({
  status,
  providerInstanceId: 'codex',
  activityStartedAt: startedMs === null ? null : iso(startedMs),
  lastError: null,
  lastErrorClass: null,
})
const entries = new Map(
  ['codex', 'acp-claude', 'cursor', 'opencode'].map((id) => [
    id,
    { id, name: id },
  ]),
)
export const base: SidebarThreadRowProps = {
  thread: sample(),
  variant: 'card',
  layout: DEFAULT_SIDEBAR_ROW_LAYOUT,
  project: { name: 'acme-web', color: 'teal' },
  providerEntryByInstanceId: entries,
}
