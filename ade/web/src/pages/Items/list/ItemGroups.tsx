// From T3 Code (MIT), see ade/NOTICE.
import {
  Eye,
  type IconComponent,
  PenLine,
  UserRound,
  Users,
} from '@iii-workers/icons'
import { Fragment, useDeferredValue } from 'react'
import { Separator } from '@/components/shadcn/separator'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import { formatRelative } from '@/lib/relative-age'
import type { ItemRow } from '../types'
import { isSame, type OpenItem } from './address'
import { SharedHints } from './hint'
import { ItemListRow } from './ItemListRow'
import { FOUND_ELSEWHERE, type Group, matchScore } from './rows'

const ICONS: Record<Group['key'], IconComponent | null> = {
  authored: PenLine,
  review: Eye,
  assigned: UserRound,
  others: Users,
  only: null,
}

const FIRST_ROWS = 24

function firstOf(groups: readonly Group[]): Group[] {
  let left = FIRST_ROWS
  return groups.flatMap((group) => {
    const rows = group.rows.slice(0, left)
    left -= rows.length
    return rows.length > 0 ? [{ ...group, rows }] : []
  })
}

export function ItemGroups({
  groups,
  text,
  selected,
  serviceOf,
  showScope,
  onSelect,
}: {
  groups: readonly Group[]
  /** What was searched for. */
  text: string
  selected: OpenItem | null
  /** The service's name, or nothing when there is only one. */
  serviceOf: (row: ItemRow) => string | undefined
  showScope: boolean
  onSelect: (row: ItemRow) => void
}) {
  // A first screenful, and the rest right after: opening the page doesn't
  // wait for 500 rows.
  const shown = useDeferredValue(groups, firstOf(groups))
  const counts = new Map(groups.map(({ key, rows }) => [key, rows.length]))
  const now = useRelativeClock(0)
  return (
    <SharedHints>
      <div className="flex flex-col gap-3">
        {shown.map(({ key, label, rows }) => {
          const Icon = ICONS[key]
          return (
            <section key={key} aria-label={label}>
              {label ? (
                <div className="flex items-center gap-2 px-3 pb-1 text-xs font-medium text-ink-faint">
                  {Icon ? (
                    <Icon aria-hidden className="size-4 shrink-0" />
                  ) : null}
                  <h2 className="shrink-0">{label}</h2>
                  <span className="shrink-0 tabular-nums">
                    {counts.get(key) ?? rows.length}
                  </span>
                  <Separator className="min-w-2 flex-1" />
                </div>
              ) : null}
              {rows.map((row, index) => (
                <Fragment key={row.id}>
                  {index > 0 ? <Separator /> : null}
                  <ItemListRow
                    row={row}
                    age={formatRelative(Date.parse(row.updated_at), now)}
                    selected={isSame(row, selected)}
                    service={serviceOf(row)}
                    showScope={showScope}
                    foundElsewhere={
                      text !== '' && matchScore(row, text) <= FOUND_ELSEWHERE
                    }
                    onSelect={onSelect}
                  />
                </Fragment>
              ))}
            </section>
          )
        })}
      </div>
    </SharedHints>
  )
}
