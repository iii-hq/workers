// From T3 Code (MIT), see ade/NOTICE.
import { ChevronDown } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import type { Talk } from '../types'
import { Place, SaidBody, SaidHead } from './Said'
import { Answers } from './Thread'
import { foldedWhy } from './talk-order'

/** A comment, a review or a thread, folded when it is settled or hidden. */
export function ConversationCard({ entry }: { entry: Talk }) {
  const why = foldedWhy(entry)
  const [opened, setOpened] = useState(false)
  const open = !why || opened
  const answers = (entry.replies?.length ?? 0) + (entry.more ?? 0)
  return (
    <article className="min-w-0 rounded-lg border border-border [contain-intrinsic-block-size:auto_10rem] [content-visibility:auto]">
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 px-3 py-2">
        <SaidHead entry={entry}>
          {why && answers > 0 ? (
            <span>{answers === 1 ? '1 answer' : `${answers} answers`}</span>
          ) : null}
        </SaidHead>
        {why ? (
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
