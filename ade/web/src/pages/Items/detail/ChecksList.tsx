// From T3 Code (MIT), see ade/NOTICE.
import {
  CircleCheck,
  CircleDashed,
  CircleX,
  Clock,
  type IconComponent,
  LoaderCircle,
} from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { cn } from '@/lib/utils'
import type { Check, CheckState } from '../types'
import { checkWords, groupChecks, stateOf, summarizeChecks } from './checks'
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

function CheckLine({ check }: { check: Check }) {
  const { Icon, tone } = LOOKS[stateOf(check)]
  const href = webUrl(check.url)
  return (
    <li className="flex min-w-0 items-start gap-2 py-1 text-xs">
      <Icon
        aria-hidden
        className={cn(
          'mt-0.5 size-4 shrink-0',
          check.optional && check.state === 'failed' ? 'text-ink-faint' : tone,
        )}
      />
      <span dir="auto" className="min-w-0 flex-1 wrap-anywhere">
        {check.group ? (
          <span className="text-ink-faint">{check.group} / </span>
        ) : null}
        {check.name}
        {check.required ? (
          <span className="text-ink-faint"> · required</span>
        ) : null}
      </span>
      <span className="shrink-0 text-ink-faint">{checkWords(check)}</span>
      {href ? (
        <a
          href={href}
          target="_blank"
          rel="noopener noreferrer"
          aria-label={`Details of ${check.name}`}
          className="shrink-0 rounded-sm text-primary outline-none hover:underline focus-visible:ring-3 focus-visible:ring-ring/50"
        >
          Details
        </a>
      ) : null}
    </li>
  )
}

/** All checks: what needs somebody, what runs, what is done. */
export function ChecksList({ checks }: { checks: readonly Check[] }) {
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
                <CheckLine key={check.id} check={check} />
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
}: {
  checks: readonly Check[]
  unread: readonly string[]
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
          <ChecksList checks={checks} />
        </div>
      </PopoverContent>
    </Popover>
  )
}
