// From T3 Code (MIT), see ade/NOTICE.
import { useState } from 'react'
import { cn } from '@/lib/utils'
import { MetaLine } from '../list/presentation'
import { Ago } from './Ago'
import { CommentForm } from './CommentForm'
import { EarlierButton, type Order, OrderButton } from './Conversation'
import { ConversationCard } from './ConversationCard'
import { Crumbs } from './Crumbs'
import { Description } from './Description'
import { useEarlierTalk } from './earlier-talk'
import { Facts, Ties } from './Facts'
import { HeaderActions } from './HeaderActions'
import { HeaderFacts } from './HeaderFacts'
import { useItemActions } from './item-actions'
import { useMethod } from './merging'
import { News, Notices } from './Notices'
import type { DetailProps } from './PullRequestDetail'
import { Section } from './Section'
import { TitleEditor } from './TitleEditor'
import { newestFirst } from './talk-order'

/** An issue: one page, comments and events in one line of time. */
export function IssueDetail({
  failed,
  reading,
  onRefresh,
  onLoad,
  onClose,
}: Omit<DetailProps, 'visible'>) {
  const { worker, answer } = useItemActions()
  const { item, can } = answer
  const [order, setOrder] = useState<Order>('oldest')
  const talk = useEarlierTalk(worker, answer)
  const entries = order === 'newest' ? newestFirst(talk.talk) : talk.talk
  const readOnly = can.length === 0
  const method = useMethod()

  return (
    <div className="@container/item flex min-h-0 flex-1 flex-col">
      <header className="flex shrink-0 items-center gap-2 pt-2 pr-3 pl-4">
        <Crumbs item={item} condensed={false} />
        <HeaderActions
          method={method}
          reading={reading}
          onRefresh={onRefresh}
          onFinishReview={() => {}}
          onClose={onClose}
        />
      </header>
      <News onLoad={onLoad} />
      <div className="min-h-0 flex-1 overflow-y-auto">
        <HeaderFacts item={item} title={<TitleEditor />} />
        <Notices failed={failed} onRefresh={onRefresh} />
        <Description />
        <Facts />
        <Ties />
        <Section
          title={item.comments ? `Activity (${item.comments})` : 'Activity'}
          actions={<OrderButton order={order} onChange={setOrder} />}
        >
          <div className="space-y-3">
            {order === 'oldest' ? <EarlierButton talk={talk} /> : null}
            {entries.length === 0 && !talk.earlier ? (
              <p className="text-xs text-ink-faint">
                Nothing has happened here yet.
              </p>
            ) : null}
            {entries.map((entry) =>
              entry.kind === 'event' || entry.kind === 'commit' ? (
                <MetaLine
                  key={entry.id}
                  className="flex-wrap px-1 text-xs text-ink-faint"
                >
                  <span dir="auto" className="wrap-anywhere">
                    <span className="font-medium text-ink">
                      {entry.who?.name ?? 'Somebody'}
                    </span>{' '}
                    {entry.name}
                  </span>
                  <Ago at={entry.at} />
                </MetaLine>
              ) : (
                <ConversationCard key={entry.id} entry={entry} />
              ),
            )}
            {order === 'newest' ? <EarlierButton talk={talk} /> : null}
          </div>
        </Section>
      </div>
      <footer
        className={cn(
          'shrink-0 border-t border-border px-4 py-3',
          readOnly && 'text-xs text-ink-faint',
        )}
      >
        {readOnly ? 'Read-only' : <CommentForm />}
      </footer>
    </div>
  )
}
