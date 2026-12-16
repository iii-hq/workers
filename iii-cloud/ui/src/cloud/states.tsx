// The parts every screen shares for "where is it": the link out to iii cloud, a read that failed (one pattern, C9) and
// a read that is out (shaped skeletons, C10). Import as `cl.CloudLink`, `cl.ReadError`, `cl.Unread`, ...

import { Button, Skeleton } from '@iii-dev/console-ui'
import { ArrowUpRight } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { plainMessage } from '../model'
import { NewTabHint, Notice, type ReadState, RetryButton } from '../parts'
import type { WorkerError } from '../types'
import { Panel } from './parts'

/** A link out to iii cloud: a ghost small button with ↗, always "<what> in iii cloud" (C11), in a new tab. */
export function CloudLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <Button asChild variant="ghost" size="sm">
      <a href={href} target="_blank" rel="noreferrer">
        {children}
        <ArrowUpRight aria-hidden />
        <NewTabHint />
      </a>
    </Button>
  )
}

/**
 * A read that failed, in the page's one pattern: the alert Notice with the page's words and Try again.
 * Say it as `what` ("the requests" → "The requests couldn't be read") or as a whole `headline`; the reason is
 * `detail`, or the `error`'s plain message.
 */
export function ReadError({
  what,
  headline,
  error,
  detail,
  retry,
}: {
  what?: string
  headline?: string
  error?: WorkerError | null
  detail?: string
  retry?: () => unknown
}) {
  return (
    <Notice
      variant="alert"
      headline={headline ?? `${(what ?? 'it').replace(/^(?!iii )./, (c) => c.toUpperCase())} couldn't be read`}
      detail={detail ?? (error ? plainMessage(error) : undefined)}
      action={
        retry ? (
          <RetryButton
            label="Try again"
            onRetry={() => {
              retry()
              return new Promise((done) => setTimeout(done, 800))
            }}
          />
        ) : undefined
      }
    />
  )
}

/** A panel's shape while it reads: its head band and a few rows, never a line of loose text. */
export function PanelSkeleton({ rows = 3, label }: { rows?: number; label: string }) {
  return (
    <Panel title={<Skeleton className="cl-skel-title" />} flush aria-busy="true" aria-label={label} role="region">
      <div className="cl-skels">
        {Array.from({ length: rows }, (_, n) => (
          <div key={n} className="cl-skel-line">
            <Skeleton className="cl-skel" />
          </div>
        ))}
      </div>
    </Panel>
  )
}

/** Loading in a table's final shape: `rows` rows of four cells, inside the panel the list will fill. */
export function SkelRows({ rows = 4 }: { rows?: number }) {
  return (
    <div className="cl-skels" aria-busy>
      {Array.from({ length: rows }, (_, n) => (
        <div key={n} className="cl-skel-row">
          {[0, 1, 2, 3].map((m) => (
            <Skeleton key={m} />
          ))}
        </div>
      ))}
    </div>
  )
}

/** What a panel shows while its read is out (a skeleton panel) or after it failed (the Notice). */
export function Unread({
  what,
  state,
  retry,
  note,
  rows,
}: {
  what: string
  state: Exclude<ReadState, 'ok'>
  retry?: () => void
  note?: string
  rows?: number
}) {
  return state === 'reading' ? (
    <PanelSkeleton rows={rows} label={`Reading ${what}`} />
  ) : (
    <ReadError what={what} detail={note} retry={retry} />
  )
}
