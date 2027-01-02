// From T3 Code (MIT), see ade/NOTICE.
import { Skeleton } from '@/components/ui/Skeleton'
import type { ItemRow } from '../types'
import { Crumbs } from './Crumbs'
import { HeaderFacts } from './HeaderFacts'

const WIDTHS = ['w-2/5', 'w-1/3', 'w-1/2', 'w-1/4']

export function PeopleGhost() {
  return (
    <div role="status" aria-label="Loading names" className="space-y-1 p-1">
      {WIDTHS.map((width) => (
        <div key={width} className="flex h-7 items-center gap-2 px-1">
          <Skeleton className="size-4" />
          <span className={width}>
            <Skeleton className="h-3 w-full" />
          </span>
        </div>
      ))}
    </div>
  )
}

function ConversationGhost() {
  return (
    <div className="space-y-4 px-4 py-2">
      {WIDTHS.slice(1).map((width) => (
        <div key={width} className="flex items-start gap-2">
          <Skeleton className="size-5 shrink-0" />
          <div className="flex flex-1 flex-col gap-1.5">
            <span className={width}>
              <Skeleton className="h-3 w-full" />
            </span>
            <Skeleton className="h-3 w-full" />
            <Skeleton className="h-3 w-4/5" />
          </div>
        </div>
      ))}
    </div>
  )
}

/** The row's own words at once, and where the rest will be. */
export function DetailGhost({ row }: { row?: ItemRow }) {
  return (
    <div role="status" aria-label="Loading" className="min-h-0 flex-1">
      {row ? (
        <HeaderFacts
          item={row}
          title={
            <h2 dir="auto" className="text-base font-semibold wrap-anywhere">
              {row.title}
            </h2>
          }
        />
      ) : (
        <div className="flex flex-col gap-3 px-4 py-3">
          <Skeleton className="h-4 w-3/5" />
          <Skeleton className="h-3 w-2/5" />
        </div>
      )}
      <ConversationGhost />
    </div>
  )
}

/** The head of an item that isn't read yet, or can't be. */
export function RowCrumbs({ row }: { row?: ItemRow }) {
  return row ? <Crumbs item={row} condensed={false} /> : <span />
}
