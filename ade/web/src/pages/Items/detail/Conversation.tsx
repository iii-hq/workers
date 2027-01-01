// From T3 Code (MIT), see ade/NOTICE.
import { ArrowDownUp } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import type { Talk } from '../types'
import { ConversationCard } from './ConversationCard'
import type { EarlierTalk } from './earlier-talk'
import { Section } from './Section'
import { conversations, newestFirst } from './talk-order'

export type Order = 'oldest' | 'newest'

export function OrderButton({
  order,
  onChange,
}: {
  order: Order
  onChange: (order: Order) => void
}) {
  const other = order === 'newest' ? 'oldest' : 'newest'
  return (
    <Button
      size="xs"
      variant="quiet"
      aria-label={`Show the ${other} first`}
      onClick={() => onChange(other)}
    >
      <ArrowDownUp aria-hidden />
      {order === 'newest' ? 'Newest first' : 'Oldest first'}
    </Button>
  )
}

/** The part of the conversation before this one, which the service keeps. */
export function EarlierButton({ talk }: { talk: EarlierTalk }) {
  if (!talk.earlier) return null
  return (
    <div className="space-y-1">
      <Button
        size="sm"
        variant="secondary"
        className="w-full"
        disabled={talk.reading}
        onClick={() => void talk.readEarlier()}
      >
        {talk.reading ? 'Loading…' : 'Load what was said before'}
      </Button>
      {talk.problem ? (
        <p role="alert" className="text-xs text-alert">
          It couldn't be loaded. {talk.problem.message}
        </p>
      ) : null}
    </div>
  )
}

const PAGE = 10

/** What people said, the newest ten at first. */
export function Conversation({ talk }: { talk: EarlierTalk }) {
  const [order, setOrder] = useState<Order>('oldest')
  const [count, setCount] = useState(PAGE)
  const all: Talk[] = conversations(talk.talk)
  const hidden = Math.max(0, all.length - count)
  const recent = all.slice(hidden)
  const shown = order === 'newest' ? newestFirst(recent) : recent
  const before =
    hidden > 0 ? (
      <Button
        size="sm"
        variant="secondary"
        className="w-full"
        onClick={() => setCount(count + PAGE)}
      >
        Show {Math.min(hidden, PAGE)} older ({hidden} not shown)
      </Button>
    ) : (
      <EarlierButton talk={talk} />
    )
  return (
    <Section
      title={`Conversation (${all.length}${talk.earlier ? '+' : ''})`}
      actions={<OrderButton order={order} onChange={setOrder} />}
    >
      <div className="space-y-3">
        {order === 'oldest' ? before : null}
        {all.length === 0 && !talk.earlier ? (
          <p className="text-xs text-ink-faint">
            Nobody has said anything yet.
          </p>
        ) : null}
        {shown.map((entry) => (
          <ConversationCard key={entry.id} entry={entry} />
        ))}
        {order === 'newest' ? before : null}
      </div>
    </Section>
  )
}
