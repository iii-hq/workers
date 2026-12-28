// From T3 Code (MIT), see ade/NOTICE.
import { FileCode } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'
import { MetaLine, PersonLabel } from '../list/presentation'
import type { OnLines, Talk, TalkReply } from '../types'
import { Ago } from './Ago'
import { CommentBody } from './CommentBody'
import { placeOf, verdictOf } from './talk-order'

/** Whose it is, and from when. */
export function SaidHead({
  entry,
  children,
}: {
  entry: Talk | TalkReply
  children?: ReactNode
}) {
  const verdict = 'kind' in entry ? verdictOf(entry) : null
  return (
    <h3 className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-ink-faint">
      <PersonLabel person={entry.who} nameClassName="font-medium text-ink" />
      {verdict ? (
        <span className={cn('font-medium', verdict.tone)}>{verdict.label}</span>
      ) : null}
      <Ago at={entry.at} />
      {children}
    </h3>
  )
}

export function Place({ on }: { on: OnLines }) {
  return (
    <MetaLine className="text-xs text-ink-faint">
      <span className="flex min-w-0 items-center gap-1">
        <FileCode aria-hidden className="size-4 shrink-0" />
        <span dir="ltr" className="min-w-0 truncate font-code">
          {placeOf(on)}
        </span>
      </span>
      {on.outdated ? <span className="shrink-0">Outdated</span> : null}
    </MetaLine>
  )
}

export function SaidBody({
  entry,
  className,
}: {
  entry: Talk | TalkReply
  className?: string
}) {
  return entry.body ? (
    <CommentBody text={entry.body} className={className} />
  ) : null
}
