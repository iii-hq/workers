// What the check found, as a card that is built to grow: a header with its counts (filters and a find box once there
// are more than a few), one fold per group (what locks Deploy first, or a quiet row saying nothing does), five of a group then "Show more", the list
// scrolling with its group heads pinned, and the one in evidence beside it.
import { SearchField, SegmentedControl } from '@iii-dev/console-ui'
import { ChevronDown } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { type Mark, MarkIcon } from './marks'
import { plural } from './model'
import { SectionCard } from './parts'

export type FoundGroup = 'lock' | 'nolock' | 'note'
/** What the card needs of a finding to list it; the page keeps the rest. */
export type FoundRow = {
  id: string
  group: FoundGroup
  mark: Mark
  title: string
  where: string
  /** `where` is a location: mono. */
  mono?: boolean
  /** Who fixes it, for a problem (a warning or a note has no owner). */
  owner?: 'you' | 'agent'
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

  const tools = long ? (
    <span className="iii-cloud-cs-ftools">
      <SegmentedControl<FoundFilter>
        variant="radio"
        aria-label="Which findings"
        value={filter}
        onChange={onFilter}
        options={[
          {
            value: 'all',
            label: (
              <>
                All <span className="iii-cloud-seg-n">{rows.length}</span>
              </>
            ),
            icon: false,
          },
          ...groups.map((g) => ({
            value: g.id,
            label: (
              <>
                {g.label} <span className="iii-cloud-seg-n">{count(g.id)}</span>
              </>
            ),
            icon: false as const,
          })),
        ]}
      />
      <SearchField
        className="iii-cloud-find iii-cloud-find-small"
        aria-label="Find in the findings"
        placeholder={`Find in ${rows.length}`}
        value={query}
        onChange={onQuery}
      />
    </span>
  ) : rows.length ? (
    <span className="iii-cloud-desc">
      {locks ? `${locks} of them lock${locks === 1 ? 's' : ''} Deploy` : 'None of them locks Deploy'}
    </span>
  ) : null

  return (
    <SectionCard title="What the check found" count={rows.length} end={tools} flush>
      <div className="iii-cloud-cs-split">
        <div className="iii-cloud-cs-flist">
          <div className="iii-cloud-cs-fscroll">
            {shown.length ? (
              groups.map((g) => {
                const own = shown.filter((r) => r.group === g.id)
                const open = !long || (own.length > 0 && !folded[g.id])
                const at = own.findIndex((r) => r.id === picked)
                const rest = own.length - FIVE
                const all = !!more[g.id] || at >= FIVE
                const seen = open ? (all || rest <= 0 ? own : own.slice(0, FIVE)) : []
                // A long list names every group (an empty one folded away); a short one only the groups it has.
                if (!own.length && !(long && filter === 'all' && !query.trim())) return null
                // Nothing locks Deploy: a quiet row, not a fold that opens nothing.
                if (!own.length && g.id === 'lock')
                  return (
                    <div key={g.id} className="iii-cloud-cs-fgroup">
                      <p className="iii-cloud-cs-clear">
                        <MarkIcon mark="ok" ring decorative />
                        Nothing locks Deploy
                      </p>
                    </div>
                  )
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
                              data-owner={r.owner}
                              onClick={() => onPick(r.id)}
                            >
                              <MarkIcon mark={r.mark} />
                              <span className="iii-cloud-cs-fname">
                                <span>{r.title}</span>
                                <span className="iii-cloud-cs-fwhere" data-mono={r.mono ? '' : undefined}>
                                  {r.where}
                                </span>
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
    </SectionCard>
  )
}
