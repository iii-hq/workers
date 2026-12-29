// From T3 Code (MIT), see ade/NOTICE.
import { X } from '@iii-workers/icons'
import { useQueryClient } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import { EmptyState } from '@/components/ui/EmptyState'
import { IconButton } from '@/components/ui/IconButton'
import { problemOf } from '../api/calls'
import { lookAgain } from '../api/fresh'
import {
  itemKey,
  useItem,
  useItemSources,
  useItemsChange,
  useReadItem,
} from '../api/queries'
import { SharedHints } from '../list/hint'
import type { ItemAnswer, ItemRow, Problem } from '../types'
import { Clock, useNow } from './Ago'
import { DetailGhost, RowCrumbs } from './Ghosts'
import { IssueDetail } from './IssueDetail'
import { ItemActionsProvider } from './item-actions'
import { problemWords } from './notice-words'
import { type DetailProps, PullRequestDetail } from './PullRequestDetail'
import { webUrl } from './ServiceLink'
import { useSeenCommit } from './seen-commit'
import { useMove } from './use-move'

const TITLES: Partial<Record<Problem['code'], string>> = {
  not_found: "Not found, or this account can't see it",
  forbidden: 'This account may not see it',
  not_signed_in: 'Sign in to see it',
}

function Unreadable({
  problem,
  row,
  url,
  reading,
  onRetry,
}: {
  problem: Problem
  row?: ItemRow
  url?: string
  reading: boolean
  onRetry: () => void
}) {
  const now = useNow()
  const link = (url: string | null, words: string) =>
    url ? (
      <Button
        size="sm"
        variant="secondary"
        nativeButton={false}
        render={<a href={url} target="_blank" rel="noopener noreferrer" />}
      >
        {words}
      </Button>
    ) : null
  return (
    <div role="alert" className="flex min-h-0 flex-1 flex-col overflow-y-auto">
      <EmptyState
        className="flex-none"
        title={TITLES[problem.code] ?? "It couldn't be read"}
        description={problemWords(problem, row?.host ?? 'The service', now)}
      />
      <div className="flex flex-wrap justify-center gap-2 px-4 pb-8">
        <Button size="sm" disabled={reading} onClick={onRetry}>
          {reading ? 'Reading…' : 'Try again'}
        </Button>
        {link(webUrl(problem.sign_in_url), 'Sign in')}
        {link(webUrl(row?.url ?? url), 'Open it there')}
      </div>
    </div>
  )
}

function Bare({
  row,
  onClose,
  children,
}: {
  row?: ItemRow
  onClose: () => void
  children: ReactNode
}) {
  return (
    <>
      <header className="flex shrink-0 items-center gap-2 pt-2 pr-3 pl-4">
        <RowCrumbs row={row} />
        <IconButton
          label="Close"
          size="xs"
          className="ml-auto"
          onClick={onClose}
        >
          <X />
        </IconButton>
      </header>
      {children}
    </>
  )
}

/** One pull request or issue, opened as what it is. */
export function ItemDetail({
  worker,
  id,
  row,
  url,
  visible,
  onMoved,
  onClose,
}: {
  worker: string
  id: string
  row?: ItemRow
  /** Where it is on the web, when it was opened from a link. */
  url?: string
  visible: boolean
  /** It has another `id` than it was opened with, and goes on under that one. */
  onMoved?: (row: ItemRow) => void
  onClose: () => void
}) {
  const queries = useQueryClient()
  const known = useReadItem(worker, id) ?? row
  const kind = known?.kind ?? 'pull_request'
  const { sources, watching, isPending } = useItemSources(
    kind,
    [worker],
    visible,
  )
  const isWatched = watching.item.includes(worker)
  const heard = useItemsChange(
    // Before the worker has said what it watches, the clock is enough.
    known && !isPending
      ? [
          {
            worker,
            args: isWatched
              ? { ids: [known.id] }
              : {
                  kinds: [kind],
                  places: [{ host: known.host, scope: known.scope }],
                },
          },
        ]
      : [],
    visible,
    known ? [known.id, id] : [id],
  )
  const {
    data: latest,
    error,
    isFetching,
    refetch,
  } = useItem(worker, id, visible, isWatched && heard.has(worker))
  const { answer, moved, load } = useSeenCommit(latest)
  useMove(worker, id, latest, onMoved)
  const item = answer?.item ?? row
  // The code tab reads under the name the item has now.
  const now = latest?.item.id ?? id
  const here = sources.filter(
    ({ host, provider }) => host === item?.host && provider === item.provider,
  )
  const service = here[0]?.name ?? item?.host ?? worker
  const failed = error ? problemOf(error) : null

  const props: DetailProps = {
    failed,
    reading: isFetching,
    visible,
    onRefresh: () => {
      void lookAgain(queries, itemKey(worker, id))
      void lookAgain(queries, ['items', 'threads', worker, now])
      void lookAgain(queries, ['items', 'reports', worker])
    },
    onLoad: load,
    onClose,
  }
  return (
    <Clock>
      <SharedHints>
        {answer && latest ? (
          <ItemActionsProvider
            worker={worker}
            answer={answer}
            latest={latest}
            service={service}
            hasReports={here.some(({ reports }) => reports)}
            // With two accounts at one host nobody knows which one wrote.
            me={here.length === 1 ? here[0].me : null}
            moved={moved}
            readAgain={async () => {
              void queries.invalidateQueries({
                queryKey: ['items', 'threads', worker, now],
              })
              const queryKey = itemKey(worker, id)
              await lookAgain(queries, queryKey)
              const state = queries.getQueryState<ItemAnswer>(queryKey)
              return state?.status === 'success' ? (state.data ?? null) : null
            }}
          >
            {answer.item.kind === 'issue' ? (
              <IssueDetail {...props} />
            ) : (
              <PullRequestDetail {...props} />
            )}
          </ItemActionsProvider>
        ) : (
          <Bare row={row} onClose={onClose}>
            {failed ? (
              <Unreadable
                problem={failed}
                row={row}
                url={url}
                reading={isFetching}
                onRetry={() => void refetch()}
              />
            ) : (
              <DetailGhost row={row} />
            )}
          </Bare>
        )}
      </SharedHints>
    </Clock>
  )
}
