/**
 * The Work tab, direction B (work-B.md, empresa.md §1): a count sentence with
 * the bulk actions, a filter row, the result slot, the briefing slot, Needs
 * you, the high-CPU panel, one Panel per project with its treegrid, and the
 * Workers panel.
 *
 * Props of `WorkView`:
 * - `snapshot`, `machine`: what `useWork` / `useMachine` give;
 * - `handlers`: what a row asks of the page (`WorkPageHandlers`);
 * - `filters` / `onFilters`: controlled, so the briefing card and the ask bar
 *   can set the Project filter;
 * - `selectedId` / `onSelect`: the row with its detail open;
 * - `columns`: `detail` while the side panel is open (Name, Status, CPU, Memory, ⋯);
 * - `briefing`, `result`: slots for the briefing panel and the result StatusPanel;
 * - `blast`: while a preview is open, the effect on each row (tint and tag);
 * - `dim`, `catchingUp`: the page is unresponsive, or still reconciling;
 * - `onOpenAttention`, `onShowCompleted`-free: finished rows live in each project's fold.
 */

import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuGroup,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
  EmptyState,
  IconButton,
  SearchField,
  SegmentedControl,
  Select,
  Skeleton,
  StatusDot,
  StatusPanel,
} from '@iii-dev/console-ui'
import { Activity, ArrowUpDown, Ellipsis, ListFilter, LoaderCircle, Pause, Plus, Search, SearchX } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { WorkSnapshot } from './api'
import { countSentence, STARTED_BY_FILTER } from './company'
import { type MessageHandlers, MessagesView, OtherMessages } from './messages'
import { type GroupBy, GROUP_BY, isMessageItem, type MessageRowModel, splitMessages } from './model-messages'
import { outsideCount, outsideParts } from './model-outside'
import { OutsideGlyph } from './outside'
import { useWidth } from './media'
import { toneOf, type Tone } from './model'
import {
  activeFilterCount,
  bulkCounts,
  filterWork,
  type Filters,
  flagsOf,
  heavyPanel,
  isFiltered,
  countsAsRunning,
  isScheduled,
  isWorker,
  KIND_FILTER,
  kindPlural,
  type KindFilter,
  NO_FILTERS,
  noMatch,
  SORTS,
  sortRows,
  workGroups,
} from './model-work'
import { NeedsYouPanel } from './needsyou'
import type { ResourcesSummary, ActivitySummary } from './types'
import { type BlastEffect, FlatPanel, OutsidePanel, ProjectPanel, type TreeCtx, type WorkHandlers, WorkersPanel } from './worktree'

export type { Filters, BlastEffect }
export { NO_FILTERS }
export type WorkPageHandlers = Omit<WorkHandlers, 'onShow' | 'projectName'>

/** What the message rows and the message screen ask of the page, beyond what the tree asks. */
export type MessagePageHandlers = Omit<MessageHandlers, 'host' | 'projects' | 'onChanged'>

const TONE_DOT = { run: 'accent', wait: 'warn', fail: 'alert', queued: 'ink', unknown: 'ghost', done: 'ok', paused: 'warn' } as const

/** The dot of an activity's state, for the detail and the preview. */
export function ToneDot({ activity }: { activity: Pick<ActivitySummary, 'observed_state'> }) {
  const tone: Tone = toneOf(activity)
  return <StatusDot tone={TONE_DOT[tone]} pulse={tone === 'wait'} />
}

export interface WorkViewProps {
  snapshot: WorkSnapshot
  machine: ResourcesSummary | null
  handlers: WorkPageHandlers
  filters: Filters
  onFilters: (next: Filters) => void
  selectedId: string | null
  onSelect: (id: string | null) => void
  onOpenAttention: () => void
  columns?: 'full' | 'detail'
  briefing?: ReactNode
  result?: ReactNode
  blast?: ReadonlyMap<string, { effect: BlastEffect; text: string }> | null
  dim?: boolean
  catchingUp?: boolean
  /** The messages: opening one, its channel, and which channels are disconnected. */
  messageHandlers: MessagePageHandlers
  /** The open message items as rows, read once by the page. */
  messageRows: MessageRowModel[]
  /** Held by the page so it survives the drill-in. */
  groupBy: GroupBy
  onGroupBy: (by: GroupBy) => void
  /** The Outside iii part cannot list processes (the sample failed). */
  outsideProblem?: 'cant_list' | null
  /** Docker is installed and not answering. */
  dockerDown?: boolean
}

// --- the keyboard: one treegrid widget, no document listeners ------------------------------

function rowsIn(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>('[data-row]')].filter((el) => el.offsetParent !== null || el.getClientRects().length > 0)
}

/** Roving tabindex over every `[data-row]`, and ↑ ↓ → ← Home End Enter on the widget. */
function useTreeKeys(root: React.RefObject<HTMLDivElement | null>) {
  const active = useRef<string | null>(null)
  useEffect(() => {
    const el = root.current
    if (!el) return
    const rows = rowsIn(el)
    const keep = rows.find((r) => r.dataset.key === active.current) ?? rows[0]
    for (const r of el.querySelectorAll<HTMLElement>('[data-row]')) r.tabIndex = r === keep ? 0 : -1
  })
  const focusRow = (el: HTMLElement | undefined) => {
    if (!el) return
    active.current = el.dataset.key ?? null
    el.focus()
  }
  const onFocus = (event: React.FocusEvent<HTMLElement>) => {
    const row = (event.target as HTMLElement).closest<HTMLElement>('[data-row]')
    if (row) active.current = row.dataset.key ?? null
  }
  const onKeyDown = (event: React.KeyboardEvent<HTMLElement>) => {
    const target = event.target as HTMLElement
    const row = target.closest<HTMLElement>('[data-row]')
    const el = root.current
    if (!row || !el || target.closest('input, textarea, [role="menu"]')) return
    // A key on a control inside the row is the control's.
    if (target !== row && ['Enter', ' '].includes(event.key)) return
    const rows = rowsIn(el)
    const at = rows.indexOf(row)
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault()
        return focusRow(rows[Math.min(rows.length - 1, at + 1)])
      case 'ArrowUp':
        event.preventDefault()
        return focusRow(rows[Math.max(0, at - 1)])
      case 'Home':
        event.preventDefault()
        return focusRow(rows[0])
      case 'End':
        event.preventDefault()
        return focusRow(rows[rows.length - 1])
      case 'ArrowRight': {
        const expanded = row.getAttribute('aria-expanded')
        event.preventDefault()
        if (expanded === 'false') row.querySelector<HTMLElement>('[data-toggle]')?.click() ?? row.click()
        else if (expanded === 'true') focusRow(rows[at + 1])
        return
      }
      case 'ArrowLeft': {
        const expanded = row.getAttribute('aria-expanded')
        event.preventDefault()
        if (expanded === 'true') {
          row.querySelector<HTMLElement>('[data-toggle]')?.click() ?? row.click()
          return
        }
        const level = Number(row.getAttribute('aria-level') ?? 0)
        for (let i = at - 1; i >= 0; i -= 1) {
          const lvl = Number(rows[i]?.getAttribute('aria-level') ?? 0)
          if (lvl > 0 && lvl < level) return focusRow(rows[i])
        }
        return
      }
      case 'Enter':
        event.preventDefault()
        // On a header or fold line Enter opens or closes it; on a row it opens the detail.
        if (row.dataset.key?.startsWith('row:')) row.querySelector<HTMLElement>('[data-open]')?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
        else row.click()
        return
      default:
    }
  }
  return { onKeyDown, onFocus }
}

// --- the count sentence and the bulk actions -------------------------------------------------

function Sentence({ parts, onPart, catchingUp }: { parts: ReturnType<typeof countSentence>; onPart: (id: string) => void; catchingUp?: boolean }) {
  return (
    <p className="cp-wk-sentence" aria-live="polite">
      {parts.map((p, i) => {
        const clickable = p.id === 'need' || p.id === 'running' || p.id === 'heavy'
        const text = (
          <>
            {p.tone && <StatusDot tone={p.tone === 'warn' ? 'warn' : 'ok'} />}
            {p.id === 'outside' && <OutsideGlyph />}
            <span>{p.text}</span>
          </>
        )
        return (
          <span key={p.id}>
            {i > 0 && <span className="cp-ui-ghost cp-wk-sep"> · </span>}
            {clickable ? (
              <button type="button" className="cp-wk-part" onClick={() => onPart(p.id)}>
                {text}
              </button>
            ) : (
              <span className="cp-wk-part">{text}</span>
            )}
          </span>
        )
      })}
      {catchingUp && (
        <span className="cp-wk-chip">
          <LoaderCircle size={16} className="iii-ui-spin" /> Catching up
        </span>
      )}
    </p>
  )
}

// --- the filter row ---------------------------------------------------------------------------

function FilterRow({
  filters,
  onFilters,
  projects,
  needs,
  messages,
  narrow,
  groupBy,
  onGroupBy,
}: {
  filters: Filters
  onFilters: (f: Filters) => void
  projects: { id: string; name: string; needs: number }[]
  needs: number
  messages: number
  narrow: boolean
  groupBy: GroupBy
  onGroupBy: (by: GroupBy) => void
}) {
  const [searching, setSearching] = useState(false)
  const set = (patch: Partial<Filters>) => onFilters({ ...filters, ...patch })
  const projectOptions = [{ value: 'all', label: 'All projects' }, ...projects.map((p) => ({ value: p.id, label: p.name, description: p.needs > 0 ? `${p.needs} needs you` : undefined }))]
  const startedOptions = STARTED_BY_FILTER.map((o) => ({ value: o.value as string, label: o.label, description: o.value === 'outside' ? "Programs iii didn't start" : undefined }))
  const show = (
    <SegmentedControl<Filters['show']>
      aria-label="Show"
      variant="radio"
      value={filters.show}
      onChange={(v) => set({ show: v })}
      options={[
        { value: 'all', label: 'All', icon: false },
        { value: 'needs', label: needs > 0 ? `Needs you ${needs}` : 'Needs you', icon: false },
        { value: 'messages', label: messages > 0 ? `Messages ${messages}` : 'Messages', icon: false },
      ]}
    />
  )
  if (narrow) {
    const n = activeFilterCount(filters)
    return (
      <div className="cp-wk-filters is-narrow" role="group" aria-label="Filter and sort the work">
        <IconButton label="Search by name" size="lg" variant="ghost" aria-pressed={searching || filters.search !== ''} onClick={() => setSearching(!searching)}>
          <Search size={16} />
        </IconButton>
        {show}
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant={n > 0 ? 'secondary' : 'ghost'} size="lg" className={n > 0 ? 'is-set' : undefined}>
              <ListFilter size={16} />
              {n > 0 ? `Filters · ${n}` : 'Filters'}
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuSub>
              <DropdownMenuSubTrigger>Project</DropdownMenuSubTrigger>
              <DropdownMenuSubContent>
                <DropdownMenuRadioGroup value={filters.project} onValueChange={(v) => set({ project: v })}>
                  {projectOptions.map((o) => (
                    <DropdownMenuRadioItem key={o.value} value={o.value}>
                      {o.label}
                    </DropdownMenuRadioItem>
                  ))}
                </DropdownMenuRadioGroup>
              </DropdownMenuSubContent>
            </DropdownMenuSub>
            <DropdownMenuSub>
              <DropdownMenuSubTrigger>Kind</DropdownMenuSubTrigger>
              <DropdownMenuSubContent>
                <DropdownMenuRadioGroup value={filters.kind} onValueChange={(v) => set({ kind: v as KindFilter })}>
                  {KIND_FILTER.map((o) => (
                    <DropdownMenuRadioItem key={o.value} value={o.value}>
                      {o.label}
                    </DropdownMenuRadioItem>
                  ))}
                </DropdownMenuRadioGroup>
              </DropdownMenuSubContent>
            </DropdownMenuSub>
            {filters.show === 'messages' && (
              <DropdownMenuSub>
                <DropdownMenuSubTrigger>Group by</DropdownMenuSubTrigger>
                <DropdownMenuSubContent>
                  <DropdownMenuRadioGroup value={groupBy} onValueChange={(v) => onGroupBy(v as GroupBy)}>
                    {GROUP_BY.map((o) => (
                      <DropdownMenuRadioItem key={o.value} value={o.value}>
                        {o.label}
                      </DropdownMenuRadioItem>
                    ))}
                  </DropdownMenuRadioGroup>
                </DropdownMenuSubContent>
              </DropdownMenuSub>
            )}
            <DropdownMenuSub>
              <DropdownMenuSubTrigger>Started by</DropdownMenuSubTrigger>
              <DropdownMenuSubContent>
                <DropdownMenuRadioGroup value={filters.startedBy} onValueChange={(v) => set({ startedBy: v as Filters['startedBy'] })}>
                  {startedOptions.map((o) => (
                    <DropdownMenuRadioItem key={o.value} value={o.value}>
                      {o.label}
                    </DropdownMenuRadioItem>
                  ))}
                </DropdownMenuRadioGroup>
              </DropdownMenuSubContent>
            </DropdownMenuSub>
          </DropdownMenuContent>
        </DropdownMenu>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <IconButton label="Sort" size="lg" variant={filters.sort !== 'tree' ? 'secondary' : 'ghost'}>
              <ArrowUpDown size={16} />
            </IconButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuGroup>
              <DropdownMenuLabel>Sort</DropdownMenuLabel>
              <DropdownMenuRadioGroup value={filters.sort} onValueChange={(v) => set({ sort: v as Filters['sort'] })}>
                {SORTS.map((o) => (
                  <DropdownMenuRadioItem key={o.value} value={o.value}>
                    {o.label}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
        {(searching || filters.search !== '') && (
          <SearchField className="cp-wk-search-wide" aria-label="Filter by name" placeholder="Filter by name" value={filters.search} onChange={(v) => set({ search: v })} autoFocus />
        )}
      </div>
    )
  }
  return (
    <div className="cp-wk-filters" role="group" aria-label="Filter and sort the work">
      <SearchField className="cp-wk-search" aria-label="Filter by name" placeholder="Filter by name" value={filters.search} onChange={(v) => set({ search: v })} />
      {show}
      <Select<string> aria-label="Project" className={filters.project !== 'all' ? 'is-set' : undefined} value={filters.project} options={projectOptions} onChange={(v) => set({ project: v })} />
      <Select<string> aria-label="Kind" className={filters.kind !== 'all' ? 'is-set' : undefined} value={filters.kind} options={KIND_FILTER.map((k) => ({ value: k.value as string, label: k.label }))} onChange={(v) => set({ kind: v as KindFilter })} />
      <Select<string> aria-label="Started by" className={filters.startedBy !== 'all' ? 'is-set' : undefined} value={filters.startedBy} options={[{ value: 'all', label: 'Started by: All' }, ...startedOptions.slice(1).map((o) => ({ value: o.value, label: o.label }))]} onChange={(v) => set({ startedBy: v as Filters['startedBy'] })} />
      <span className="cp-ui-sp">
        <Select<string> aria-label="Sort" className={filters.sort !== 'tree' ? 'is-set' : undefined} value={filters.sort} options={SORTS.map((s) => ({ value: s.value as string, label: s.label }))} onChange={(v) => set({ sort: v as Filters['sort'] })} />
      </span>
    </div>
  )
}

// --- states ---------------------------------------------------------------------------------------

export function WorkSkeleton() {
  return (
    <div className="cp-wk-work" role="status" aria-label="Loading what runs on this machine">
      <p className="cp-wk-sentence">
        <LoaderCircle size={16} className="iii-ui-spin" /> Loading what runs on this machine…
      </p>
      <div className="cp-wk-filters is-skeleton" aria-hidden="true">
        {[220, 120, 120, 100, 120].map((w, i) => (
          <Skeleton key={i} className="cp-ui-sk" style={{ width: w, height: 32 }} />
        ))}
      </div>
      {[0, 1].map((p) => (
        <div key={p} className="cp-wk-panel" aria-hidden="true">
          <div className="cp-wk-ph">
            <Skeleton className="cp-ui-sk" style={{ width: 120, height: 12 }} />
          </div>
          <div className="cp-wk-grid">
            {[0, 1, 2].map((r) => (
              <div key={r} className="cp-wk-skrow">
                <Skeleton className="cp-ui-sk" style={{ width: `${40 + r * 12}%`, height: 12 }} />
                <Skeleton className="cp-ui-sk" style={{ width: 90, height: 12 }} />
              </div>
            ))}
          </div>
        </div>
      ))}
    </div>
  )
}

export function WorkError({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <div className="cp-wk-work">
      <div className="cp-wk-panel">
        <EmptyState
          icon={SearchX}
          title="Couldn't load what's running"
          description={`${message ? `${message} ` : ''}iii did not answer. Your work keeps running.`}
          action={{ label: 'Try again', onClick: onRetry }}
          compact
        />
      </div>
    </div>
  )
}

// --- the view -----------------------------------------------------------------------------------------

export function WorkView({ snapshot, machine, handlers, filters, onFilters, selectedId, onSelect, onOpenAttention, columns = 'full', briefing, result, blast = null, dim, catchingUp, messageHandlers, messageRows, groupBy, onGroupBy, outsideProblem = null, dockerDown = false }: WorkViewProps) {
  const { ref: widthRef, width } = useWidth()
  const rootRef = useRef<HTMLDivElement | null>(null)
  const setRoot = useCallback(
    (el: HTMLDivElement | null) => {
      rootRef.current = el
      widthRef(el)
    },
    [widthRef],
  )
  const narrow = width > 0 && width < 720
  const keys = useTreeKeys(rootRef)
  const now = snapshot.at
  const { active, completed, attention, projects } = snapshot
  const byId = useMemo(() => new Map(active.map((a) => [a.id, a])), [active])
  const flags = useMemo(() => flagsOf(attention, byId), [attention, byId])
  const orphanItems = useMemo(() => new Map(attention.filter((i) => i.kind === 'orphan' && i.activity_id).map((i) => [i.activity_id as string, i])), [attention])
  const names = useMemo(() => new Map(projects.map((p) => [p.id, p.name || p.id])), [projects])
  const projectName = useCallback((id: string | null) => (id ? (names.get(id) ?? id) : null), [names])
  const groups = useMemo(() => workGroups(active, completed, projects, attention), [active, completed, projects, attention])
  const needItems = useMemo(() => attention.filter((i) => i.kind !== 'resource_warning'), [attention])
  const { needs: needMessages, other: otherMessages } = useMemo(() => splitMessages(messageRows), [messageRows])
  const messageItems = needItems.filter(isMessageItem).length
  const agentNeed = snapshot.openAttention ? Math.max(0, snapshot.openAttention - messageItems) : needItems.length - messageItems
  // A message no project holds is not waiting (Q13 a): it is out of the counts.
  const needTotal = agentNeed + needMessages.length
  const filtering = isFiltered(filters)
  const matched = useMemo(() => filterWork(active, completed, filters, { byId, flags, projectName }), [active, completed, filters, byId, flags, projectName])
  const filtered = matched.active
  const visibleIds = useMemo(() => (filtering ? new Set([...filtered, ...matched.finished].map((a) => a.id)) : null), [filtering, filtered, matched.finished])
  const heavyRows = useMemo(() => active.filter((a) => flags.heavy.has(a.id)), [active, flags.heavy])
  const bulk = useMemo(() => bulkCounts(active, flags, byId), [active, flags, byId])

  const scrollTo = useCallback(
    (id: string) => {
      onSelect(id)
      requestAnimationFrame(() => rootRef.current?.querySelector(`[data-key="row:${id}"]`)?.scrollIntoView({ block: 'nearest' }))
    },
    [onSelect],
  )
  const full: WorkHandlers = useMemo(() => ({ ...handlers, onShow: scrollTo, projectName }), [handlers, scrollTo, projectName])

  const ctx: TreeCtx = {
    byId,
    all: active,
    flags,
    orphanItems,
    now,
    cpuCount: machine?.machine?.cpu_count ?? null,
    memTotal: machine?.machine?.memory_total ?? null,
    selectedId,
    columns,
    narrow,
    blast,
    handlers: full,
    onSelect,
    projectName,
  }

  const runningRows = active.filter(countsAsRunning)
  const running = runningRows.length
  const projectCount = new Set(runningRows.filter((a) => a.project_id).map((a) => a.project_id)).size
  const parts = countSentence({
    needYou: needTotal,
    people: needMessages.length,
    outside: outsideCount(active),
    running,
    projects: projectCount,
    other: runningRows.filter((a) => !a.project_id).length,
    heavy: heavyRows.length,
    filteredProject: filters.project !== 'all' ? projectName(filters.project) : null,
    kindFilter: filters.kind !== 'all' ? kindPlural(filters.kind) : null,
    search: filters.search.trim(),
  })
  const onPart = (id: string) => {
    if (id === 'need') onFilters({ ...filters, show: 'needs' })
    else if (id === 'running') onFilters(NO_FILTERS)
    else if (id === 'heavy') onFilters({ ...filters, sort: 'cpu' })
  }

  const background = () => handlers.onPreview({ action: 'pause', target: { selector: 'background' }, title: 'background work' })
  const unused = () => handlers.onPreview({ action: 'stop', target: { selector: 'unused' }, title: 'unused work' })
  const bulkWide = (
    <div className="cp-wk-bulk">
      {bulk.background > 0 && (
        <Button size="sm" variant="ghost" onClick={background}>
          <Pause size={16} />
          Pause background work ({bulk.background})
        </Button>
      )}
      {bulk.unused > 0 && (
        <Button size="sm" variant="ghost" onClick={unused}>
          Review unused ({bulk.unused})
        </Button>
      )}
      <Button size="sm" variant="primary" onClick={handlers.onNewWork}>
        <Plus size={16} />
        New work
      </Button>
    </div>
  )
  const bulkNarrow = (
    <div className="cp-wk-bulk is-narrow">
      <Button size="lg" variant="primary" onClick={handlers.onNewWork}>
        <Plus size={16} />
        New work
      </Button>
      {bulk.background > 0 && (
        <Button className="cp-wk-bulk-main" size="lg" variant="secondary" onClick={background}>
          Pause background work ({bulk.background})
        </Button>
      )}
      {bulk.unused > 0 && (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <IconButton label="More actions" size="lg" variant="secondary">
              <Ellipsis size={16} />
            </IconButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem onSelect={unused}>Review unused ({bulk.unused})</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      )}
    </div>
  )

  const outside = useMemo(() => outsideParts(active), [active])
  const msg: MessageHandlers = useMemo(
    () => ({ ...messageHandlers, host: handlers.host, projects, onChanged: handlers.onChanged }),
    [messageHandlers, handlers.host, handlers.onChanged, projects],
  )
  const heavy = heavyPanel(heavyRows, projectName, machine?.machine?.cpu_percent ?? null)
  const idle = active.length === 0
  const sorted = filters.sort !== 'tree'
  const flatRows = useMemo(() => (sorted ? sortRows(filtered.filter((a) => !isWorker(a) && !isScheduled(a)), filters.sort) : []), [sorted, filtered, filters.sort])
  const shownGroups = useMemo(() => {
    const keep = (id: string | null) => !filtering || [...filtered, ...matched.finished].some((a) => (a.project_id ?? null) === id)
    return groups.projects.filter((g) => keep(g.projectId))
  }, [groups.projects, filtering, filtered, matched.finished])
  const showOther = groups.other && (!filtering || [...filtered, ...matched.finished].some((a) => a.project_id == null))
  const nothingMatches = filtering && filtered.length === 0 && matched.finished.length === 0
  const none = nothingMatches ? noMatch(filters, filters.project !== 'all' ? projectName(filters.project) : null) : null
  const projectOptions = groups.projects.filter((g) => g.projectId).map((g) => ({ id: g.projectId as string, name: g.title, needs: g.needYou }))
  const sortChip = SORTS.find((s) => s.value === filters.sort)?.chip ?? ''
  const startOnly = filters.show === 'needs'
  const messagesOnly = filters.show === 'messages'
  const outsideOnly = filters.startedBy === 'outside'

  return (
    <div ref={setRoot} className={`cp-wk-work ${narrow ? 'is-narrow' : ''} ${dim ? 'is-dim' : ''}`} onKeyDown={keys.onKeyDown} onFocus={keys.onFocus}>
      <div className={`cp-wk-count ${narrow ? 'is-narrow' : ''}`}>
        <Sentence parts={parts} onPart={onPart} catchingUp={catchingUp} />
        {narrow ? bulkNarrow : bulkWide}
      </div>
      <FilterRow filters={filters} onFilters={onFilters} projects={projectOptions} needs={needTotal} messages={needMessages.length} narrow={narrow} groupBy={groupBy} onGroupBy={onGroupBy} />
      {result}
      {briefing}
      {messagesOnly ? (
        <MessagesView
          rows={needMessages}
          by={groupBy}
          onBy={onGroupBy}
          handlers={msg}
          narrow={narrow}
          now={now}
          other={<OtherMessages rows={otherMessages} handlers={msg} narrow={narrow} now={now} />}
        />
      ) : (
        <>
          {(!filtering || startOnly || needTotal > 0) && (
            <NeedsYouPanel
              items={needItems}
              activities={active}
              total={needTotal}
              handlers={full}
              narrow={narrow}
              now={now}
              onOpenAttention={onOpenAttention}
              dim={catchingUp}
              messages={{ rows: needMessages, handlers: msg, onShowAll: () => onFilters({ ...filters, show: 'messages' }) }}
            />
          )}
          {!filtering && <OtherMessages rows={otherMessages} handlers={msg} narrow={narrow} now={now} />}
        </>
      )}
      {!messagesOnly && heavy && (
        <StatusPanel
          variant="warn"
          headline={heavy.headline}
          detail={heavy.detail}
          action={
            heavy.single ? (
              <>
                <Button size="sm" variant="secondary" onClick={() => scrollTo((heavy.single as ActivitySummary).id)}>
                  Show
                </Button>
                <Button size="sm" variant="ghost" onClick={() => handlers.onPreview({ action: 'pause', target: { activity_id: (heavy.single as ActivitySummary).id }, title: (heavy.single as ActivitySummary).name })}>
                  Pause…
                </Button>
              </>
            ) : (
              <Button size="sm" variant="secondary" onClick={() => onFilters({ ...filters, sort: 'cpu' })}>
                Sort by CPU
              </Button>
            )
          }
        />
      )}
      {messagesOnly ? null : idle && !filtering ? (
        <>
          <section className="cp-wk-panel">
            <EmptyState
              icon={Activity}
              title="Nothing is running"
              description="Nothing is running on this machine right now. Agent sessions, workflow runs, shell jobs and browser sessions show up here as they start."
              compact
            />
          </section>
          <OutsidePanel parts={outside} ctx={ctx} problem={outsideProblem} dockerDown={dockerDown} />
          <WorkersPanel rows={groups.workers} ctx={ctx} />
        </>
      ) : none ? (
        <section className="cp-wk-panel">
          <EmptyState
            icon={SearchX}
            title={none.title}
            description={none.description}
            action={{ label: none.action, onClick: () => onFilters(none.action === 'Clear search' ? { ...filters, search: '' } : none.action === 'Show all work' ? { ...filters, show: 'all' } : NO_FILTERS) }}
            compact
          />
        </section>
      ) : sorted ? (
        <FlatPanel rows={flatRows} ctx={ctx} chip={sortChip} onClear={() => onFilters({ ...filters, sort: 'tree' })} projectNames={projectName} />
      ) : (
        <>
          {shownGroups.map((g, i) => (
            <ProjectPanel key={g.id} group={g} ctx={ctx} index={i} total={shownGroups.length} forceOpen={filtering} visibleIds={visibleIds} />
          ))}
          {showOther && groups.other && <ProjectPanel key="other" group={groups.other} ctx={ctx} index={shownGroups.length} total={shownGroups.length + 1} forceOpen={filtering} visibleIds={visibleIds} />}
          {(!filtering || outsideOnly) && <OutsidePanel parts={outside} ctx={ctx} problem={outsideProblem} dockerDown={dockerDown} />}
          {!filtering && <WorkersPanel rows={groups.workers} ctx={ctx} />}
        </>
      )}
    </div>
  )
}
