// From T3 Code (MIT), see ade/NOTICE.
import { ChevronRight } from '@iii-workers/icons'
import { useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import type { Talk } from '../../types'
import { useCode } from './code-context'
import { lineWords } from './lines'
import { OpenThere } from './OpenThere'
import { ThreadCard } from './ThreadCard'

/** Conversations without a line in this diff, and how many weren't read. */
export function LostThreads({
  threads,
  missing,
}: {
  threads: readonly Talk[]
  missing: number
}) {
  const { next } = useCode()
  const [open, setOpen] = useState(false)
  return (
    <>
      {missing > 0 ? (
        <p className="shrink-0 border-b border-border px-3 py-2 text-xs text-warn">
          {missing} more {missing === 1 ? 'conversation' : 'conversations'}{' '}
          couldn’t be read. <OpenThere />
        </p>
      ) : null}
      {threads.length > 0 ? (
        <div className="shrink-0 border-b border-border">
          <Pressable
            className="flex w-full items-center gap-1.5 px-3 py-2 text-left text-xs text-ink-faint"
            aria-expanded={open}
            onClick={() => setOpen(!open)}
          >
            {next.more
              ? 'Conversations not on the files read so far'
              : 'Conversations not on the current diff'}
            <ChevronRight
              aria-hidden
              className={cn('size-4 transition-transform', open && 'rotate-90')}
            />
            <span className="tabular-nums">{threads.length}</span>
          </Pressable>
          {open ? (
            <div className="max-h-64 overflow-y-auto pb-1">
              {threads.map((thread) => (
                <div key={thread.id}>
                  {thread.on ? (
                    <p className="truncate px-3 text-xs text-ink-faint">
                      {[thread.on.path, lineWords(thread.on)]
                        .filter(Boolean)
                        .join(', ')}
                    </p>
                  ) : null}
                  <ThreadCard thread={thread} />
                </div>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
    </>
  )
}
