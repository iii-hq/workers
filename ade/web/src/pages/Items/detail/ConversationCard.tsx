// From T3 Code (MIT), see ade/NOTICE.
import { ChevronDown } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import type { Talk } from '../types'
import { useDrafts } from './files/review-drafts'
import { useItemActions } from './item-actions'
import { Place, SaidBody, SaidHead } from './Said'
import { Answers, ResolveButton } from './Thread'
import { foldedWhy } from './talk-order'

/** A comment, a review or a thread, folded when it is settled or hidden. */
export function ConversationCard({ entry }: { entry: Talk }) {
  const why = foldedWhy(entry)
  const [opened, setOpened] = useState(false)
  const { edits = {} } = useDrafts(useItemActions().drafts)
  // What is being changed in it stays in sight.
  const isEdited = [entry, ...(entry.replies ?? [])].some(
    ({ id }) => id in edits,
  )
  const open = !why || opened || isEdited
  const answers = (entry.replies?.length ?? 0) + (entry.more ?? 0)
  return (
    <article className="min-w-0 rounded-lg border border-border [contain-intrinsic-block-size:auto_10rem] [content-visibility:auto]">
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 px-3 py-2">
        <SaidHead entry={entry}>
          {why && answers > 0 ? (
            <span>{answers === 1 ? '1 answer' : `${answers} answers`}</span>
          ) : null}
        </SaidHead>
        {open ? <ResolveButton thread={entry} /> : null}
        {why && isEdited ? (
          <span className="text-xs text-ink-faint">{why}</span>
        ) : why ? (
          <Button
            size="xs"
            variant="quiet"
            aria-expanded={open}
            onClick={() => setOpened(!opened)}
          >
            {why}
            <ChevronDown
              aria-hidden
              className={cn(
                'transition-transform motion-reduce:transition-none',
                open && 'rotate-180',
              )}
            />
          </Button>
        ) : null}
      </div>
      {entry.on ? (
        <div className="px-3 pb-2">
          <Place on={entry.on} />
        </div>
      ) : null}
      {open ? (
        <div className="space-y-3 px-3 pb-3">
          <SaidBody entry={entry} />
          {entry.kind === 'thread' ? <Answers thread={entry} /> : null}
        </div>
      ) : null}
    </article>
  )
}
