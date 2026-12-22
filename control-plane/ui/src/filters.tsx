/** What filters and sorts the tree, beside the counts: one search, one lens, one Filters menu, one sort. */

import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
  IconButton,
  SearchField,
  SegmentedControl,
} from '@iii-dev/console-ui'
import { ArrowDown, ArrowUpDown, ChevronDown, ListFilter, Search, X } from '@iii-workers/icons'
import { useState } from 'react'
import { STARTED_BY_FILTER } from './company'
import { type GroupBy, GROUP_BY } from './model-messages'
import { activeFilterCount, type Filters, KIND_FILTER, type KindFilter, NO_FILTERS, SORTS } from './model-work'

function Choice<T extends string>({ label, value, options, onChange }: { label: string; value: T; options: readonly { value: T; label: string }[]; onChange: (v: T) => void }) {
  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger>{label}</DropdownMenuSubTrigger>
      <DropdownMenuSubContent>
        <DropdownMenuRadioGroup value={value} onValueChange={(v) => onChange(v as T)}>
          {options.map((o) => (
            <DropdownMenuRadioItem key={o.value} value={o.value}>
              {o.label}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuSubContent>
    </DropdownMenuSub>
  )
}

export interface FilterBarProps {
  filters: Filters
  onFilters: (f: Filters) => void
  projects: readonly { id: string; name: string }[]
  /** What waits in Messages. */
  messages: number
  phone: boolean
  groupBy: GroupBy
  onGroupBy: (by: GroupBy) => void
}

export function FilterBar({ filters, onFilters, projects, messages, phone, groupBy, onGroupBy }: FilterBarProps) {
  const [searching, setSearching] = useState(false)
  const set = (patch: Partial<Filters>) => onFilters({ ...filters, ...patch })
  const n = activeFilterCount(filters)
  const sort = SORTS.find((s) => s.value === filters.sort)
  const open = searching || filters.search !== ''
  const field = open && (
    <SearchField
      className={`cp-fs-find ${phone ? 'is-row' : ''}`}
      aria-label="Search the work"
      placeholder="Name, command, port or project"
      value={filters.search}
      onChange={(v) => set({ search: v })}
      onBlur={() => filters.search === '' && setSearching(false)}
      autoFocus={searching}
    />
  )
  const lenses: { value: Filters['show']; word: string; n: number }[] = [
    { value: 'all', word: 'All', n: 0 },
    { value: 'messages', word: 'Messages', n: messages },
  ]
  const filterMenu = (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        {phone ? (
          <IconButton label={n > 0 ? `Filters, ${n} on` : 'Filters'} size="touch" variant="ghost" className={n > 0 || filters.show !== 'all' ? 'is-set' : undefined}>
            <ListFilter size={16} />
          </IconButton>
        ) : (
          <Button size="sm" variant="secondary" className={n > 0 ? 'is-set' : undefined}>
            <ListFilter size={16} />
            {n > 0 ? `Filters · ${n}` : 'Filters'}
            <ChevronDown size={16} />
          </Button>
        )}
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {phone && (
          <>
            <DropdownMenuLabel>Show</DropdownMenuLabel>
            <DropdownMenuRadioGroup value={filters.show} onValueChange={(v) => set({ show: v as Filters['show'] })}>
              {lenses.map((l) => (
                <DropdownMenuRadioItem key={l.value} value={l.value}>
                  {l.n > 0 ? `${l.word} · ${l.n}` : l.word}
                </DropdownMenuRadioItem>
              ))}
            </DropdownMenuRadioGroup>
            <DropdownMenuSeparator />
          </>
        )}
        <Choice label="Project" value={filters.project} options={[{ value: 'all', label: 'All projects' }, ...projects.map((p) => ({ value: p.id, label: p.name }))]} onChange={(v) => set({ project: v })} />
        <Choice<KindFilter> label="Kind" value={filters.kind} options={KIND_FILTER} onChange={(v) => set({ kind: v })} />
        <Choice<Filters['startedBy']> label="Started by" value={filters.startedBy} options={STARTED_BY_FILTER} onChange={(v) => set({ startedBy: v })} />
        {filters.show === 'messages' && <Choice<GroupBy> label="Group by" value={groupBy} options={GROUP_BY} onChange={onGroupBy} />}
        {phone && <Choice<Filters['sort']> label="Sort" value={filters.sort} options={SORTS} onChange={(v) => set({ sort: v })} />}
        {(n > 0 || filters.project !== 'all') && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem onSelect={() => onFilters({ ...NO_FILTERS, show: filters.show, sort: filters.sort })}>Clear filters</DropdownMenuItem>
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
  if (phone) {
    return (
      <>
        <div className="cp-fs-filters" role="group" aria-label="Filter and sort the work">
          <IconButton label="Search the work" size="touch" variant="ghost" aria-pressed={open} onClick={() => setSearching(!searching)}>
            <Search size={16} />
          </IconButton>
          {filterMenu}
        </div>
        {field}
      </>
    )
  }
  return (
    <div className="cp-fs-filters" role="group" aria-label="Filter and sort the work">
      {field || (
        <IconButton label="Search the work" size="md" variant="secondary" onClick={() => setSearching(true)}>
          <Search size={16} />
        </IconButton>
      )}
      <SegmentedControl<Filters['show']>
        aria-label="Show"
        variant="radio"
        value={filters.show}
        onChange={(v) => set({ show: v })}
        options={lenses.map((l) => ({
          value: l.value,
          icon: false as const,
          label: (
            <>
              {l.word}
              {l.n > 0 && <span className="cp-fs-n">{l.n}</span>}
            </>
          ),
        }))}
      />
      {filterMenu}
      {filters.show === 'all' &&
        (filters.sort === 'tree' ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button size="sm" variant="secondary" aria-label="Sort: Tree">
                <ArrowUpDown size={16} />
                Tree
                <ChevronDown size={16} />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuLabel>Sort</DropdownMenuLabel>
              <DropdownMenuRadioGroup value={filters.sort} onValueChange={(v) => set({ sort: v as Filters['sort'] })}>
                {SORTS.map((o) => (
                  <DropdownMenuRadioItem key={o.value} value={o.value}>
                    {o.label}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : (
          <Button size="sm" variant="secondary" className="is-set" aria-label={`Sorted: ${sort?.label}. Back to the tree`} onClick={() => set({ sort: 'tree' })}>
            <ArrowDown size={16} />
            {sort?.label}
            <X size={16} />
          </Button>
        ))}
    </div>
  )
}
