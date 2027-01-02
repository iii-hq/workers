// From T3 Code (MIT), see ade/NOTICE.
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { useQueryClient } from '@tanstack/react-query'
import { useCallback, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import { lookAgain } from '../api/fresh'
import { askedFor, isOn, placeOf } from '../api/places'
import { useItemsChange, type WorkerSource } from '../api/queries'
import { useItemList } from '../api/use-item-list'
import type { ItemKind, ItemRow, Problem } from '../types'
import { itemAt, type OpenItem } from './address'
import { EmptyList, ListGhost } from './EmptyList'
import { placesToChoose } from './FiltersMenu'
import { ItemGroups } from './ItemGroups'
import { useKeptView } from './kept'
import { ListToolbar } from './ListToolbar'
import { PlacePicker } from './PlacePicker'
import { ProblemStrip } from './ProblemStrip'
import { parseQuery } from './query'
import { findRow, type Group, groupRows, narrowRows, sortRows } from './rows'
import { NOTHING_SEEN, remember } from './seen'
import { useSettled } from './use-settled'
import {
  changedTo,
  cleared,
  filtersOf,
  isNarrowed,
  isTold,
  mineOf,
  needsPlaces,
  requestOf,
  sortsLoadedRows,
  type View,
} from './view'
import {
  emptyReason,
  nounOf,
  problemLines,
  sourceName,
  unsupportedLines,
} from './words'
import { YouChanged } from './YouChanged'

const openRow = (row: ItemRow): OpenItem => ({
  worker: row.worker,
  id: row.id,
  row,
})

const NOBODY: string[] = []

export function ItemsList({
  kind,
  workers,
  sources,
  sourceProblems,
  readsSources = false,
  watching = NOBODY,
  visible,
  selected,
  onSelect,
}: {
  kind: ItemKind
  workers: readonly string[]
  sources: readonly WorkerSource[]
  /** The workers whose accounts couldn't be read. */
  sourceProblems: readonly (Problem & { worker: string })[]
  /** The accounts aren't all here yet. */
  readsSources?: boolean
  /** The workers that look after lists by themselves. */
  watching?: readonly string[]
  visible: boolean
  selected: OpenItem | null
  onSelect: (item: OpenItem) => void
}) {
  const queries = useQueryClient()
  const [view, keepView] = useKeptView(kind)
  const setView = (next: View) => keepView(changedTo(view, next))
  const typed = parseQuery(view.query, kind)
  const { source } = view
  const asked = source
    ? sources.filter(
        ({ worker, id }) => worker === source.worker && id === source.id,
      )
    : sources
  const askedWorkers = askedFor(
    source ? [source.worker] : workers,
    asked,
    view.places,
  )
  const waitsForSources = readsSources && view.places.length > 0
  const notAsked = readsSources
    ? []
    : view.places.filter((place) => !asked.some((one) => isOn(one, place)))

  // The rows at hand are narrowed while somebody types; the services are
  // asked once the words stand still.
  const query = useSettled(view.query, 250)
  const choosesPlaces = needsPlaces(view, typed)
  const heard = useItemsChange(
    askedWorkers.map(({ worker, places }) => ({
      worker,
      args: {
        kinds: [kind],
        ...(places ? { places: places.map(placeOf) } : {}),
      },
    })),
    visible,
  )
  const list = useItemList(
    requestOf(kind, { ...view, query }, parseQuery(query, kind)),
    askedWorkers,
    visible,
    isTold(view, typed)
      ? watching.filter((worker) => heard.has(worker))
      : NOBODY,
  )
  const { pages, isLoadingMore, moreFailed, hasMore, loadMore } = list
  const isAnswered = !list.isPlaceholderData && query === view.query

  const [seen, setSeen] = useState(NOTHING_SEEN)
  const remembered = remember(seen, list.rows)
  if (remembered !== seen) setSeen(remembered)

  const now = useRelativeClock(0)
  useDateTimeFormat()
  // Without its accounts the filters can't say what a worker takes. When its
  // list fails as well, that says enough.
  const problems = [
    ...list.problems,
    ...sourceProblems.filter(
      ({ worker }) => !list.problems.some((known) => known.worker === worker),
    ),
  ]
  const lines = problemLines(asked, { problems, late: list.late }, now)
  const left = [
    ...(notAsked.length > 0
      ? [
          `Not looked at: ${notAsked.map(({ host, scope }) => `${scope} (${host})`).join(', ')}. None of the accounts asked is there.`,
        ]
      : []),
    ...unsupportedLines(list.unsupported, sources),
    ...(typed.dropped.length > 0
      ? [`Not used, this list has no filter for it: ${typed.dropped.join(' ')}`]
      : []),
  ]

  const rows = isAnswered
    ? list.rows
    : narrowRows(list.rows, {
        state: view.state,
        places: view.places,
        filters: filtersOf(view, typed),
        text: typed.text,
      })
  const mine = mineOf(view, typed)
  const isGrouped = mine === 'any' || mine === 'all'
  const groups: Group[] = (
    isGrouped
      ? groupRows(kind, rows, sources)
      : [{ key: 'only', rows } as Group]
  ).map((group) => ({
    ...group,
    rows: sortRows(
      group.rows,
      view.sort,
      group.key === 'authored' || (group.key === 'only' && mine === 'author'),
      typed.text,
    ),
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

  const openThis = useCallback(
    (row: ItemRow) => onSelect(openRow(row)),
    [onSelect],
  )
  const clear = () => setView(cleared(kind, view))

  return (
    <div className="@container/item-list flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-col gap-2 px-3 pt-3 pb-2">
        <ListToolbar
          kind={kind}
          view={view}
          typed={typed}
          seen={remembered}
          workers={askedWorkers}
          sources={sources}
          asked={asked}
          onChange={setView}
          onOpen={(text) => {
            const row = findRow(list.rows, text)
            const found = row ? openRow(row) : itemAt(text, sources)
            if (found) onSelect(found)
            return found !== null
          }}
        />
        <ProblemStrip lines={lines} />
        <YouChanged
          kind={kind}
          visible={visible}
          now={now}
          onSelect={onSelect}
        />
        {left.map((line) => (
          <p key={line} role="status" className="px-3 text-xs text-ink-faint">
            {line}
          </p>
        ))}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto pt-2 pb-6">
        {choosesPlaces ? (
          <PlacePicker
            kind={kind}
            places={placesToChoose(remembered, asked, [])}
            onChoose={(places) => setView({ ...view, places })}
            onBack={() => setView({ ...view, mine: 'any' })}
          />
        ) : rows.length > 0 ? (
          <>
            <ItemGroups
              groups={groups}
              text={typed.text}
              selected={selected}
              serviceOf={serviceOf}
              // By what was asked for, not by the rows: a search doesn't make
              // the name come and go.
              showScope={view.places.length !== 1}
              onSelect={openThis}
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
        ) : waitsForSources || list.isPending || !isAnswered ? (
          <ListGhost
            caption={
              typed.text
                ? `Searching for “${typed.text}”`
                : `Loading ${nounOf(kind)}`
            }
          />
        ) : (
          <EmptyList
            kind={kind}
            reason={emptyReason(
              pages,
              lines.length + notAsked.length,
              isNarrowed(view),
            )}
            query={typed.text}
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
