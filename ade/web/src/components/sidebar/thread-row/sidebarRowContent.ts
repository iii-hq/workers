/**
 * From T3 Code (apps/web/src/components/sidebar/SidebarThreadRow.tsx at
 * 72387102edd: `itemNode`, for when an item is empty).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: T3 Code draws each item and asks what came out; the
 * windowed list has to know before the row is drawn, so this only answers it.
 */
import type { SidebarRowItemId } from '@/lib/sidebar-row-layout'
import type { SidebarRowContent } from './sidebarRowLines'
import { resolveThreadProviderStack } from './threadStatus'
import type { SidebarThreadRowProps } from './types'

/** The layout's items a row has something for: a line that holds nothing else folds away. */
export function sidebarRowContent(
  row: Pick<
    SidebarThreadRowProps,
    | 'thread'
    | 'project'
    | 'underProject'
    | 'providerEntryByInstanceId'
    | 'environmentLabel'
    | 'terminals'
    | 'pullRequestBadge'
    | 'issueBadge'
  >,
): SidebarRowContent {
  const { thread } = row
  // Its header names it already.
  const project = row.underProject ? null : row.project
  const provider = resolveThreadProviderStack(thread).at(-1) ?? ''
  const has: Partial<Record<SidebarRowItemId, unknown>> = {
    title: true,
    time: true,
    spacer: true,
    projectIcon: project,
    projectName: project,
    environment: row.environmentLabel,
    terminals: row.terminals,
    subagents: thread.runningSubagentCount > 0,
    pullRequest: row.pullRequestBadge,
    issues: row.issueBadge,
    agents: row.providerEntryByInstanceId.has(provider),
  }
  return new Set(
    (Object.keys(has) as SidebarRowItemId[]).filter((id) => has[id]),
  )
}
