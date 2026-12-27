// From T3 Code (MIT), see ade/NOTICE.
import { ArrowUpDown, Plug } from '@iii-workers/icons'
import { ProviderIcon } from '@/components/chat/ProviderIcon'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import { SearchField } from '@/components/ui/SearchField'
import type { Asked } from '../api/places'
import type { WorkerSource } from '../api/queries'
import type { ItemKind } from '../types'
import { FiltersMenu } from './FiltersMenu'
import { MenuText, RadioRows } from './MenuParts'
import { ALL, SORTS } from './options'
import type { ParsedQuery } from './query'
import { SavedViewsMenu } from './SavedViewsMenu'
import type { Seen } from './seen'
import type { View } from './view'
import { nounOf, sourceName } from './words'

const keyOf = ({ worker, id }: { worker: string; id: string }) =>
  `${worker}\n${id}`

export function ListToolbar({
  kind,
  view,
  typed,
  seen,
  workers,
  sources,
  asked,
  onChange,
}: {
  kind: ItemKind
  view: View
  typed: ParsedQuery
  seen: Seen
  workers: readonly Asked[]
  sources: readonly WorkerSource[]
  /** The sources the list asks now. */
  asked: readonly WorkerSource[]
  onChange: (view: View) => void
}) {
  const sort =
    SORTS[kind].find(({ value }) => value === view.sort) ?? SORTS[kind][0]
  const source = view.source
    ? sources.find((one) => view.source && keyOf(one) === keyOf(view.source))
    : undefined
  return (
    <div className="flex flex-wrap items-center gap-2">
      <SearchField
        className="basis-full @lg/item-list:min-w-48 @lg/item-list:flex-1 @lg/item-list:basis-0"
        value={view.query}
        onChange={(query) => onChange({ ...view, query })}
        placeholder="Search"
        aria-label={`Search ${nounOf(kind)}`}
      />
      <div className="flex flex-wrap items-center gap-2">
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="secondary" aria-label={`Order: ${sort.label}`}>
              <ArrowUpDown aria-hidden />
              <span className="hidden @3xl/item-list:inline">{sort.label}</span>
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <RadioRows
              value={view.sort}
              options={SORTS[kind]}
              sources={asked}
              onChange={(next) => onChange({ ...view, sort: next })}
            />
          </DropdownMenuContent>
        </DropdownMenu>
        <FiltersMenu
          kind={kind}
          view={view}
          typed={typed}
          seen={seen}
          workers={workers}
          sources={asked}
          onChange={onChange}
        />
        <SavedViewsMenu kind={kind} view={view} onApply={onChange} />
        {/* One that is gone can still be the chosen one. */}
        {sources.length > 1 || view.source ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button
                variant="secondary"
                aria-label={`Service: ${source ? sourceName(source, sources) : view.source ? 'not connected' : 'all'}`}
              >
                {source ? (
                  <ProviderIcon
                    providerId={source.provider}
                    label={source.name}
                  />
                ) : (
                  <Plug aria-hidden />
                )}
                <span className="hidden max-w-40 truncate @3xl/item-list:inline">
                  {source
                    ? sourceName(source, sources)
                    : view.source
                      ? 'Not connected'
                      : 'All services'}
                </span>
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuRadioGroup
                value={view.source ? keyOf(view.source) : ALL}
                onValueChange={(key: string) => {
                  const next = sources.find((one) => keyOf(one) === key)
                  onChange({
                    ...view,
                    source: next ? { worker: next.worker, id: next.id } : null,
                  })
                }}
              >
                <DropdownMenuRadioItem value={ALL}>
                  <MenuText Icon={Plug} label="All services" />
                </DropdownMenuRadioItem>
                {sources.map((one) => (
                  <DropdownMenuRadioItem key={keyOf(one)} value={keyOf(one)}>
                    <ProviderIcon
                      providerId={one.provider}
                      label={one.name}
                      className="size-4"
                    />
                    <MenuText
                      label={sourceName(one, sources)}
                      note={one.account ?? undefined}
                    />
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : null}
      </div>
    </div>
  )
}
