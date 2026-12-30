/**
 * The Work tab under the projects strip (design/revisao.md §2.1): what needs the person, the briefing's line,
 * the counts with the filters, then one panel per project with its tree, what runs outside iii and the workers.
 *
 * The page owns the filters and the selection, so the strip, the tree and the ask bar agree. With a panel open
 * beside it, the tab keeps what the panel is about: Needs you and the tree beside a detail, the tree alone
 * beside a preview.
 */

import { Button, EmptyState, Skeleton, StatusDot } from '@iii-dev/console-ui'
import { Activity, SearchX } from '@iii-workers/icons'
import { type ReactNode, useCallback, useContext, useEffect, useMemo, useRef } from 'react'
import type { WorkSnapshot } from './api'
import { cloudView } from './cloud-line'
import { type CloudHandlers, CloudRow } from './cloud-row'
import { FilterBar } from './filters'
import { machineCores } from './cores'
import { countLine, countsOf, startedAsks } from './first'
import { Counts, StripSkeleton } from './first-view'
import { type MessageHandlers, MessagesView, OtherMessages } from './messages'
import { type GroupBy, type MessageRowModel, splitMessages } from './model-messages'
import { outsideCount, outsideParts } from './model-outside'
import { useWidth } from './media'
import { togetherOf, toneOf, type Tone } from './model'
import {
  countsAsRunning,
  endedRow,
  filterWork,
  type Filters,
  flagsOf,
  isFiltered,
  isScheduled,
  isWorker,
  NO_FILTERS,
  noMatch,
  SORTS,
  sortRows,
  workGroups,
} from './model-work'
import { NeedsYouPanel } from './needsyou'
import type { Started } from './started'
import { JustStarted } from './started-view'
import { Hand, useInPlace } from './still'
import { type scheduleCounts as countSchedules, scheduleWords } from './schedules-model'
import type { ActivitySummary, Heavy, ResourcesSummary, SummaryResponse } from './types'
import { FlatPanel, OutsidePanel, ProjectHead, ProjectPanel, type TreeCtx, type WorkHandlers, WorkersPanel } from './worktree'

export type { Filters }
export { NO_FILTERS }
export type WorkPageHandlers = Omit<WorkHandlers, 'onShow' | 'projectName'>

/** What the message rows and the message screen ask of the page, beyond what the tree asks. */
export type MessagePageHandlers = Omit<MessageHandlers, 'host' | 'projects' | 'onChanged'>

const TONE_DOT = { run: 'accent', wait: 'warn', fail: 'alert', queued: 'ink', unknown: 'ghost', done: 'ok', paused: 'ink' } as const

/** The dot of an activity's state, for the detail and the preview. */
export function ToneDot({ activity }: { activity: Pick<ActivitySummary, 'observed_state' | 'did_not'> }) {
  if (activity.did_not) return <StatusDot tone="warn" />
  const tone: Tone = toneOf(activity)
  return <StatusDot tone={TONE_DOT[tone]} pulse={tone === 'wait'} />
}

export interface WorkViewProps {
  snapshot: WorkSnapshot
  /** The counts of the machine, the same iii cloud shows; without it the page counts its own rows. */
  summary: SummaryResponse | null
  /** The projects in the strip's order. */
  order: readonly string[]
  machine: ResourcesSummary | null
  /** What is heavy now, and each core's own load. */
  heavy: readonly Heavy[]
  perCore: readonly number[] | null
  handlers: WorkPageHandlers
  filters: Filters
  onFilters: (next: Filters) => void
  selectedId: string | null
  onSelect: (id: string | null) => void
  onOpenAttention: () => void
  /** What sits beside the tab. */
  beside?: 'detail' | 'preview' | null
  phone: boolean
  briefing?: ReactNode
  result?: ReactNode
  /** What the person just started, over what needs them. */
  started: Started
  onOpenConversation: (sessionId: string) => void
  marks?: TreeCtx['marks']
  line?: TreeCtx['line']
  /** The messages: opening one, its channel, and which channels are disconnected. */
  messageHandlers: MessagePageHandlers
  /** The open message items as rows, read once by the page. */
  messageRows: MessageRowModel[]
  /** The Schedules lens, and how many it holds. */
  schedules: ReactNode
  scheduleCounts: ReturnType<typeof countSchedules> | null
  /** Held by the page so it survives the drill-in. */
  groupBy: GroupBy
  onGroupBy: (by: GroupBy) => void
  /** The Outside iii part cannot list processes (the sample failed). */
  outsideProblem?: 'cant_list' | null
  /** Docker is installed and not answering. */
  dockerDown?: boolean
  /** Where the line of iii cloud leads. */
  cloudHandlers?: CloudHandlers | null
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

// --- states ---------------------------------------------------------------------------------------

export function WorkSkeleton({ phone }: { phone: boolean }) {
  return (
    <div className="cp-wk-work" role="status" aria-label="Loading what runs on this machine">
      <StripSkeleton phone={phone} />
      {[3, 4, 2].map((rows) => (
        <div key={rows} className="cp-wk-panel" aria-hidden="true">
          <div className="cp-wk-ph">
            <Skeleton className="cp-ui-sk" style={{ width: 120, height: 12 }} />
          </div>
          <div className="cp-wk-grid">
            {Array.from({ length: rows }, (_, r) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: placeholders have no identity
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

const idOf = (row: { id: string }) => row.id

// --- the view -----------------------------------------------------------------------------------------

export function WorkView({ snapshot, summary, order, machine, heavy, perCore, handlers, filters, onFilters, selectedId, onSelect, onOpenAttention, beside = null, phone, briefing, result, started, onOpenConversation, marks = null, line = null, messageHandlers, messageRows, schedules, scheduleCounts, groupBy, onGroupBy, outsideProblem = null, dockerDown = false, cloudHandlers = null }: WorkViewProps) {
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
  const tight = beside != null || (width > 0 && width < 860)
  const keys = useTreeKeys(rootRef)
  const now = snapshot.at
  const { attention, projects } = snapshot
  // What the person chose to see: another choice is answered at once, whatever is under the hand.
  const asked = JSON.stringify(filters)
  const active = useInPlace(snapshot.active, { id: idOf, left: (a) => snapshot.completed.find((c) => c.id === a.id) ?? endedRow(a), asked })
  const completed = useInPlace(snapshot.completed, { id: idOf, left: (a) => snapshot.active.find((c) => c.id === a.id) ?? a, asked })
  const { show: showNew } = useContext(Hand)
  const byId = useMemo(() => new Map(active.map((a) => [a.id, a])), [active])
  const flags = useMemo(() => flagsOf(attention, byId, heavy), [attention, byId, heavy])
  const orphanItems = useMemo(() => new Map(attention.filter((i) => i.kind === 'orphan' && i.activity_id).map((i) => [i.activity_id as string, i])), [attention])
  const together = useMemo(() => togetherOf(snapshot.together), [snapshot.together])
  const names = useMemo(() => new Map(projects.map((p) => [p.id, p.name || p.id])), [projects])
  const projectName = useCallback((id: string | null) => (id ? (names.get(id) ?? id) : null), [names])
  const groups = useMemo(() => workGroups(active, completed, projects, attention, order), [active, completed, projects, attention, order])
  const inOrder = useInPlace(groups.projects, { id: idOf, left: () => null, asked })
  const { needs: needMessages, other: otherMessages } = useMemo(() => splitMessages(messageRows), [messageRows])
  const filtering = isFiltered(filters)
  const matched = useMemo(() => filterWork(active, completed, filters, { byId, flags, projectName }), [active, completed, filters, byId, flags, projectName])
  const filtered = matched.active
  const visibleIds = useMemo(() => (filtering ? new Set([...filtered, ...matched.finished].map((a) => a.id)) : null), [filtering, filtered, matched.finished])
  const all = useMemo(() => [...active, ...completed], [active, completed])

  const scrollTo = useCallback(
    (id: string) => {
      onSelect(id)
      requestAnimationFrame(() => rootRef.current?.querySelector(`[data-key="row:${id}"]`)?.scrollIntoView({ block: 'nearest' }))
    },
    [onSelect],
  )
  const full: WorkHandlers = useMemo(() => ({ ...handlers, onShow: scrollTo, projectName }), [handlers, scrollTo, projectName])

  const running = useCallback(
    (projectId: string | null) => {
      if (!summary) return null
      return (projectId ? summary.projects.find((p) => p.project_id === projectId) : summary.other_work)?.running ?? 0
    },
    [summary],
  )
  const needs = useCallback((projectId: string | null) => (summary && projectId ? countsOf(summary, projectId).wait : null), [summary])

  const project = filters.project !== 'all' ? filters.project : null
  const messagesHere = project ? needMessages.filter((m) => m.project?.id === project) : needMessages
  const cloudOf = (projectId: string | null, inside: boolean) => (projectId && cloudHandlers ? cloudView(summary?.projects.find((p) => p.project_id === projectId), inside) : null)
  // The invitation of a project with no link is only for who is looking at that project.
  const cloud = (projectId: string | null) => {
    const view = cloudOf(projectId, projectId === project)
    return view && projectId && cloudHandlers ? <CloudRow projectId={projectId} view={view} handlers={cloudHandlers} /> : null
  }
  const onLinks = (projectId: string | null) => {
    const view = cloudOf(projectId, true)
    return view && projectId && cloudHandlers && (view.kind === 'lines' || view.invite.choose) ? () => cloudHandlers.onLinks(projectId) : null
  }

  const ctx: TreeCtx = {
    byId,
    all: active,
    known: all,
    flags,
    orphanItems,
    together,
    now,
    cpuCount: machine?.machine?.cpu_count ?? null,
    selectedId,
    tight,
    narrow,
    marks,
    line,
    handlers: full,
    onSelect,
    projectName,
    running,
    needs,
    cloud,
    onLinks,
  }

  const counts = useMemo(() => {
    if (summary) return countsOf(summary, project)
    const rows = active.filter((a) => countsAsRunning(a) && (!project || a.project_id === project))
    return { wait: 0, stuck: 0, run: rows.length, idle: 0 }
  }, [summary, project, active])

  const parts = useMemo(() => outsideParts(active), [active])
  const heavyOutside = useInPlace(parts.heavy, { id: idOf, left: () => null, asked })
  const outside = { ...parts, heavy: heavyOutside }
  const fresh = snapshot.active.filter((a) => !byId.has(a.id) && !isScheduled(a) && !isWorker(a)).length
  const msg: MessageHandlers = useMemo(
    () => ({ ...messageHandlers, host: handlers.host, projects, onChanged: handlers.onChanged }),
    [messageHandlers, handlers.host, handlers.onChanged, projects],
  )
  const heavyCount = project ? heavy.filter((h) => h.project_id === project).length : heavy.length
  const idle = active.length === 0
  const sorted = filters.sort !== 'tree'
  const byUse = useMemo(() => (sorted ? sortRows(filtered, filters.sort, (a) => flags.heavy.get(a.id)?.cpu_percent ?? a.cpu_percent) : []), [sorted, filtered, filters.sort, flags.heavy])
  // What ended has no reading to be ordered by: it stays where it was.
  const flatRows = useInPlace(byUse, { id: idOf, left: (a) => byId.get(a.id) ?? null, asked })
  const shownGroups = useMemo(() => {
    const keep = (id: string | null) => !filtering || [...filtered, ...matched.finished].some((a) => (a.project_id ?? null) === id)
    return inOrder.filter((g) => keep(g.projectId))
  }, [inOrder, filtering, filtered, matched.finished])
  const showOther = groups.other && (!filtering || [...filtered, ...matched.finished].some((a) => a.project_id == null))
  const nothingMatches = filtering && filtered.length === 0 && matched.finished.length === 0
  const none = nothingMatches ? noMatch(filters, filters.project !== 'all' ? projectName(filters.project) : null) : null
  const sortedBy = SORTS.find((s) => s.value === filters.sort)?.title ?? ''
  const messagesOnly = filters.show === 'messages'
  const schedulesOnly = filters.show === 'schedules'
  const lens = filters.show !== 'all'
  const outsideOnly = filters.startedBy === 'outside'
  // A chosen project has its line though it has no panel here: nothing of it runs, or the rows are sorted.
  const alone = !lens && project && cloudOf(project, true) && (sorted || !shownGroups.some((g) => g.projectId === project)) ? project : null
  const here = project ? attention.filter((i) => i.project_id === project) : attention
  const startedAt = useMemo(() => startedAsks(started.items, attention, all), [started.items, attention, all])
  const above = new Set([...startedAt.values()].map((e) => e.item.id))
  // What waits for the person is the same under any Show; only the messages are not said twice, right over their own list.
  const changing = (handlers.changing ?? []).filter((i) => !project || i.project_id === project)
  const waiting = [...here.filter((i) => !above.has(i.id)), ...changing]
  const others = !filtering && <OtherMessages rows={otherMessages} handlers={msg} narrow={narrow} now={now} />

  return (
    <div ref={setRoot} className={`cp-wk-work ${narrow ? 'is-narrow' : ''}`} onKeyDown={keys.onKeyDown} onFocus={keys.onFocus}>
      {result}
      <JustStarted started={started} asks={startedAt} handlers={full} selectedId={selectedId} onOpenChat={onOpenConversation} phone={phone} />
      {beside !== 'preview' && (
        <NeedsYouPanel
          items={waiting}
          asked={asked}
          messages={messagesOnly ? [] : messagesHere}
          known={all}
          total={project ? (summary ? counts.wait : here.filter((i) => i.waits).length) : snapshot.openAttention}
          above={here.filter((i) => above.has(i.id)).length + (messagesOnly ? messagesHere.length : 0)}
          handlers={full}
          messageHandlers={msg}
          narrow={narrow}
          now={now}
          onOpenAttention={onOpenAttention}
        />
      )}
      {beside == null && !lens && briefing}
      {beside == null && (
        <div className="cp-fs-row">
          {!(lens && (phone || narrow)) && <Counts words={schedulesOnly ? (scheduleCounts ? scheduleWords(scheduleCounts) : []) : countLine(counts, { heavy: heavyCount, outside: project || phone || narrow ? 0 : outsideCount(active) })} />}
          {fresh > 0 && (
            <Button size="sm" variant="ghost" aria-label={`Show ${fresh} new`} onClick={showNew}>
              +{fresh} new
            </Button>
          )}
          <FilterBar filters={filters} onFilters={onFilters} projects={projects} messages={messagesHere.length} schedules={scheduleCounts?.total ?? 0} phone={phone || narrow} groupBy={groupBy} onGroupBy={onGroupBy} />
        </div>
      )}
      {messagesOnly && (
        <MessagesView
          rows={messagesHere}
          by={groupBy}
          onBy={onGroupBy}
          handlers={msg}
          narrow={narrow}
          now={now}
          other={<OtherMessages rows={otherMessages} handlers={msg} narrow={narrow} now={now} />}
        />
      )}
      {schedulesOnly && schedules}
      {alone && <ProjectHead id={alone} title={projectName(alone) ?? alone} ctx={ctx} />}
      {lens ? null : idle && !filtering ? (
        <>
          <section className="cp-wk-panel">
            <EmptyState
              icon={Activity}
              title="Nothing is running"
              description="Nothing is running on this machine right now. Agent sessions, workflow runs, shell jobs and browser sessions show up here as they start."
              compact
            />
          </section>
          {others}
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
        <FlatPanel rows={flatRows} ctx={ctx} title={`${project ? projectName(project) : 'Everything'}, ${sortedBy}`} sort={filters.sort} cores={machineCores(machine?.machine?.cpu_percent, machine?.machine?.cpu_count)} perCore={perCore} />
      ) : (
        <>
          {shownGroups.map((g, i) => (
            <ProjectPanel key={g.id} group={g} ctx={ctx} index={i} total={shownGroups.length} forceOpen={filtering} visibleIds={visibleIds} />
          ))}
          {showOther && groups.other && <ProjectPanel key="other" group={groups.other} ctx={ctx} index={shownGroups.length} total={shownGroups.length + 1} forceOpen={filtering} visibleIds={visibleIds} />}
          {others}
          {(!filtering || outsideOnly) && <OutsidePanel parts={outside} ctx={ctx} problem={outsideProblem} dockerDown={dockerDown} />}
          {!filtering && <WorkersPanel rows={groups.workers} ctx={ctx} />}
        </>
      )}
    </div>
  )
}
