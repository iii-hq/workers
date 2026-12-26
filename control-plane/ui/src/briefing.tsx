/**
 * The briefing: one line under Needs you, "Since you last looked · n done · n failed · n new browser", that
 * opens the cards of each project in place (design/revisao.md §2.1, empresa §1.4).
 *
 * `<Briefing summary scope onScope … />`: the page reads the summary once, for the strip, the counts and this.
 * `BriefingCard` is also what the chat's briefing card draws.
 */

import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
  EmptyState,
  Skeleton,
  StatusPanel,
} from '@iii-dev/console-ui'
import { usePaneState } from '@iii-dev/console-ui/hooks'
import { Check, ChevronDown, ChevronRight, Folder, History, KeyRound, LoaderCircle, RefreshCw, Ticket, X } from '@iii-workers/icons'
import { useMemo } from 'react'
import {
  BRIEFING_SCOPES,
  type BriefingProject,
  type BriefingScope,
  barParts,
  briefingOf,
  countWords,
  type MarkKind,
  money,
  moreLine,
  projectBadge,
  quietLine,
  spendFill,
  splitBriefing,
  stripFits,
  ticketsLine,
} from './company'
import { asOf, briefingLine } from './first'
import type { Live } from './live'
import { useWidth } from './media'
import type { ProjectRow, SummaryResponse } from './types'

const MARK_CLASS: Record<MarkKind, string> = { wait: 'is-wait', stuck: 'is-stuck', run: 'is-run', done: 'is-done', sched: 'is-sched' }

/** One mark per piece of work (8 × 16); the bar of the same colours when they no longer fit one line. */
function MarkStrip({ marks }: { marks: readonly MarkKind[] }) {
  const { ref, width } = useWidth()
  const fits = width === 0 || stripFits(marks.length, width)
  return (
    <span className="cp-co-strip" ref={ref} aria-hidden="true">
      {marks.length === 0 ? null : fits ? (
        marks.map((kind, i) => <i key={`${kind}-${i}`} className={`cp-co-mark ${MARK_CLASS[kind]}`} />)
      ) : (
        <span className="cp-co-bar">
          {barParts(marks).map((part, i) => (
            <i key={`${part.kind}-${i}`} className={`cp-co-mark ${MARK_CLASS[part.kind]}`} style={{ flexGrow: part.share }} />
          ))}
        </span>
      )}
    </span>
  )
}

/** "Spent today" · a 4 px bar against the budget that applies · "$x.xx"; no budget hides the bar, nothing counted is "—". */
function SpendBar({ spend }: { spend: BriefingProject['spend'] }) {
  const fill = spendFill(spend)
  return (
    <span className="cp-co-spend">
      <span className="cp-co-k">Spent today</span>
      {fill && (
        <span className={`cp-co-sbar ${fill.warn ? 'is-warn' : ''}`} role="img" aria-label={`${Math.round(fill.fill * 100)}% of the budget`}>
          <i style={{ width: `${Math.round(fill.fill * 100)}%` }} />
        </span>
      )}
      <span className="cp-ui-mono">{money(spend.cost)}</span>
    </span>
  )
}

function cardLabel(p: BriefingProject): string {
  const words = countWords(p).map((w) => `${w.n} ${w.text}`)
  return `${p.name}${words.length ? `: ${words.join(', ')}` : ''}`
}

/** A project's card: a button that selects. */
export function BriefingCard({
  project,
  selected,
  dim,
  onSelect,
  asStatic,
}: {
  project: BriefingProject
  selected: boolean
  dim: boolean
  onSelect?: () => void
  /** Drawn without a button (inside a chat card). */
  asStatic?: boolean
}) {
  const badge = projectBadge(project)
  const tickets = ticketsLine(project.tickets)
  const inner = (
    <>
      <span className="cp-co-card-h">
        <span className="cp-co-letter" aria-hidden="true">
          {project.letter}
        </span>
        <span className="cp-co-name cp-ui-trunc">{project.name}</span>
        {badge &&
          (badge.tone === 'warn' ? (
            <Badge variant="warn">{badge.text}</Badge>
          ) : (
            <span className="cp-co-stuck">{badge.text}</span>
          ))}
      </span>
      <MarkStrip marks={project.marks} />
      <span className="cp-co-counts">
        {countWords(project).map((w) => (
          <span key={w.kind} className="cp-co-count">
            <i className={`cp-co-dot ${MARK_CLASS[w.kind]}`} aria-hidden="true" />
            <b>{w.n}</b> <span className="cp-ui-faint">{w.text}</span>
          </span>
        ))}
        {project.marks.length === 0 && <span className="cp-ui-faint">Quiet</span>}
      </span>
      {tickets && (
        <span className="cp-co-tickets">
          <Ticket size={16} aria-hidden="true" />
          {tickets}
        </span>
      )}
      <SpendBar spend={project.spend} />
    </>
  )
  const cls = `cp-co-card ${selected ? 'is-selected' : ''} ${dim ? 'is-dim' : ''}`
  if (asStatic) return <div className={cls}>{inner}</div>
  return (
    <button type="button" className={cls} aria-pressed={selected} aria-label={cardLabel(project)} onClick={onSelect}>
      {inner}
    </button>
  )
}

function ScopeMenu({ scope, onScope }: { scope: BriefingScope; onScope: (s: BriefingScope) => void }) {
  const current = BRIEFING_SCOPES.find((s) => s.value === scope)?.label ?? 'Since you last looked'
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="sm" className="cp-co-scope" aria-label={`Briefing since: ${current}`}>
          {current}
          <ChevronDown size={16} aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start">
        <DropdownMenuRadioGroup value={scope} onValueChange={(v) => onScope(v as BriefingScope)}>
          <DropdownMenuLabel>Briefing since</DropdownMenuLabel>
          {BRIEFING_SCOPES.map((s) => (
            <DropdownMenuRadioItem key={s.value} value={s.value}>
              {s.label}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** The cards under the line. */
function BriefingBody({
  projects,
  columns,
  selectedId,
  onSelect,
  onOpenProjectSelect,
}: {
  projects: BriefingProject[]
  columns: number
  selectedId: string | null
  onSelect: (id: string | null) => void
  onOpenProjectSelect?: () => void
}) {
  const { shown, more } = splitBriefing(projects, columns)
  return (
    <>
      <div className="cp-co-grid" style={{ ['--cp-co-cols' as string]: String(columns) }} role="group" aria-label="Projects">
        {shown.map((p) => (
          <BriefingCard
            key={p.id}
            project={p}
            selected={selectedId === p.id}
            dim={selectedId != null && selectedId !== p.id}
            onSelect={() => onSelect(selectedId === p.id ? null : p.id)}
          />
        ))}
      </div>
      {more && (
        <button type="button" className="cp-co-more" onClick={onOpenProjectSelect} disabled={!onOpenProjectSelect}>
          <span className={more.needYou > 0 ? 'cp-co-needs' : ''}>{moreLine(more)}</span>
          <ChevronRight size={16} aria-hidden="true" />
        </button>
      )}
    </>
  )
}

const WORD_ICON = { done: Check, failed: X, browser: KeyRound } as const

export interface BriefingProps {
  summary: Live<SummaryResponse>
  scope: BriefingScope
  onScope: (scope: BriefingScope) => void
  projects: ProjectRow[]
  selectedProjectId: string | null
  onSelectProject: (id: string | null) => void
  onOpenProjectSelect?: () => void
  /** Browsers that got a chat key since then. */
  newBrowsers: number
  /** Sharing, where each browser is listed with Block. */
  onOpenBrowsers: () => void
  /** Connecting again: when what it says is from. */
  asOf: number | null
  phone: boolean
}

export function Briefing({ summary: live, scope, onScope, projects: rows, selectedProjectId, onSelectProject, onOpenProjectSelect, newBrowsers, onOpenBrowsers, asOf: old, phone }: BriefingProps) {
  const [open, setOpen] = usePaneState<boolean>('control-plane:briefing:open', false)
  const summary = live.data
  const { ref, width } = useWidth()
  const columns = width >= 640 ? 4 : 2
  const projects = useMemo(() => (summary ? briefingOf(summary, rows) : []), [summary, rows])
  const words = summary ? briefingLine(summary, newBrowsers) : []
  const title = BRIEFING_SCOPES.find((s) => s.value === scope)?.label ?? 'Since you last looked'

  if (!summary && live.error) {
    return (
      <StatusPanel
        variant="warn"
        headline="Couldn't build the briefing"
        detail="The work below is still live."
        action={
          <Button size="sm" variant="secondary" onClick={live.refresh}>
            <RefreshCw size={16} aria-hidden="true" />
            Try again
          </Button>
        }
      />
    )
  }

  const quiet = projects.length > 0 && projects.every((p) => p.marks.length === 0)
  return (
    <section className="cp-fs-briefing" aria-label="Briefing" ref={ref}>
      <div className={`cp-fs-brief ${phone ? 'is-phone' : ''}`}>
        <button type="button" className="cp-fs-brief-t" aria-expanded={open} aria-label={[title, words.length ? words.map((w) => w.text).join(', ') : 'nothing new'].join(': ')} disabled={!summary} onClick={() => setOpen(!open)} />
        {old != null || live.loading ? <LoaderCircle size={16} className="iii-ui-spin" aria-hidden="true" /> : <History size={16} aria-hidden="true" />}
        {open && summary ? <ScopeMenu scope={scope} onScope={onScope} /> : <b>{title}</b>}
        {!summary && <Skeleton className="cp-ui-sk" style={{ width: 160 }} />}
        {summary && words.length === 0 && <span className="cp-ui-faint">Nothing new</span>}
        {phone && <span className="cp-ui-sp" />}
        {words.map((w) => {
          const Icon = WORD_ICON[w.id]
          const inner = (
            <>
              <Icon size={16} className={`is-${w.id}`} aria-hidden="true" />
              {phone ? w.n : w.text}
            </>
          )
          return w.id === 'browser' ? (
            <button key={w.id} type="button" className="cp-fs-brief-w" aria-label={`${w.text}. Open Sharing`} onClick={onOpenBrowsers}>
              {inner}
            </button>
          ) : (
            <span key={w.id} className="cp-fs-brief-w" aria-hidden="true">
              {inner}
            </span>
          )
        })}
        {!phone && <span className="cp-ui-sp" />}
        {old != null && !phone && <span className="cp-ui-faint">{asOf(old).replace('As', 'as')}</span>}
        {open ? <ChevronDown size={16} aria-hidden="true" /> : <ChevronRight size={16} aria-hidden="true" />}
      </div>
      {open && summary && (
        <div className="cp-co-body">
          <div className="cp-co-head">
            <span className="cp-ui-sp cp-co-spent">
              <span className="cp-co-k">Spent today</span> <span className="cp-ui-mono">{money(summary.machine.cost_today_usd)}</span>
            </span>
          </div>
          {projects.length === 0 && <EmptyState compact icon={Folder} title="No projects yet" description="A project appears here when work runs in one of its folders. Start an agent with New work." />}
          {quiet && <p className="cp-co-note">{quietLine(projects.length)}</p>}
          <BriefingBody projects={projects} columns={columns} selectedId={selectedProjectId} onSelect={onSelectProject} onOpenProjectSelect={onOpenProjectSelect} />
        </div>
      )}
    </section>
  )
}
