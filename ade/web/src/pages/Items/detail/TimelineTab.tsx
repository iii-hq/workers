// From T3 Code (MIT), see ade/NOTICE.
import {
  ChevronDown,
  CircleDot,
  GitCommitHorizontal,
  type IconComponent,
} from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { MetaLine, PersonAvatar } from '../list/presentation'
import type { Person, Talk } from '../types'
import { Ago } from './Ago'
import { EarlierButton } from './Conversation'
import { ConversationCard } from './ConversationCard'
import { useCommentOrder } from './comment-order'
import type { EarlierTalk } from './earlier-talk'
import { newestFirst, timelineRows } from './talk-order'

/** A row on the line, with its mark on it. */
function Row({ mark, children }: { mark: ReactNode; children: ReactNode }) {
  return (
    <li className="relative min-w-0 pb-4 pl-10">
      <span className="absolute top-0 left-0 z-10 flex size-7 items-center justify-center bg-panel text-ink-faint">
        {mark}
      </span>
      {children}
    </li>
  )
}

const Face = ({ who }: { who?: Person | null }) => (
  <PersonAvatar person={who} className="size-6" />
)

function Happened({ entry, icon: Icon }: { entry: Talk; icon: IconComponent }) {
  return (
    <Row mark={<Icon aria-hidden className="size-4" />}>
      <div className="min-w-0 py-1 text-xs">
        <p dir="auto" className="wrap-anywhere">
          {entry.kind === 'commit' ? (
            <span className="font-medium">{entry.name || 'Commit'}</span>
          ) : (
            <>
              <span className="font-medium">
                {entry.who?.name ?? 'Somebody'}
              </span>{' '}
              {entry.name}
            </>
          )}
        </p>
        <MetaLine className="text-meta text-ink-faint">
          {entry.kind === 'commit' && entry.sha ? (
            <code>{entry.sha.slice(0, 7)}</code>
          ) : null}
          {entry.kind === 'commit' && entry.who ? (
            <span className="min-w-0 truncate">{entry.who.name}</span>
          ) : null}
          <Ago at={entry.at} />
        </MetaLine>
      </div>
    </Row>
  )
}

/** Comments one after the other, folded until somebody wants to read them. */
function Comments({ entries }: { entries: Talk[] }) {
  const [open, setOpen] = useState(false)
  const people = [...new Set(entries.map(({ who }) => who?.name ?? 'ghost'))]
  return (
    <Row mark={<Face who={entries[0].who} />}>
      <Pressable
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex w-full min-w-0 items-center gap-2 rounded-md py-1 text-left text-xs hover:text-ink"
      >
        <span className="min-w-0 flex-1">
          <span className="block font-medium">
            {entries.length === 1 ? '1 comment' : `${entries.length} comments`}
          </span>
          <span className="block truncate text-meta text-ink-faint">
            {people.join(', ')}
          </span>
        </span>
        <ChevronDown
          aria-hidden
          className={cn(
            'size-4 shrink-0 text-ink-faint transition-transform motion-reduce:transition-none',
            open && 'rotate-180',
          )}
        />
      </Pressable>
      {open ? (
        <div className="mt-2 space-y-2">
          {entries.map((entry) => (
            <ConversationCard key={entry.id} entry={entry} />
          ))}
        </div>
      ) : null}
    </Row>
  )
}

/** Everything that was said and that happened, in the service's order. */
export function TimelineTab({ talk }: { talk: EarlierTalk }) {
  const [order] = useCommentOrder()
  const rows = timelineRows(
    order === 'newest' ? newestFirst(talk.talk) : talk.talk,
  )
  if (rows.length === 0 && !talk.earlier)
    return (
      <p className="px-4 py-10 text-center text-xs text-ink-faint">
        Nothing has happened yet.
      </p>
    )
  return (
    <div className="mx-auto w-full max-w-3xl space-y-4 px-4 py-4">
      {order === 'oldest' ? <EarlierButton talk={talk} /> : null}
      <ol className="relative before:absolute before:inset-y-2 before:left-3.5 before:w-px before:bg-border">
        {rows.map((row) => {
          if (row.kind === 'comments')
            // The oldest stays when a new one joins, so an open row stays open.
            return (
              <Comments
                key={
                  (order === 'newest' ? row.entries.at(-1) : row.entries[0])?.id
                }
                entries={row.entries}
              />
            )
          const { entry } = row
          if (entry.kind === 'event' || entry.kind === 'commit')
            return (
              <Happened
                key={entry.id}
                entry={entry}
                icon={entry.kind === 'commit' ? GitCommitHorizontal : CircleDot}
              />
            )
          return (
            <Row key={entry.id} mark={<Face who={entry.who} />}>
              <ConversationCard entry={entry} />
            </Row>
          )
        })}
      </ol>
      {order === 'newest' ? <EarlierButton talk={talk} /> : null}
    </div>
  )
}
