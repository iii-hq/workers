// What the check found, as a card that is built to grow: a header with its counts (filters and a find box once there
// are more than a few), one fold per group (what locks Deploy first), five of a group then "Show more", the list
// scrolling with its group heads pinned, and the one in evidence beside it.
import { Panel, PanelHeader } from '@iii-dev/console-ui'
import { ChevronDown } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { FilterPill, FindField } from './Find'
import type { Mark } from './marks'
import { plural } from './model'

export type FoundGroup = 'lock' | 'nolock' | 'note'
/** What the card needs of a finding to list it; the page keeps the rest. */
export type FoundRow = {
  id: string
  group: FoundGroup
  mark: Mark
  title: string
  where: string
  explain?: string | null
}
export type FoundFilter = 'all' | FoundGroup

/** A group shows this many rows before "Show more". */
export const FIVE = 5
const NOUN = { lock: 'problem', nolock: 'warning', note: 'note' } as const

/** The findings are filtered (pills) and searched (find box) from this many: with fewer, the header says the sum. */
export const FILTER_FROM = FIVE + 1
export const filtering = (n: number) => n >= FILTER_FROM

/** The rows of a kind (`all`: every one) that have `query` in what the list says of them, in the order they came. */
export function filterFound<T extends FoundRow>(rows: T[], filter: FoundFilter, query: string): T[] {
  const q = query.trim().toLowerCase()
  return rows.filter(
    (r) =>
      (filter === 'all' || r.group === filter) &&
      (!q || [r.title, r.where, r.explain ?? ''].some((t) => t.toLowerCase().includes(q))),
  )
}

export function CheckFound({
  rows,
  shown,
  filter,
  onFilter,
  query,
  onQuery,
  picked,
  onPick,
  mark,
  fixAll,
  empty,
  detail,
}: {
  /** Every finding. */
  rows: FoundRow[]
  /** The ones the filter and the find box leave. */
  shown: FoundRow[]
  filter: FoundFilter
  onFilter: (f: FoundFilter) => void
  query: string
  onQuery: (q: string) => void
  /** The finding in evidence (its `id`), if one is. */
  picked: string | null
  onPick: (id: string) => void
  mark: (m: Mark) => ReactNode
  fixAll?: ReactNode
  /** What the list says with nothing to list. */
  empty: string
  detail: ReactNode
}) {
  const long = filtering(rows.length)
  const count = (g: FoundGroup) => rows.filter((r) => r.group === g).length
  const locks = count('lock')
  // A fold is the person's; "Show more" opens the rest of a group (not of what locks Deploy), and one in evidence is never behind it.
  const [folded, setFolded] = useState<Partial<Record<FoundGroup, boolean>>>({})
  const [more, setMore] = useState<Partial<Record<FoundGroup, boolean>>>({})
  const groups: { id: FoundGroup; label: string }[] = [
    { id: 'lock', label: 'Locks Deploy' },
    { id: 'nolock', label: long ? 'Warnings' : "Doesn't lock Deploy" },
    { id: 'note', label: 'Notes' },
  ]

  return (
    <Panel className="iii-cloud-panel iii-cloud-cs-found-card" role="region" aria-label="What the check found">
      <PanelHeader className="iii-cloud-panel-head">
        <span className="iii-cloud-row">
          <h2>What the check found</h2>
          <span className="iii-cloud-count">{rows.length}</span>
        </span>
        {long ? (
          <span className="iii-cloud-cs-ftools">
            <FilterPill on={filter === 'all'} count={rows.length} onClick={() => onFilter('all')}>
              All
            </FilterPill>
            {groups.map((g) => (
              <FilterPill key={g.id} on={filter === g.id} count={count(g.id)} onClick={() => onFilter(g.id)}>
                {g.label}
              </FilterPill>
            ))}
            <FindField
              small
              live
              label="Find in the findings"
              placeholder={`Find in ${rows.length}`}
              value={query}
              onCommit={onQuery}
            />
          </span>
        ) : rows.length ? (
          <span className="iii-cloud-desc">
            {locks ? `${locks} of them lock${locks === 1 ? 's' : ''} Deploy` : 'None of them locks Deploy'}
          </span>
        ) : null}
      </PanelHeader>
      <div className="iii-cloud-cs-split">
        <div className="iii-cloud-cs-flist">
          {fixAll ? <div className="iii-cloud-cs-fixall">{fixAll}</div> : null}
          <div className="iii-cloud-cs-fscroll">
            {shown.length ? (
              groups.map((g) => {
                const own = shown.filter((r) => r.group === g.id)
                const open = !long || (own.length > 0 && !folded[g.id])
                const at = own.findIndex((r) => r.id === picked)
                // What locks Deploy is never behind "Show more": the person has all of it in front of them.
                const rest = g.id === 'lock' ? 0 : own.length - FIVE
                const all = !!more[g.id] || at >= FIVE
                const seen = open ? (all || rest <= 0 ? own : own.slice(0, FIVE)) : []
                // A long list names every group (an empty one folded away); a short one only the groups it has.
                if (!own.length && !(long && filter === 'all' && !query.trim())) return null
                return (
                  <div key={g.id} className="iii-cloud-cs-fgroup">
                    {long ? (
                      <button
                        type="button"
                        className="iii-cloud-cs-fhead"
                        aria-expanded={open}
                        onClick={() => setFolded({ ...folded, [g.id]: open })}
                      >
                        <ChevronDown aria-hidden />
                        {g.label}
                        <span>{`· ${own.length}`}</span>
                      </button>
                    ) : (
                      <h3>{`${g.label} · ${own.length}`}</h3>
                    )}
                    {open ? (
                      <ul>
                        {seen.map((r) => (
                          <li key={r.id}>
                            <button
                              type="button"
                              className="iii-cloud-cs-found"
                              aria-current={picked === r.id ? 'true' : undefined}
                              onClick={() => onPick(r.id)}
                            >
                              {mark(r.mark)}
                              <span className="iii-cloud-cs-fname">
                                <span>{r.title}</span>
                                <span className="iii-cloud-cs-fwhere">{r.where}</span>
                              </span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    ) : null}
                    {open && rest > 0 && !all ? (
                      <button
                        type="button"
                        className="iii-cloud-cs-fmore"
                        onClick={() => setMore({ ...more, [g.id]: true })}
                      >
                        {`Show ${rest} more ${plural(rest, NOUN[g.id]).replace(/^\d+ /, '')}`}
                      </button>
                    ) : null}
                  </div>
                )
              })
            ) : (
              <p className="iii-cloud-cs-foot iii-cloud-cs-none">{rows.length ? 'Nothing matches.' : empty}</p>
            )}
          </div>
        </div>
        <section id="iii-cloud-cs-detail" className="iii-cloud-cs-detailpane" aria-labelledby="iii-cloud-cs-dh">
          {detail}
        </section>
      </div>
    </Panel>
  )
}
