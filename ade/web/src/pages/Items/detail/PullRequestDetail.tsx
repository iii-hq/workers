// From T3 Code (MIT), see ade/NOTICE.
import { useState } from 'react'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/Tabs'
import { cn } from '@/lib/utils'
import type { Problem } from '../types'
import { ChecksList, ChecksPopover } from './ChecksList'
import { Conversation, type Order, OrderButton } from './Conversation'
import { Crumbs } from './Crumbs'
import { Description } from './Description'
import { useEarlierTalk } from './earlier-talk'
import { Facts, Ties } from './Facts'
import { HeaderActions } from './HeaderActions'
import { HeaderFacts } from './HeaderFacts'
import { useItemActions } from './item-actions'
import { News, Notices } from './Notices'
import { Section } from './Section'
import { TimelineTab } from './TimelineTab'
import { Title } from './Title'
import { useFoldingHeader } from './use-folding-header'

type Tab = 'summary' | 'timeline'

export interface DetailProps {
  failed: Problem | null
  reading: boolean
  onRefresh: () => void
  onLoad: () => void
  onClose: () => void
}

export function PullRequestDetail({
  failed,
  reading,
  onRefresh,
  onLoad,
  onClose,
}: DetailProps) {
  const { worker, answer } = useItemActions()
  const { item, checks } = answer
  const [tab, setTab] = useState<Tab>('summary')
  // A tab that was open keeps its place.
  const [opened, setOpened] = useState<readonly Tab[]>(['summary'])
  const [order, setOrder] = useState<Order>('oldest')
  const talk = useEarlierTalk(worker, answer)
  const { folded, facts, onScroll } = useFoldingHeader()

  return (
    <Tabs
      value={tab}
      onValueChange={(next: Tab) => {
        setTab(next)
        if (!opened.includes(next)) setOpened([...opened, next])
      }}
      className="min-h-0 flex-1"
    >
      <div className="@container/item relative flex min-h-0 flex-1 flex-col">
        <header className="shrink-0 border-b border-border pt-2">
          <div className="flex min-w-0 items-center gap-2 pr-3 pl-4">
            <Crumbs item={item} condensed={folded} />
            <HeaderActions
              reading={reading}
              onRefresh={onRefresh}
              onClose={onClose}
            />
          </div>
          <div
            inert={folded}
            className={cn(
              'grid',
              folded
                ? 'grid-rows-[0fr]'
                : 'grid-rows-[1fr] transition-all duration-200 ease-out motion-reduce:transition-none',
            )}
          >
            <div ref={facts} className="min-h-0 overflow-hidden">
              <HeaderFacts item={item} title={<Title />} />
              <Notices failed={failed} onRefresh={onRefresh} />
            </div>
          </div>
          <News onLoad={onLoad} />
          <div className="flex min-w-0 flex-wrap items-center justify-between gap-2 px-4">
            <TabsList>
              <TabsTrigger value="summary" icon={false}>
                Summary
              </TabsTrigger>
              <TabsTrigger value="timeline" icon={false}>
                Timeline
              </TabsTrigger>
            </TabsList>
            {tab === 'timeline' ? (
              <OrderButton order={order} onChange={setOrder} />
            ) : tab === 'summary' && checks?.length ? (
              <ChecksPopover checks={checks} unread={answer.unread} />
            ) : null}
          </div>
        </header>
        <div
          onScrollCapture={onScroll}
          className="flex min-h-0 flex-1 flex-col overflow-hidden"
        >
          <TabsContent
            value="summary"
            keepMounted
            data-item-scroll=""
            className="min-h-0 flex-1 overflow-y-auto"
          >
            <div className="pb-16">
              <Facts />
              <Description />
              <Ties />
              <Section
                title={`Checks (${checks?.length ?? 0})`}
                defaultOpen={false}
              >
                {checks?.length ? (
                  <ChecksList checks={checks} />
                ) : (
                  <p className="text-xs text-ink-faint">
                    {answer.unread.includes('checks')
                      ? "The checks couldn't be read."
                      : 'There are no checks.'}
                  </p>
                )}
              </Section>
              <Conversation talk={talk} />
            </div>
          </TabsContent>
          <TabsContent
            value="timeline"
            keepMounted={opened.includes('timeline')}
            data-item-scroll=""
            className="min-h-0 flex-1 overflow-y-auto"
          >
            <div className="pb-16">
              <TimelineTab talk={talk} order={order} />
            </div>
          </TabsContent>
        </div>
      </div>
    </Tabs>
  )
}
