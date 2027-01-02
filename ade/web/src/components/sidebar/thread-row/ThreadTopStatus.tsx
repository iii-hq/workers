/**
 * From T3 Code (apps/web/src/components/sidebar/SidebarThreadRow.tsx at
 * 72387102edd: the status label, its icon and the times).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's icons, tokens and ages, one clock hook for
 * T3's minute and second ticks, plain words.
 */
import {
  BellRing,
  CircleAlert,
  CircleCheck,
  CircleDashed,
  CircleDot,
  CircleHelp,
  FileText,
  Gauge,
  ShieldAlert,
} from '@iii-workers/icons'
import { useClockValue } from '@/hooks/use-clock-value'
import { ROW_STATUS_WORDS } from '@/lib/chat-row-status'
import { limitWaitRowWords } from '@/lib/limit-wait-words'
import { shortAge } from '@/lib/short-age'
import { cn } from '@/lib/utils'
import {
  formatWorkingDurationLabel,
  hasUnseenCompletion,
  resolveThreadListRowStatus,
  type SidebarThreadSummary,
  type ThreadListStatus,
} from './threadStatus'
import { UserAlertFilledIcon } from './UserAlertFilledIcon'

const TOP_STATUS_ICONS = {
  working: CircleDashed,
  waiting: CircleDot,
  input: CircleHelp,
  form: FileText,
  action: UserAlertFilledIcon,
  approval: ShieldAlert,
  // Not the sign of a failure: on one line nothing else tells the two apart.
  limited: Gauge,
  failed: CircleAlert,
  done: CircleCheck,
} as const

/** Subscribes to the clock itself, so only the label draws again. */
export function RelativeTimeLabel({ timestamp }: { timestamp: string }) {
  return useClockValue((now) => shortAge(Date.parse(timestamp), now))
}

/** Self-ticking, and drawn again only when the shown duration changes. */
function WorkingDurationLabel({ startedMs }: { startedMs: number }) {
  const label = useClockValue((now) =>
    formatWorkingDurationLabel(now - startedMs),
  )
  return <span className="tabular-nums">{label}</span>
}

function WorkingDuration({ startedAt }: { startedAt: string }) {
  const startedMs = Date.parse(startedAt)
  if (Number.isNaN(startedMs)) return null
  return <WorkingDurationLabel startedMs={startedMs} />
}

/** "Waits until 23:00", drawn again only when the words change. */
function CarriesOnLabel({ untilMs }: { untilMs: number }) {
  return useClockValue((now) => limitWaitRowWords(untilMs, { now }).short)
}

/** A thread's status as rows show it: label, icon and color. Null when there is nothing to show. */
function resolveThreadStatusPresentation(input: {
  readonly status: ThreadListStatus
  readonly unread: boolean
}) {
  switch (input.status) {
    case 'preparing':
    case 'working':
      return {
        label: input.status === 'preparing' ? 'Setting up' : 'Working',
        icon: 'working',
        className: 'text-accent-ink',
      } as const
    case 'waiting':
      return {
        label: 'Waiting',
        icon: 'waiting',
        className: 'text-ink-faint',
      } as const
    case 'approval':
      return {
        label: 'Approval',
        icon: 'approval',
        className: 'text-warn-strong',
      } as const
    case 'input':
    case 'form':
    case 'action':
      return {
        label: ROW_STATUS_WORDS[input.status],
        icon: input.status,
        className: 'text-person',
      } as const
    case 'limited':
      return {
        label: 'Limited',
        icon: 'limited',
        className: 'text-warn-strong',
      } as const
    case 'failed':
      return {
        label: 'Failed',
        icon: 'failed',
        className: 'text-alert-strong',
      } as const
    default:
      return input.unread
        ? ({
            label: 'Done',
            icon: 'done',
            className: 'text-ok-strong',
          } as const)
        : null
  }
}

/** Back from a snooze, for a row that has nothing stronger to say. */
export function WokeLabel({ iconOnly = false }: { iconOnly?: boolean }) {
  return (
    <span
      data-status="woke"
      className="inline-flex items-center gap-1 font-medium text-accent-ink"
    >
      <BellRing aria-hidden className="size-4 shrink-0" />
      <span className={iconOnly ? 'sr-only' : 'contents'}>Woke</span>
    </span>
  )
}

/** Resolves a thread row's status and top-right badge; null `topStatus` leaves the slot to time. */
export function resolveSidebarThreadStatus(thread: SidebarThreadSummary) {
  const isUnread = hasUnseenCompletion(thread)
  const status = resolveThreadListRowStatus(thread)
  return {
    status,
    topStatus: resolveThreadStatusPresentation({ status, unread: isUnread }),
    isUnread,
  }
}

export function ThreadTopStatusLabel({
  topStatus,
  status,
  thread,
  iconOnly = false,
}: {
  /** The word is for a screen reader and the row's hover card, where a name
   *  needs the room. */
  iconOnly?: boolean
  topStatus: NonNullable<
    ReturnType<typeof resolveSidebarThreadStatus>['topStatus']
  >
  status: ThreadListStatus
  thread: Pick<SidebarThreadSummary, 'latestRun' | 'runtime'>
}) {
  const Icon = TOP_STATUS_ICONS[topStatus.icon]
  const carriesOnAt = thread.runtime?.carriesOnAt
  const durationStart =
    status === 'preparing' || status === 'working'
      ? (thread.runtime?.activityStartedAt ?? null)
      : status === 'waiting'
        ? (thread.latestRun?.completedAt ?? null)
        : null
  return (
    <span
      data-status={status === 'ready' ? 'done' : status}
      title={iconOnly && !carriesOnAt ? topStatus.label : undefined}
      className={cn(
        'inline-flex items-center gap-1 font-medium',
        topStatus.className,
      )}
    >
      <Icon aria-hidden className="size-4 shrink-0" />
      <span className={iconOnly ? 'sr-only' : 'contents'}>
        {carriesOnAt ? (
          <CarriesOnLabel untilMs={Date.parse(carriesOnAt)} />
        ) : (
          topStatus.label
        )}
      </span>
      {durationStart !== null && !iconOnly ? (
        <span aria-hidden className="thread-row__duration">
          <WorkingDuration startedAt={durationStart} />
        </span>
      ) : null}
    </span>
  )
}
