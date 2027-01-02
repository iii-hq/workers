// From T3 Code (MIT), see ade/NOTICE.
import {
  CircleCheck,
  CircleDashed,
  CircleX,
  Clock,
  type IconComponent,
  LoaderCircle,
  RotateCw,
  SquareTerminal,
} from '@iii-workers/icons'
import type { ComponentProps } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { cn } from '@/lib/utils'
import type { Check, CheckState } from '../types'
import { findAction } from './allowed-actions'
import {
  checkWords,
  groupChecks,
  nameOf,
  stateOf,
  summarizeChecks,
} from './checks'
import { ReasonButton } from './files/ReasonButton'
import { useItemActions } from './item-actions'
import { webUrl } from './ServiceLink'

const LOOKS: Record<CheckState, { Icon: IconComponent; tone: string }> = {
  passed: { Icon: CircleCheck, tone: 'text-ok' },
  failed: { Icon: CircleX, tone: 'text-alert' },
  running: {
    Icon: LoaderCircle,
    tone: 'text-warn motion-safe:animate-spin',
  },
  waiting: { Icon: Clock, tone: 'text-warn' },
  skipped: { Icon: CircleDashed, tone: 'text-ink-ghost' },
}

export function CheckMark({ check }: { check: Check }) {
  const { Icon, tone } = LOOKS[stateOf(check)]
  return (
    <Icon
      aria-hidden
      className={cn(
        'size-4 shrink-0',
        check.optional && check.state === 'failed' ? 'text-ink-faint' : tone,
      )}
    />
  )
}

/** This check alone; nothing where the service can't do it. */
export function RunAgain({
  check,
  variant = 'quiet',
  onAsk,
}: {
  check: Check
  variant?: ComponentProps<typeof ReasonButton>['variant']
  onAsk?: () => void
}) {
  const { ask, busy } = useItemActions()
  const again = findAction(check.can, 'rerun_check')
  if (!again) return null
  return (
    <ReasonButton
      size="xs"
      variant={variant}
      why={again.blocked?.why}
      disabled={!!busy}
      aria-label={`Run ${nameOf(check)} again`}
      onClick={() => {
        onAsk?.()
        ask({ action: again, filled: {}, check: nameOf(check) })
      }}
    >
      <RotateCw aria-hidden />
      Run again
    </ReasonButton>
  )
}

function CheckLine({
  check,
  onLog,
}: {
  check: Check
  onLog: (check: Check) => void
}) {
  const href = webUrl(check.url)
  return (
    <li className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 py-1 text-xs">
      <CheckMark check={check} />
      <span dir="auto" className="min-w-0 flex-1 basis-32 wrap-anywhere">
        {check.group ? (
          <span className="text-ink-faint">{check.group} / </span>
        ) : null}
        {check.name}
        {check.required ? (
          <span className="text-ink-faint"> · required</span>
        ) : null}
      </span>
      <span className="shrink-0 text-ink-faint">{checkWords(check)}</span>
      {/* In a narrow place they go below the name together. */}
      <span className="ml-auto flex shrink-0 items-center gap-1">
        {findAction(check.can, 'log') ? (
          <Button
            size="xs"
            variant="quiet"
            aria-label={`Log of ${nameOf(check)}`}
            onClick={() => onLog(check)}
          >
            <SquareTerminal aria-hidden />
            Log
          </Button>
        ) : null}
        <RunAgain check={check} />
        {href ? (
          <a
            href={href}
            target="_blank"
            rel="noopener noreferrer"
            aria-label={`Details of ${nameOf(check)}`}
            className="shrink-0 rounded-sm text-primary outline-none hover:underline focus-visible:ring-3 focus-visible:ring-ring/50"
          >
            Details
          </a>
        ) : null}
      </span>
    </li>
  )
}

/** All checks: what needs somebody, what runs, what is done. */
export function ChecksList({
  checks,
  onLog,
}: {
  checks: readonly Check[]
  onLog: (check: Check) => void
}) {
  const { attention, running, done } = groupChecks(checks)
  const groups = [
    { name: 'Needs attention', checks: attention },
    { name: 'Running', checks: running },
    { name: 'Done', checks: done },
  ]
  if (checks.length === 0)
    return <p className="text-xs text-ink-faint">There are no checks.</p>
  return (
    <div className="space-y-3">
      {groups.map((group) =>
        group.checks.length > 0 ? (
          <section key={group.name} aria-label={group.name}>
            <h3 className="text-meta font-medium text-ink-faint">
              {group.name} ({group.checks.length})
            </h3>
            <ul>
              {group.checks.map((check) => (
                <CheckLine key={check.id} check={check} onLog={onLog} />
              ))}
            </ul>
          </section>
        ) : null,
      )}
    </div>
  )
}

/** How they stand, beside the tabs, with all of them behind it. */
export function ChecksPopover({
  checks,
  unread,
  onLog,
}: {
  checks: readonly Check[]
  unread: readonly string[]
  onLog: (check: Check) => void
}) {
  const { tone, text } = summarizeChecks(checks, unread)
  const { Icon, tone: color } = LOOKS[tone]
  return (
    <Popover>
      <PopoverTrigger
        render={
          <Button size="xs" variant="quiet" aria-label={`Checks: ${text}`} />
        }
      >
        <Icon aria-hidden className={color} />
        <span className="@max-sm/item:hidden">{text}</span>
      </PopoverTrigger>
      <PopoverContent
        align="end"
        aria-label="Checks"
        className="w-88 max-w-[90vw]"
      >
        <div className="max-h-80 overflow-y-auto">
          <ChecksList checks={checks} onLog={onLog} />
        </div>
      </PopoverContent>
    </Popover>
  )
}
