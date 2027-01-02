/**
 * From T3 Code (apps/web/src/components/sidebar/SidebarThreadRow.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: a harness for a provider, the chat's folder, what the chat
 * does in a full sentence, when a used-up limit resets, its agent and its group. The lines iii has no data for yet
 * (branch, machine, host pressure) are left out.
 */
import {
  ArrowLeftRight,
  Bot,
  CircleAlert,
  Clock,
  FolderGit2,
  type IconComponent,
  Info,
  Layers,
} from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import { useClockValue } from '@/hooks/use-clock-value'
import { tildePath } from '@/lib/backend/projects'
import { LIMIT_HAS_RESET, limitResetLine } from '@/lib/claude-accounts-words'
import { textDirection } from '@/lib/text-direction'
import { cn } from '@/lib/utils'
import { SidebarProjectMark } from './SidebarProjectMark'
import {
  type SidebarProviderEntry,
  SidebarProviderStack,
} from './SidebarProviderStack'
import { ThreadHoverCard } from './ThreadHoverCard'
import type { SidebarThreadSummary } from './threadStatus'
import type { SidebarRowProject } from './types'

function Line({
  icon: Icon,
  className,
  wraps = false,
  children,
}: {
  icon: IconComponent
  className?: string
  /** A sentence rather than a name: it may take a few lines. */
  wraps?: boolean
  children: ReactNode
}) {
  return (
    <div
      className={cn(
        'flex min-w-0 gap-2',
        wraps ? 'items-start' : 'items-center',
        className,
      )}
    >
      <Icon aria-hidden className="size-4 shrink-0" />
      <div
        className={cn(
          'min-w-0 flex-1',
          wraps ? 'line-clamp-4 break-words' : 'truncate',
        )}
      >
        {children}
      </div>
    </div>
  )
}

/** "Resets 16:40", in the reader's time format, until it has. */
function LimitReset({ at }: { at: string }) {
  const resetsAtMs = Date.parse(at)
  return useClockValue((now) =>
    resetsAtMs <= now
      ? LIMIT_HAS_RESET
      : (limitResetLine(resetsAtMs, { now }) ?? ''),
  )
}

function Path({ path }: { path: string }) {
  return (
    <span className="flex min-w-0 font-mono">
      <MiddleTruncatePath path={tildePath(path)} title={path} keepMono />
    </span>
  )
}

export function SidebarThreadTooltip({
  thread,
  project,
  providerEntryByInstanceId,
  modelLabel,
  agentName,
  groupName,
  statusDetail,
  pullRequestList,
}: {
  thread: SidebarThreadSummary
  project: SidebarRowProject | null
  providerEntryByInstanceId: ReadonlyMap<string, SidebarProviderEntry>
  modelLabel?: string | null
  agentName?: string
  groupName?: string
  statusDetail?: string
  pullRequestList?: ReactNode
}) {
  const instanceId =
    thread.runtime?.providerInstanceId ?? thread.modelSelection.instanceId
  const providerEntry = providerEntryByInstanceId.get(instanceId)
  const previousProviderNames = thread.providerInstanceHistory
    .filter((id) => id !== instanceId)
    .map((id) => providerEntryByInstanceId.get(id)?.name ?? id)
  const running = [modelLabel, providerEntry?.name].filter(Boolean).join(' · ')
  return (
    <ThreadHoverCard title={thread.title} footer={pullRequestList}>
      {project ? (
        <div className="flex min-w-0 items-center gap-2">
          <SidebarProjectMark project={project} />
          <div className="min-w-0 truncate" dir={textDirection(project.name)}>
            {project.name}
          </div>
        </div>
      ) : null}
      {project?.path ? (
        <Line icon={FolderGit2}>
          <Path path={project.path} />
        </Line>
      ) : null}
      {groupName ? (
        <Line icon={Layers}>
          <span dir={textDirection(groupName)}>{groupName}</span>
        </Line>
      ) : null}
      {running ? (
        <div className="flex min-w-0 items-center gap-2">
          {providerEntry ? (
            <SidebarProviderStack
              thread={{ ...thread, providerInstanceHistory: [] }}
              providerEntryByInstanceId={providerEntryByInstanceId}
            />
          ) : null}
          <div className="min-w-0 truncate">{running}</div>
        </div>
      ) : null}
      {agentName ? <Line icon={Bot}>{agentName}</Line> : null}
      {previousProviderNames.length > 0 ? (
        <Line icon={ArrowLeftRight}>
          Handed off from {previousProviderNames.join(', ')}
        </Line>
      ) : null}
      {statusDetail ? (
        <Line
          wraps
          icon={thread.runtime?.lastError ? CircleAlert : Info}
          className={
            thread.runtime?.lastError
              ? thread.runtime.lastErrorClass === 'usage_limit'
                ? 'text-warn-strong'
                : 'text-alert-strong'
              : undefined
          }
        >
          {statusDetail}
        </Line>
      ) : null}
      {thread.runtime?.limitResetsAt ? (
        <Line icon={Clock}>
          <LimitReset at={thread.runtime.limitResetsAt} />
        </Line>
      ) : null}
    </ThreadHoverCard>
  )
}
