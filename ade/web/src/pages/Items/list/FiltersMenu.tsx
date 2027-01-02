// From T3 Code (MIT), see ade/NOTICE.
import { Eye, FolderGit2, ListFilter, Tag, UserRound } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import {
  type Asked,
  isOn,
  type Place,
  placeKey,
  samePlace,
} from '../api/places'
import type { WorkerSource } from '../api/queries'
import type { ItemFilters, ItemKind } from '../types'
import { CandidateMenu } from './CandidateMenu'
import { MenuText, RadioSubmenu } from './MenuParts'
import { ALL, FIXED_FILTERS, fixedValue, MINE, STATES } from './options'
import { type ParsedQuery, withoutFilters, withoutTyped } from './query'
import type { Seen } from './seen'
import {
  cleared,
  filterCount,
  filtersOf,
  mineOf,
  ownView,
  type View,
  withFilter,
} from './view'
import { placeName } from './words'

const PEOPLE = [
  { field: 'author', label: 'Author', Icon: UserRound },
  { field: 'assignee', label: 'Assignee', Icon: UserRound },
  { field: 'reviewer', label: 'Reviewer', Icon: Eye },
] as const

/** Those chosen, and those of the rows seen so far that can be asked for. */
export const placesToChoose = (
  seen: Seen,
  sources: readonly WorkerSource[],
  chosen: readonly Place[],
) =>
  [
    ...new Map(
      [
        ...chosen,
        ...seen.places.filter((place) =>
          sources.some((source) => isOn(source, place)),
        ),
      ].map((place) => [placeKey(place), place]),
    ).values(),
  ].sort(
    (a, b) => a.scope.localeCompare(b.scope) || a.host.localeCompare(b.host),
  )

export function FiltersMenu({
  kind,
  view,
  typed,
  seen,
  workers,
  sources,
  onChange,
}: {
  kind: ItemKind
  view: View
  typed: ParsedQuery
  seen: Seen
  workers: readonly Asked[]
  /** Those the list asks: all, or the chosen one. */
  sources: readonly WorkerSource[]
  onChange: (view: View) => void
}) {
  const count = filterCount(view)
  const isTyped = !!typed.mine || Object.keys(typed.filters).length > 0
  // What is typed counts, so the menu shows it in place of its own value.
  const filters = filtersOf(view, typed)
  const set = <Name extends keyof ItemFilters>(
    name: Name,
    value: ItemFilters[Name] | undefined,
  ) =>
    onChange(
      withFilter(
        { ...view, query: withoutTyped(view.query, name) },
        name,
        value,
      ),
    )
  const places = placesToChoose(seen, sources, view.places)
  // With places chosen only their hosts are asked, and only theirs are offered.
  // Not those of a service that is left out: its places stay chosen.
  const asked =
    view.places.length > 0
      ? view.places.filter((place) =>
          sources.some((source) => isOn(source, place)),
        )
      : sources
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="secondary">
          <ListFilter aria-hidden />
          Filters
          {count > 0 ? (
            <span className="rounded-full bg-surface px-1.5 text-xs text-ink-faint tabular-nums">
              {count}
            </span>
          ) : null}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-72">
        <RadioSubmenu
          label="State"
          value={view.theirs ? null : view.state}
          options={STATES[kind]}
          sources={sources}
          onChange={(state) => onChange({ ...ownView(view), state })}
        />
        <RadioSubmenu
          label="Whose"
          value={view.theirs ? null : mineOf(view, typed)}
          options={MINE[kind]}
          sources={sources}
          onChange={(mine) =>
            onChange({
              ...ownView(view),
              query: withoutTyped(view.query, 'mine'),
              mine,
            })
          }
        />
        <DropdownMenuSub>
          <DropdownMenuSubTrigger>
            <MenuText
              Icon={FolderGit2}
              label="Place"
              value={
                view.places.length > 1
                  ? `${view.places.length} chosen`
                  : view.places[0]
                    ? placeName(view.places[0], places)
                    : 'All'
              }
            />
          </DropdownMenuSubTrigger>
          <DropdownMenuSubContent className="max-w-80">
            {places.map((place) => (
              <DropdownMenuCheckboxItem
                key={placeKey(place)}
                checked={view.places.some((one) => samePlace(one, place))}
                closeOnClick={false}
                onCheckedChange={(on) =>
                  onChange({
                    ...view,
                    places: on
                      ? [...view.places, place]
                      : view.places.filter((one) => !samePlace(one, place)),
                  })
                }
              >
                <span dir="auto" className="truncate">
                  {placeName(place, places)}
                </span>
              </DropdownMenuCheckboxItem>
            ))}
            <p className="px-1.5 py-1 text-xs text-ink-faint">
              {places.length > 0
                ? 'From the rows loaded'
                : 'No rows are loaded to take a place from'}
            </p>
          </DropdownMenuSubContent>
        </DropdownMenuSub>
        <DropdownMenuSeparator />
        {PEOPLE.map(({ field, label, Icon }) =>
          field === 'reviewer' && kind === 'issue' ? null : (
            <CandidateMenu
              key={field}
              kind={kind}
              field={field}
              needs={field}
              label={label}
              Icon={Icon}
              chosen={filters[field] ? [filters[field]] : []}
              // Two hosts can have the same id for two people.
              seen={
                field === 'reviewer'
                  ? []
                  : seen[field].filter((one) =>
                      asked.some((where) => isOn(where, one)),
                    )
              }
              workers={workers}
              sources={sources}
              onChange={([id]) => set(field, id)}
            />
          ),
        )}
        <CandidateMenu
          kind={kind}
          field="label"
          needs="labels"
          label="Labels"
          Icon={Tag}
          chosen={filters.labels ?? []}
          several
          seen={seen.label}
          workers={workers}
          sources={sources}
          onChange={(labels) => set('labels', labels)}
        />
        {kind === 'pull_request'
          ? FIXED_FILTERS.map(({ name, label, options }) => (
              <RadioSubmenu
                key={name}
                label={label}
                value={String(filters[name] ?? ALL)}
                options={options}
                sources={sources}
                needs={{ in: 'filters', name }}
                onChange={(value) => set(name, fixedValue(name, value))}
              />
            ))
          : null}
        {count > 0 || isTyped ? (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              onClick={() =>
                onChange({
                  ...cleared(kind, view),
                  query: withoutFilters(view.query),
                })
              }
            >
              Clear filters
            </DropdownMenuItem>
          </>
        ) : null}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
