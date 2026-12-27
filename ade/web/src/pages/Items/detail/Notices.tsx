import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import type { Problem } from '../types'
import { useNow } from './Ago'
import { useItemActions } from './item-actions'
import { noticesOf } from './notice-words'
import { ServiceLink } from './ServiceLink'

function Strip({
  action,
  children,
}: {
  action?: ReactNode
  children: ReactNode
}) {
  return (
    <div
      role="status"
      className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 rounded-md bg-warn-muted px-3 py-1.5 text-xs text-warn-strong"
    >
      <span dir="auto" className="min-w-0 flex-1 basis-48 wrap-anywhere">
        {children}
      </span>
      {action}
    </div>
  )
}

/** What is new: it stays above the tabs. */
export function News({
  onLoad,
}: {
  /** Loads the newer commits. */ onLoad: () => void
}) {
  const { answer, moved } = useItemActions()
  const { branch } = answer.item
  if (!moved || !branch) return null
  return (
    <div className="px-4 pb-2">
      <Strip
        action={
          <Button size="xs" variant="secondary" onClick={onLoad}>
            {moved === 'head' ? 'Load new commits' : 'Load it'}
          </Button>
        }
      >
        {moved === 'head'
          ? `New commits were pushed. This is still ${branch.head_sha.slice(0, 7)}.`
          : `It goes into another branch now, no longer into ${branch.base}.`}
      </Strip>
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
