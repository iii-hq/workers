// From T3 Code (MIT), see ade/NOTICE.
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { useQueryClient } from '@tanstack/react-query'
import { Button } from '@/components/shadcn/button'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import { lookAgain } from '../api/fresh'
import type { WorkerSource } from '../api/queries'
import { useItemList } from '../api/use-item-list'
import type { ItemKind, ItemRow, Problem } from '../types'
import { EmptyList, ListGhost } from './EmptyList'
import { ItemGroups } from './ItemGroups'
import { useKeptView } from './kept'
import { ListToolbar } from './ListToolbar'
import { ProblemStrip } from './ProblemStrip'
import { groupRows, narrowRows, sortRows } from './rows'
import { useSettled } from './use-settled'
import {
  cleared,
  isNarrowed,
  requestOf,
  sortsLoadedRows,
  wordsOf,
} from './view'
import {
  emptyReason,
  nounOf,
  problemLines,
  sourceName,
  unsupportedLines,
} from './words'

export function ItemsList({
  kind,
  workers,
  sources,
  sourceProblems,
  visible,
  onSelect,
}: {
  kind: ItemKind
  workers: readonly string[]
  sources: readonly WorkerSource[]
  /** The workers whose accounts couldn't be read. */
  sourceProblems: readonly (Problem & { worker: string })[]
  visible: boolean
  onSelect: (row: ItemRow) => void
}) {
  const queries = useQueryClient()
  const [view, setView] = useKeptView(kind)
  const text = wordsOf(view)
  const { source } = view
  const asked = source
    ? sources.filter(
        ({ worker, id }) => worker === source.worker && id === source.id,
      )
    : sources
  const askedWorkers = source ? [source.worker] : workers

  // The rows at hand are narrowed while somebody types; the services are
  // asked once the words stand still.
  const query = useSettled(view.query, 250)
  const list = useItemList(
    requestOf(kind, { ...view, query }),
    askedWorkers,
    visible,
  )
  const { pages, isLoadingMore, moreFailed, hasMore, loadMore } = list
  const isAnswered = !list.isPlaceholderData && query === view.query

  const now = useRelativeClock(0)
  useDateTimeFormat()
  // When a worker's list fails as well, that says enough.
  const problems = [
    ...list.problems,
    ...sourceProblems.filter(
      ({ worker }) => !list.problems.some((known) => known.worker === worker),
    ),
  ]
  const lines = problemLines(asked, { problems, late: list.late }, now)
  const left = unsupportedLines(list.unsupported, sources)

  const rows = isAnswered ? list.rows : narrowRows(list.rows, text)
  const groups = groupRows(kind, rows, sources).map((group) => ({
    ...group,
    rows: sortRows(group.rows, view.sort, group.key === 'authored', text),
  }))

  const showService =
    new Set(sources.map(({ provider, host }) => `${provider}\n${host}`)).size >
    1
  const serviceOf = (row: ItemRow) => {
    if (!showService) return undefined
    const its = sources.find(
      ({ worker, host }) => worker === row.worker && host === row.host,
    )
    return its ? sourceName(its, sources) : row.host
  }

  const clear = () => setView(cleared(kind, view))

  return (
    <div className="@container/item-list flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-col gap-2 px-3 pt-3 pb-2">
        <ListToolbar
          kind={kind}
          view={view}
          sources={sources}
          onChange={setView}
        />
        <ProblemStrip lines={lines} />
        {left.map((line) => (
          <p key={line} role="status" className="px-3 text-xs text-ink-faint">
            {line}
          </p>
        ))}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto pt-2 pb-6">
        {rows.length > 0 ? (
          <>
            <ItemGroups
              groups={groups}
              text={text}
              serviceOf={serviceOf}
              onSelect={onSelect}
            />
            {hasMore ? (
              <div className="flex flex-col items-center gap-1.5 px-3 pt-4 text-xs text-ink-faint">
                {moreFailed ? (
                  <p role="alert">
                    More could not be loaded. What is here stays.
                  </p>
                ) : null}
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={isLoadingMore}
                  onClick={loadMore}
                >
                  {isLoadingMore
                    ? 'Loading…'
                    : moreFailed
                      ? 'Try again'
                      : `Load more ${nounOf(kind)}`}
                </Button>
                {sortsLoadedRows(view.sort) ? (
                  <p>
                    In order among the {list.rows.length} loaded so far. There
                    are more.
                  </p>
                ) : null}
              </div>
            ) : null}
          </>
        ) : list.isPending || !isAnswered ? (
          <ListGhost
            caption={
              text ? `Searching for “${text}”` : `Loading ${nounOf(kind)}`
            }
          />
        ) : (
          <EmptyList
            kind={kind}
            reason={emptyReason(pages, lines.length, isNarrowed(view))}
            query={text}
            onClear={clear}
            onLoadMore={hasMore && !isLoadingMore ? loadMore : undefined}
            onRetry={() => {
              void lookAgain(queries, ['items', 'sources'])
              void list.refetch()
            }}
          />
        )}
      </div>
    </div>
  )
}
