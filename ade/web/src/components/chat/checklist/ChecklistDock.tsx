import {
  ChevronDown,
  Circle,
  CircleCheck,
  CircleDot,
  CirclePause,
  LoaderCircle,
} from '@iii-workers/icons'
import { useId, useState } from 'react'
import { Eyebrow } from '@/components/ui/Eyebrow'
import { Pressable } from '@/components/ui/Pressable'
import { useScreenReaderLevel } from '@/lib/screen-reader-level'
import { cn } from '@/lib/utils'
import {
  type Checklist,
  type ChecklistGroup,
  type ChecklistItem,
  type ChecklistState,
  checklistProgress,
  checklistShown,
} from './checklist'

// viewport: phone chrome — the one sm utility here is the 48px phone touch
// target of the header row, not pane layout; see
// viewport-breakpoint-conformance.test.ts.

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
      <Circle aria-hidden="true" className="size-4 shrink-0 text-ink-faint" />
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
          <Eyebrow className="min-w-0 break-words">{group.name}</Eyebrow>
          <span className="shrink-0 font-mono text-meta tabular-nums text-ink-faint">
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
                'flex gap-2 rounded-lg px-2 py-1.5 text-body',
                now && 'bg-surface-selected',
              )}
            >
              <span className="flex h-5 items-center">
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
                  <div className="text-xs text-ink-faint">{item.detail}</div>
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
 * by itself, and it leaves the page once the list is done. A list is steps, so
 * it speaks at the level that reads each step (`lib/screen-reader-level.ts`).
 */
export function ChecklistStatus({ lists }: { lists: ChecklistState }) {
  const { list, finished } = lists
  const spoken = useScreenReaderLevel() === 'everything'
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
      {spoken ? text : ''}
    </span>
  )
}

/**
 * The agent's execution list (`harness::todo`) while a step is open, pinned
 * above the composer: a one-line header with where the work stands, the
 * whole list on demand.
 */
export function ChecklistDock({
  list,
  running,
  defaultOpen = false,
  className,
}: {
  list: Checklist
  running: boolean
  defaultOpen?: boolean
  className?: string
}) {
  const [open, setOpen] = useState(defaultOpen)
  const bodyId = useId()
  const { total, completed, current, groups } = checklistProgress(list)
  return (
    <section
      aria-label="checklist"
      className={cn('mb-1 rounded-xl bg-surface', className)}
    >
      <Pressable
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setOpen((o) => !o)}
        className="flex min-h-11 w-full items-center gap-2 rounded-xl px-3 py-2 text-left text-body hover:bg-surface-hover focus-visible:ring-inset max-sm:min-h-12"
      >
        {running ? (
          <LoaderCircle
            aria-hidden="true"
            className={cn('size-4 shrink-0', SPIN)}
          />
        ) : (
          <CirclePause
            aria-hidden="true"
            className="size-4 shrink-0 text-ink-faint"
          />
        )}
        <span className="shrink-0 font-mono text-xs tabular-nums text-ink-faint">
          {completed} of {total}
          <span className="sr-only"> completed</span>
        </span>
        <span className="min-w-0 flex-1 truncate text-ink">
          {current?.label}
        </span>
        <ChevronDown
          aria-hidden="true"
          className={cn(
            'size-4 shrink-0 text-ink-ghost transition-transform duration-(--motion-duration-control) ease-(--motion-ease-standard)',
            open && 'rotate-180',
          )}
        />
      </Pressable>
      {/* Mounted while closed too, so `aria-controls` always names it. */}
      <div
        id={bodyId}
        hidden={!open}
        className="max-h-64 overflow-y-auto px-2 pb-2"
      >
        {open ? <ChecklistGroups groups={groups} running={running} /> : null}
      </div>
    </section>
  )
}
