// Two small parts the Secrets, Machines, Resources, Plan and Domains screens share: the head link that opens the same
// thing in iii cloud (a ghost small button with the arrow), and the read error (an alert Notice with a Retry).

import { Button, Skeleton } from '@iii-dev/console-ui'
import { ExternalLink } from 'lucide-react'
import type { ReactNode } from 'react'
import { NewTabHint, Notice, RetryButton } from './parts'

/** "Change size in iii cloud": always "<what> in iii cloud", a ghost small button with ↗, in a new tab. */
export function CloudLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <Button size="sm" variant="ghost" asChild>
      <a href={href} target="_blank" rel="noreferrer">
        {children}
        <ExternalLink aria-hidden />
        <NewTabHint />
      </a>
    </Button>
  )
}

/** A read that failed: the page's own words, the reason, and Retry. */
export function ReadError({ headline, detail, retry }: { headline: string; detail: string; retry: () => void }) {
  return (
    <Notice
      variant="alert"
      headline={headline}
      detail={detail}
      action={
        <RetryButton
          label="Retry"
          onRetry={() => {
            retry()
            return undefined
          }}
        />
      }
    />
  )
}

/** Loading in the list's final shape: `rows` rows of four cells, in the panel the list will fill. */
export function SkelRows({ rows = 4 }: { rows?: number }) {
  return (
    <div className="iii-cloud-set-skels" aria-busy>
      {Array.from({ length: rows }, (_, n) => (
        <div key={n} className="iii-cloud-set-srow">
          {[0, 1, 2, 3].map((m) => (
            <Skeleton key={m} />
          ))}
        </div>
      ))}
    </div>
  )
}
