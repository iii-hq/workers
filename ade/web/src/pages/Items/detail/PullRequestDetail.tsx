// From T3 Code (MIT), see ade/NOTICE.
import { lazy, Suspense, useState } from 'react'
import { ErrorBoundary } from '@/components/ui/ErrorBoundary'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/Tabs'
import { useContainerNarrow } from '@/hooks/use-container-narrow'
import { cn } from '@/lib/utils'
import { useReports } from '../api/reports'
import type { Check, Problem } from '../types'
import { CheckLogDialog } from './CheckLog'
import { ChecksList, ChecksPopover } from './ChecksList'
import { Composer, type ComposerMode } from './Composer'
import { Conversation, OrderButton } from './Conversation'
import { Crumbs } from './Crumbs'
import { findCheck, groupChecks } from './checks'
import { Description } from './Description'
import { useEarlierTalk } from './earlier-talk'
import { Facts, Ties } from './Facts'
import { useDrafts } from './files/review-drafts'
import { HeaderActions } from './HeaderActions'
import { HeaderFacts } from './HeaderFacts'
import { useItemActions } from './item-actions'
import { MergeNote, useMethod } from './merging'
import { News, Notices } from './Notices'
import { ReportsTab } from './ReportsTab'
import { Section } from './Section'
import { TimelineTab } from './TimelineTab'
import { TitleEditor } from './TitleEditor'
import { useFoldingHeader } from './use-folding-header'

// It brings the diff library along.
const FilesTab = lazy(() =>
  import('./files/FilesTab').then((module) => ({ default: module.FilesTab })),
)

type Tab = 'summary' | 'timeline' | 'code' | 'reports'

export interface DetailProps {
  failed: Problem | null
  reading: boolean
  visible: boolean
  onRefresh: () => void
  onLoad: () => void
  onClose: () => void
}

/** Below this the facts would take half of the screen from the code. */
const NARROW = 560

export function PullRequestDetail({
  failed,
  reading,
  visible,
  onRefresh,
  onLoad,
  onClose,
}: DetailProps) {
  const { worker, answer, drafts, hasReports } = useItemActions()
  const { comments } = useDrafts(drafts)
  const { item, checks } = answer
  const [tab, setTab] = useState<Tab>('summary')
  // A tab that was open keeps its place.
  const [opened, setOpened] = useState<readonly Tab[]>(['summary'])
  const [composer, setComposer] = useState<ComposerMode | null>(null)
  const talk = useEarlierTalk(worker, answer)
  const { folded, facts, onScroll, fold } = useFoldingHeader()
  const method = useMethod()
  const [frame, narrow] = useContainerNarrow(NARROW)
  const files = item.size?.files
  const { reports, trouble } = useReports(
    worker,
    item.id,
    item.branch?.head_sha,
    visible && hasReports,
  )
  const hasTab = reports.length > 0 || trouble !== null || tab === 'reports'
  // Out here: the list it is opened from closes with it.
  const [log, setLog] = useState<{ of: Check; among: Check[] } | null>(null)
  const logNow = log && findCheck(checks ?? [], log.of, log.among)
  const openLog = (of: Check) => setLog({ of, among: checks ?? [] })
  // What runs would push the conversation down each time; what failed may.
  const { attention } = groupChecks(checks ?? [])

  return (
    <Tabs
      value={tab}
      onValueChange={(next: Tab) => {
        setTab(next)
        if (!opened.includes(next)) setOpened([...opened, next])
        // In a narrow place the code needs the room more than the facts do;
        // scrolling to the top brings them back.
        fold(next === 'code' && narrow)
      }}
      className="min-h-0 flex-1"
    >
      <div
        ref={frame}
        className="@container/item relative flex min-h-0 flex-1 flex-col"
      >
        <header className="shrink-0 border-b border-border pt-2">
          <div className="flex min-w-0 items-center gap-2 pr-3 pl-4">
            <Crumbs item={item} condensed={folded} />
            <HeaderActions
              method={method}
              reading={reading}
              onRefresh={onRefresh}
              onFinishReview={() => {
                setTab('summary')
                setComposer('review')
              }}
              onClose={onClose}
            />
          </div>
          <MergeNote method={method} />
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
              <HeaderFacts item={item} title={<TitleEditor />} />
              <Notices
                failed={failed}
                // The code says itself which conversations are missing.
                without={tab === 'code' ? 'threads' : undefined}
                onRefresh={onRefresh}
              />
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
              <TabsTrigger value="code" icon={false}>
                {files === undefined ? 'Code' : `Code (${files})`}
              </TabsTrigger>
              {hasTab ? (
                <TabsTrigger value="reports" icon={false}>
                  {reports.length > 0
                    ? `Artifacts (${reports.length})`
                    : 'Artifacts'}
                </TabsTrigger>
              ) : null}
            </TabsList>
            {tab === 'timeline' ? (
              <OrderButton />
            ) : tab === 'summary' && checks?.length ? (
              <ChecksPopover
                checks={checks}
                unread={answer.unread}
                onLog={openLog}
              />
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
                defaultOpen={attention.length > 0}
              >
                {checks?.length ? (
                  <ChecksList checks={checks} onLog={openLog} />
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
              <TimelineTab talk={talk} />
            </div>
          </TabsContent>
          <TabsContent
            value="code"
            keepMounted={opened.includes('code')}
            className="min-h-0 flex-1 overflow-hidden data-[hidden]:hidden"
          >
            <ErrorBoundary>
              <Suspense
                fallback={
                  <p role="status" className="p-4 text-xs text-ink-faint">
                    Loading the code…
                  </p>
                }
              >
                <FilesTab
                  worker={worker}
                  answer={answer}
                  visible={visible && tab === 'code'}
                />
              </Suspense>
            </ErrorBoundary>
          </TabsContent>
          <TabsContent
            value="reports"
            data-item-scroll=""
            className="min-h-0 flex-1 overflow-y-auto"
          >
            <div className="pb-16">
              <ReportsTab
                reports={reports}
                trouble={trouble}
                visible={visible && tab === 'reports'}
              />
            </div>
          </TabsContent>
        </div>
        {log ? (
          <CheckLogDialog
            check={logNow ?? log.of}
            isGone={!logNow && !answer.unread.includes('checks')}
            onRefresh={onRefresh}
            onClose={() => setLog(null)}
          />
        ) : null}
        {/* The code has a bar of its own there for comments that wait. */}
        {tab === 'code' && comments.length > 0 ? null : (
          <Composer mode={composer} onChange={setComposer} />
        )}
      </div>
    </Tabs>
  )
}
