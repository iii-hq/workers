// What the check found (canvas b04), a panel built to grow: its head is the filter tabs with their counts and a Find
// field (once there are more than a few findings), one group per kind with a mono-caps head (what locks Deploy first,
// or an all-clear line saying nothing does), five of a group then "Show more", and a row that opens its peek in place.
import { Eyebrow, Kbd, SearchField } from '@iii-dev/console-ui'
import { Check, ChevronDown } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import * as cl from './cloud'
import { type Mark, MarkIcon } from './marks'
import { plural } from './model'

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
  /** The check's code for it (REQUIRED_FALSE_IGNORED), shown after where it is. */
  code?: string | null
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

const LABEL = { lock: 'Locks Deploy', nolock: 'Warnings', note: 'Notes' } as const
const STAMP = { lock: 'Block', nolock: 'Warn', note: 'Note' } as const
const TONE = { lock: 'alert', nolock: 'warn', note: undefined } as const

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
  progress,
  peek,
  clear = true,
}: {
  /** Every finding. */
  rows: FoundRow[]
  /** The ones the filter and the find box leave. */
  shown: FoundRow[]
  filter: FoundFilter
  onFilter: (f: FoundFilter) => void
  query: string
  onQuery: (q: string) => void
  /** The finding that is open (its `id`), if one is; pressing it again closes it. */
  picked: string | null
  onPick: (id: string) => void
  /** What the list says with nothing to list. */
  empty: string
  progress?: ReactNode
  /** What opens under a row: the code around it, how to fix it, its actions. */
  peek: (id: string) => ReactNode
  /** False: what locks nothing should still fail in iii cloud, so no all-clear is said over it. */
  clear?: boolean
}) {
  const long = filtering(rows.length)
  const count = (g: FoundGroup) => rows.filter((r) => r.group === g).length
  const locks = count('lock')
  // A fold is the person's; "Show more" opens the rest of a group (not of what locks Deploy), and one open is never behind it.
  const [folded, setFolded] = useState<Partial<Record<FoundGroup, boolean>>>({})
  const [more, setMore] = useState<Partial<Record<FoundGroup, boolean>>>({})
  const groups: { id: FoundGroup; label: string }[] = [
    { id: 'lock', label: LABEL.lock },
    { id: 'nolock', label: long ? LABEL.nolock : "Doesn't lock Deploy" },
    { id: 'note', label: LABEL.note },
  ]

  const tools = long ? (
    <>
      <cl.FilterTabs<FoundFilter>
        label="Which findings"
        variant="line"
        value={filter}
        onChange={onFilter}
        options={[
          { value: 'all', label: 'All', count: rows.length },
          ...groups.map((g) => ({
            value: g.id,
            label: g.label,
            count: count(g.id),
            tone: g.id === 'lock' && count(g.id) ? ('alert' as const) : undefined,
          })),
        ]}
      />
      <span className="iii-cloud-slashfield" data-slash="own">
        <SearchField
          className="iii-cloud-find iii-cloud-find-small"
          aria-label="Find in the findings"
          placeholder={`Find in ${rows.length}`}
          value={query}
          onChange={onQuery}
        />
        <Kbd>/</Kbd>
      </span>
    </>
  ) : (
    <>
      <span className="iii-cloud-cs-ftitle">
        <Eyebrow>What the check found</Eyebrow>
        <cl.Count>{rows.length}</cl.Count>
      </span>
      {rows.length ? (
        <span className="iii-cloud-desc">
          {locks ? `${locks} of them lock${locks === 1 ? 's' : ''} Deploy` : 'None of them locks Deploy'}
        </span>
      ) : null}
    </>
  )

  return (
    <cl.Panel flush aria-label="What the check found" role="region" className="iii-cloud-cs-found-panel">
      <div className="iii-cloud-cs-fhd">{tools}</div>
      <div className="iii-cloud-cs-flist">
        {/* Nothing locks Deploy: one all-clear line, said whenever the list is not narrowed to something else. */}
        {clear && rows.length && !locks && (filter === 'all' || filter === 'lock') && !query.trim() ? (
          <p className="iii-cloud-cs-clear">
            <Check aria-hidden />
            <b>Nothing locks Deploy.</b>
            <span>Warnings and notes are worth fixing in the repository; deploying doesn't wait for them.</span>
          </p>
        ) : null}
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
            // Nothing locks Deploy: the all-clear line above says it, there is no group to fold.
            if (!own.length && g.id === 'lock') return null
            const title = (
              <>
                <Eyebrow>{g.label}</Eyebrow>
                <cl.Count>{own.length}</cl.Count>
              </>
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
                    {title}
                  </button>
                ) : (
                  <h3 className="iii-cloud-cs-fhead">{title}</h3>
                )}
                {open ? (
                  <ul>
                    {seen.map((r) => (
                      <li key={r.id} className="iii-cloud-cs-fitem" data-open={picked === r.id ? '' : undefined}>
                        <button
                          type="button"
                          className="iii-cloud-cs-found"
                          aria-current={picked === r.id ? 'true' : undefined}
                          aria-expanded={picked === r.id}
                          data-owner={r.owner}
                          onClick={() => onPick(r.id)}
                        >
                          <span className="iii-cloud-cs-fstamp">
                            <cl.Stamp tone={TONE[r.group]}>{STAMP[r.group]}</cl.Stamp>
                            {r.mark === 'work' ? <MarkIcon mark="work" /> : null}
                          </span>
                          <span className="iii-cloud-cs-fname">
                            <span>{r.title}</span>
                            <span className="iii-cloud-cs-fmeta">
                              <span className="iii-cloud-cs-fwhere" data-mono={r.mono ? '' : undefined}>
                                {r.where}
                              </span>
                              {r.code ? <span className="iii-cloud-cs-fcode">{r.code}</span> : null}
                            </span>
                          </span>
                          <ChevronDown className="iii-cloud-cs-fchev" aria-hidden />
                        </button>
                        {picked === r.id ? (
                          <div id="iii-cloud-cs-detail" className="iii-cloud-cs-detailpane">
                            {peek(r.id)}
                          </div>
                        ) : null}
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
        ) : rows.length || !progress ? (
          <p className="iii-cloud-cs-foot iii-cloud-cs-none">{rows.length ? 'Nothing matches.' : empty}</p>
        ) : null}
        {progress}
      </div>
    </cl.Panel>
  )
}
