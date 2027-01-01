// From T3 Code (MIT), see ade/NOTICE.
import { Circle, CircleCheck } from '@iii-workers/icons'
import { useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { Age, PersonLabel } from '../../list/presentation'
import type { Talk, TalkReply } from '../../types'
import { SaidText } from '../SaidText'
import { OpenThere } from './OpenThere'

/** One conversation: under its line, or in the list of those without one. */
export function ThreadCard({ thread }: { thread: Talk }) {
  const [open, setOpen] = useState(!thread.resolved)
  const said: TalkReply[] = [thread, ...(thread.replies ?? [])]
  const missing = thread.more ?? 0
  const count = said.length + missing

  return (
    <div className="mx-3 my-2 rounded-lg border border-border bg-panel p-3 text-body text-ink">
      <div className="flex flex-wrap items-center gap-2 text-xs text-ink-faint">
        {thread.resolved ? (
          <CircleCheck aria-hidden className="size-4 text-ok" />
        ) : (
          <Circle aria-hidden className="size-4" />
        )}
        <Pressable
          className="rounded-sm hover:text-ink"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          {thread.resolved ? 'Resolved' : 'Open'} · {count}{' '}
          {count === 1 ? 'comment' : 'comments'}
        </Pressable>
        {thread.on?.outdated ? <span>Outdated</span> : null}
      </div>
      {open ? (
        <div className="mt-2 flex flex-col gap-3">
          {said.map((one) => (
            <article key={one.id} className="min-w-0">
              <div className="flex items-center gap-2 text-xs text-ink-faint">
                <PersonLabel person={one.who} />
                <Age at={one.at} />
              </div>
              <Said {...one} />
            </article>
          ))}
          {missing > 0 ? (
            <p className="text-xs text-ink-faint">
              {missing} more {missing === 1 ? 'answer' : 'answers'} not loaded.{' '}
              <OpenThere />
            </p>
          ) : null}
        </div>
      ) : null}
    </div>
  )
}

function Said({ body, hidden }: Pick<TalkReply, 'body' | 'hidden'>) {
  if (hidden)
    return <p className="mt-1 text-xs text-ink-faint">Hidden: {hidden}</p>
  return body ? <SaidText text={body} className="mt-1 text-body" /> : null
}
