import {
  ChevronDown,
  Circle,
  CircleCheck,
  CircleDot,
  CirclePause,
  LoaderCircle,
} from 'lucide-react'
import { useId, useState } from 'react'
import { Eyebrow } from '@/components/ui/Eyebrow'
import { cn } from '@/lib/utils'
import {
  type Checklist,
  type ChecklistItem,
  checklistProgress,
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
 * The agent's execution list (`harness::todo`), pinned above the composer:
 * a one-line header with where the work stands, the whole list on demand.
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
  const allDone = completed === total
  return (
    <section
      aria-label="checklist"
      className={cn('mb-1 rounded-xl bg-surface', className)}
    >
      <button
        type="button"
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setOpen((o) => !o)}
        className="flex min-h-11 w-full items-center gap-2 rounded-xl px-3 py-2 text-left text-body hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:ring-inset max-sm:min-h-12"
      >
        {allDone ? (
          <CircleCheck aria-hidden="true" className="size-4 shrink-0 text-ok" />
        ) : running ? (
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
          {current?.label ?? 'All steps completed'}
        </span>
        <ChevronDown
          aria-hidden="true"
          className={cn(
            'size-4 shrink-0 text-ink-ghost transition-transform duration-(--motion-duration-control) ease-(--motion-ease-standard)',
            open && 'rotate-180',
          )}
        />
      </button>
      {/* Mounted while closed too, so `aria-controls` always names it. */}
      <div
        id={bodyId}
        hidden={!open}
        className="max-h-64 overflow-y-auto px-2 pb-2"
      >
        {open
          ? groups.map((group) => (
              <div key={group.name ?? ''} className="mt-1 first:mt-0">
                {group.name ? (
                  <div className="flex items-center justify-between gap-2 px-2 pt-1.5 pb-1">
                    <Eyebrow className="min-w-0 break-words">
                      {group.name}
                    </Eyebrow>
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
                        <span className="sr-only">
                          {STATUS_TEXT[item.status]}
                        </span>
                        <div className="min-w-0 flex-1 break-words">
                          <div
                            className={
                              now ? 'font-medium text-ink' : 'text-ink-faint'
                            }
                          >
                            {item.label}
                          </div>
                          {now && item.detail ? (
                            <div className="text-xs text-ink-faint">
                              {item.detail}
                            </div>
                          ) : null}
                        </div>
                      </li>
                    )
                  })}
                </ul>
              </div>
            ))
          : null}
      </div>
    </section>
  )
}
