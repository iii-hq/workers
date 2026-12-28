import { X } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { cn } from '@/lib/utils'
import type { Problem } from '../types'
import { useNow } from './Ago'
import { useItemActions } from './item-actions'
import { noticesOf } from './notice-words'
import { ServiceLink } from './ServiceLink'

const TONES = {
  plain: 'bg-surface text-ink-faint',
  good: 'bg-ok-muted text-ok-strong',
  warn: 'bg-warn-muted text-warn-strong',
  bad: 'bg-alert-muted text-alert-strong',
}

function Strip({
  tone,
  role = 'status',
  action,
  children,
}: {
  tone: keyof typeof TONES
  role?: 'status' | 'alert'
  action?: ReactNode
  children: ReactNode
}) {
  return (
    <div
      role={role}
      className={cn(
        'flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 rounded-md px-3 py-1.5 text-xs',
        TONES[tone],
      )}
    >
      <span dir="auto" className="min-w-0 flex-1 basis-48 wrap-anywhere">
        {children}
      </span>
      {action}
    </div>
  )
}

const OUTCOMES = {
  done: 'good',
  moved: 'warn',
  unsure: 'warn',
  refused: 'bad',
} as const

/** What became of an action, and what is new: it stays above the tabs. */
export function News({
  onLoad,
}: {
  /** Loads the newer commits. */ onLoad: () => void
}) {
  const { answer, moved, outcomes } = useItemActions()
  const { branch } = answer.item
  if (outcomes.length === 0 && !moved) return null
  return (
    <div className="space-y-1.5 px-4 pb-2">
      {outcomes.map(({ id, became, text, dismiss }) => (
        <Strip
          key={id}
          tone={OUTCOMES[became]}
          role={became === 'done' ? 'status' : 'alert'}
          action={
            <IconButton label="Dismiss" size="xs" onClick={dismiss}>
              <X />
            </IconButton>
          }
        >
          {text}
        </Strip>
      ))}
      {moved && branch ? (
        <Strip
          tone="warn"
          action={
            <Button size="xs" variant="secondary" onClick={onLoad}>
              {moved === 'head' ? 'Load new commits' : 'Load it'}
            </Button>
          }
        >
          {moved === 'head'
            ? `New commits were pushed. What you do here still applies to ${branch.head_sha.slice(0, 7)}.`
            : `It goes into another branch now, no longer into ${branch.base}.`}
        </Strip>
      ) : null}
    </div>
  )
}

/** What is old or missing. It scrolls away with the facts above the tabs. */
export function Notices({
  failed,
  without,
  onRefresh,
}: {
  failed: Problem | null
  /** A part of `unread` that is said elsewhere. */
  without?: string
  onRefresh: () => void
}) {
  const { answer, service } = useItemActions()
  const now = useNow()
  const unread = answer.unread.filter((part) => part !== without)
  const notices = noticesOf({ ...answer, unread }, failed, service, now)
  if (notices.length === 0) return null
  return (
    <div className="space-y-1.5 px-4 pb-2">
      {notices.map(({ key, text, signInUrl, help }) => (
        <Strip
          key={key}
          tone="warn"
          action={
            signInUrl ? (
              <ServiceLink url={signInUrl} size="xs" variant="secondary">
                Sign in
              </ServiceLink>
            ) : help === 'there' ? (
              <ServiceLink size="xs" variant="secondary">
                Open on {service}
              </ServiceLink>
            ) : help === 'again' ? (
              <Button size="xs" variant="secondary" onClick={onRefresh}>
                Try again
              </Button>
            ) : null
          }
        >
          {text}
        </Strip>
      ))}
    </div>
  )
}
