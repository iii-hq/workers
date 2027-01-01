import {
  CircleCheck,
  CircleDot,
  CirclePause,
  LoaderCircle,
} from '@iii-workers/icons'
import { useState } from 'react'
import { cn } from '@/lib/utils'
import { WorkTrayRow } from '../background/WorkTray'
import {
  type Checklist,
  type ChecklistGroup,
  type ChecklistItem,
  type ChecklistState,
  checklistProgress,
  checklistShown,
} from './checklist'

// viewport: phone chrome — the list is read at 16px on a phone, where it is a
// sheet; see viewport-breakpoint-conformance.test.ts.

const SPIN = 'animate-spin motion-reduce:animate-none'

const STATUS_TEXT: Record<ChecklistItem['status'], string> = {
  completed: 'Completed',
  in_progress: 'In progress',
  pending: 'Pending',
}

function ItemIcon({
  status,
  running,
}: {
  status: ChecklistItem['status']
  running: boolean
}) {
  if (status === 'completed')
    return (
      <CircleCheck aria-hidden="true" className="size-4 shrink-0 text-ok" />
    )
  if (status === 'pending')
    return (
      // The set's circle is filled, which reads as done.
      <span
        aria-hidden="true"
        className="size-4 shrink-0 rounded-full border border-ink-faint"
      />
    )
  return running ? (
    <LoaderCircle aria-hidden="true" className={cn('size-4 shrink-0', SPIN)} />
  ) : (
    <CircleDot aria-hidden="true" className="size-4 shrink-0" />
  )
}

/**
 * A list's steps under their group names (name and `done/total`). Only the
 * current step's detail shows unless `allDetails`.
 */
export function ChecklistGroups({
  groups,
  running,
  allDetails = false,
}: {
  groups: ChecklistGroup[]
  running: boolean
  allDetails?: boolean
}) {
  return groups.map((group) => (
    <div key={group.name ?? ''} className="mt-1 first:mt-0">
      {group.name ? (
        <div className="flex items-center justify-between gap-2 px-2 pt-1.5 pb-1">
          <span className="min-w-0 text-body font-medium break-words text-ink-faint">
            {group.name}
          </span>
          <span className="shrink-0 font-geist-mono text-xs text-ink-faint tabular-nums">
            {group.completed}/{group.total}
          </span>
        </div>
      ) : null}
      <ul
        // biome-ignore lint/a11y/noRedundantRoles: VoiceOver drops list semantics under list-style none
        role="list"
        aria-label={group.name}
        className="flex flex-col gap-0.5"
      >
        {group.items.map((item, i) => {
          const now = item.status === 'in_progress'
          return (
            <li
              // biome-ignore lint/suspicious/noArrayIndexKey: labels may repeat and the list is replaced whole
              key={i}
              aria-current={now ? 'step' : undefined}
              className={cn(
                'flex gap-2.5 rounded-lg px-2 py-1.5 text-sm max-sm:py-2 max-sm:text-base',
                now && 'bg-surface-selected',
              )}
            >
              <span className="flex h-5 items-center max-sm:h-6">
                <ItemIcon status={item.status} running={running} />
              </span>
              <span className="sr-only">{STATUS_TEXT[item.status]}</span>
              <div className="min-w-0 flex-1 break-words">
                <div
                  className={now ? 'font-medium text-ink' : 'text-ink-faint'}
                >
                  {item.label}
                </div>
                {(now || allDetails) && item.detail ? (
                  <div className="text-body text-ink-faint">{item.detail}</div>
                ) : null}
              </div>
            </li>
          )
        })}
      </ul>
    </div>
  ))
}

/**
 * What a screen reader hears as the list moves: the strip is not announced
 * by itself, and it leaves the page once the list is done.
 */
export function ChecklistStatus({ lists }: { lists: ChecklistState }) {
  const { list, finished } = lists
  const open = checklistShown(list)
  const newest = finished[0]?.finishedAt ?? 0
  // The newest finished list while a step was open: a newer one, once no step is, is this list done. A cleared list adds none, and a read that lost the finished ones holds none newer.
  const [whileOpen, setWhileOpen] = useState<number | null>(null)
  if (open && whileOpen !== newest) setWhileOpen(newest)
  let text = ''
  if (open) {
    const { total, completed, current } = checklistProgress(list)
    text = `Checklist: ${completed} of ${total} completed${current ? `. ${current.label}` : ''}`
  } else if (whileOpen !== null && newest > whileOpen) {
    text = 'Checklist completed'
  }
  return (
    <span role="status" className="sr-only">
      {text}
    </span>
  )
}

/**
 * The agent's execution list (`harness::todo`) while a step is open, as a row
 * of the tray behind the composer: the step it is on and where the work
 * stands, the whole list on demand.
 */
export function ChecklistDock({
  list,
  running,
  defaultOpen = false,
}: {
  list: Checklist
  running: boolean
  defaultOpen?: boolean
}) {
  const { total, completed, current, groups } = checklistProgress(list)
  return (
    <WorkTrayRow
      data-checklist-row=""
      icon={
        running ? (
          <LoaderCircle className={cn('size-4', SPIN)} />
        ) : (
          <CirclePause className="size-4" />
        )
      }
      label={`Checklist: ${completed} of ${total} completed${current ? `. ${current.label}` : ''}. Show it`}
      title="Checklist"
      subtitle={`${completed} of ${total} done`}
      defaultOpen={defaultOpen}
      trailing={
        <span
          aria-hidden
          className="shrink-0 font-geist-mono text-body text-ink-faint tabular-nums"
        >
          {completed} of {total}
        </span>
      }
      list={() => <ChecklistGroups groups={groups} running={running} />}
    >
      {current?.label}
    </WorkTrayRow>
  )
}
