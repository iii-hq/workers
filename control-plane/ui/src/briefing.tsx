/**
 * The briefing: "Since you last looked", one card per project (empresa §1.4, boards C2, C4, C8a).
 *
 * `<Briefing host projects selectedProjectId onSelectProject onOpenProjectSelect? offline? cloud? />`
 * - `projects`: the page's project rows (names for a project the summary names by id only).
 * - `selectedProjectId` / `onSelectProject(id|null)`: the Project filter. A card sets it; the same
 *   card again, or Esc inside the briefing, clears it.
 * - `onOpenProjectSelect`: "n more projects" opens the page's Project Select.
 * - `offline`: the page says iii cannot be reached; cards dim and say how old the numbers are.
 * - `cloud`: `{url, signedOut, onSignIn}` for "Your other machines" (counts come from `other_machines`).
 * The shared pieces are exported: `BriefingCard`, `MarkStrip`, `SpendBar`, `BriefingBody` (the chat card draws the same).
 */

import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  EmptyState,
  type Host,
  Panel,
  PanelBody,
  PanelHeader,
  Skeleton,
  StatusPanel,
} from '@iii-dev/console-ui'
import { formatRelative } from '@iii-dev/console-ui/format'
import { ArrowUpRight, ChevronDown, ChevronRight, Folder, Laptop, RefreshCw, Ticket } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import { markSeen } from './api-company'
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
  otherMachinesLine,
  projectBadge,
  quietLine,
  spendFill,
  splitBriefing,
  stripFits,
  ticketsLine,
} from './company'
import { useBriefingSettings, useMarkSeen, useSummary } from './live-company'
import { useWidth } from './media'
import type { ProjectRow, SummaryResponse } from './types'

const MARK_CLASS: Record<MarkKind, string> = { wait: 'is-wait', stuck: 'is-stuck', run: 'is-run', done: 'is-done', sched: 'is-sched' }
const MARK_WORD: Record<MarkKind, string> = { wait: 'waits for you', stuck: 'stuck', run: 'running', done: 'done', sched: 'scheduled' }

/** One mark per piece of work (8 × 16); the bar of the same colours when they no longer fit one line. */
export function MarkStrip({ marks }: { marks: readonly MarkKind[] }) {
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

/** "Spent" · a 4 px bar against the budget that applies · "$x.xx"; no budget hides the bar, nothing counted is "—". */
export function SpendBar({ spend }: { spend: BriefingProject['spend'] }) {
  const fill = spendFill(spend)
  return (
    <span className="cp-co-spend">
      <span className="cp-co-k">Spent</span>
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

function Skeletons({ n }: { n: number }) {
  return (
    <div className="cp-co-grid" aria-busy="true" aria-label="Loading the briefing">
      {Array.from({ length: n }, (_, i) => (
        <div key={`sk-${i}`} className="cp-co-card is-skeleton">
          <Skeleton className="cp-co-sk" />
          <Skeleton className="cp-co-sk is-bar" />
          <Skeleton className="cp-co-sk is-short" />
        </div>
      ))}
    </div>
  )
}

function ScopeMenu({ scope, onScope, onCollapse }: { scope: BriefingScope; onScope: (s: BriefingScope) => void; onCollapse: () => void }) {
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
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={onCollapse}>Collapse briefing</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** The cards under the header: shared by the Work tab and the chat's Briefing card. */
export function BriefingBody({
  projects,
  columns,
  selectedId,
  onSelect,
  onOpenProjectSelect,
  dim,
  limit,
}: {
  projects: BriefingProject[]
  columns: number
  selectedId: string | null
  onSelect: (id: string | null) => void
  onOpenProjectSelect?: () => void
  dim: boolean
  /** A chat card shows the first few only. */
  limit?: number
}) {
  const { shown, more } = limit ? { shown: projects.slice(0, limit), more: null } : splitBriefing(projects, columns)
  return (
    <>
      <div className="cp-co-grid" style={{ ['--cp-co-cols' as string]: String(columns) }} role="group" aria-label="Projects">
        {shown.map((p) => (
          <BriefingCard
            key={p.id}
            project={p}
            selected={selectedId === p.id}
            dim={dim || (selectedId != null && selectedId !== p.id)}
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

function OtherMachines({ summary, cloud }: { summary: SummaryResponse | null; cloud: BriefingProps['cloud'] }) {
  const other = summary?.other_machines
  if (cloud?.signedOut) {
    return (
      <div className="cp-co-other">
        <Laptop size={16} aria-hidden="true" />
        <span className="cp-ui-faint">Your other machines: sign in to iii cloud to see them here.</span>
        {cloud.onSignIn && (
          <Button variant="ghost" size="sm" className="cp-ui-sp" onClick={cloud.onSignIn}>
            Sign in
          </Button>
        )}
      </div>
    )
  }
  if (!other || other.machines <= 0) return null
  const line = otherMachinesLine(other.machines, other.needing_you)
  const url = cloud?.url ? `${cloud.url.replace(/\/$/, '')}/account/devices` : null
  return (
    <div className="cp-co-other">
      <Laptop size={16} aria-hidden="true" />
      <span>
        {line.text}
        {line.needs && (
          <>
            {' · '}
            <i className="cp-co-dot is-wait" aria-hidden="true" /> {line.needs}
          </>
        )}
      </span>
      {url && (
        <a className="cp-ui-sp cp-co-link" href={url} target="_blank" rel="noreferrer">
          Open in iii cloud <ArrowUpRight size={16} aria-hidden="true" />
        </a>
      )}
    </div>
  )
}

export interface BriefingProps {
  host: Host
  projects: ProjectRow[]
  selectedProjectId: string | null
  onSelectProject: (id: string | null) => void
  onOpenProjectSelect?: () => void
  offline?: boolean
  cloud?: { url?: string | null; signedOut?: boolean; onSignIn?: () => void }
}

export function Briefing({ host, projects: rows, selectedProjectId, onSelectProject, onOpenProjectSelect, offline, cloud }: BriefingProps) {
  const { scope, setScope, collapsed, setCollapsed } = useBriefingSettings()
  const live = useSummary(host, scope)
  const summary = live.data
  const { ref, width } = useWidth()
  const columns = width >= 640 ? 4 : 2
  const projects = useMemo(() => (summary ? briefingOf(summary, rows) : []), [summary, rows])
  const visible = summary != null && !collapsed
  useMarkSeen(() => void markSeen(host.iii), visible)

  // Esc inside the briefing clears the selected card.
  const root = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = root.current
    if (!el) return
    const on = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && selectedProjectId) onSelectProject(null)
    }
    el.addEventListener('keydown', on)
    return () => el.removeEventListener('keydown', on)
  }, [selectedProjectId, onSelectProject])

  const noWork = summary != null && summary.projects.length === 0
  const quiet = summary != null && projects.length > 0 && projects.every((p) => p.marks.length === 0)
  const spent = summary?.machine.cost_today_usd ?? null

  let body: React.ReactNode
  if (!summary && live.loading) body = <Skeletons n={columns} />
  else if (!summary && live.error) {
    body = (
      <StatusPanel
        variant="warn"
        headline="Couldn't build the briefing"
        detail="The tree below is still live."
        action={
          <Button size="sm" variant="secondary" onClick={live.refresh}>
            <RefreshCw size={16} aria-hidden="true" />
            Try again
          </Button>
        }
      />
    )
  } else if (noWork) {
    body = <EmptyState compact icon={Folder} title="No projects yet" description="A project appears here when work runs in one of its folders. Start an agent with New work." />
  } else if (summary) {
    body = (
      <>
        {offline && (
          <p className="cp-co-note" role="status">
            Can't reach iii. These are the numbers from {formatRelative(summary.at)} ago.
          </p>
        )}
        {quiet && <p className="cp-co-note">{quietLine(projects.length)}</p>}
        <BriefingBody
          projects={projects}
          columns={columns}
          selectedId={selectedProjectId}
          onSelect={onSelectProject}
          onOpenProjectSelect={onOpenProjectSelect}
          dim={Boolean(offline)}
        />
        <OtherMachines summary={summary} cloud={cloud} />
      </>
    )
  } else body = null

  if (collapsed && summary && !noWork) {
    return (
      <Panel className="cp-co-panel is-collapsed" ref={root}>
        <button type="button" className="cp-co-collapsed" aria-expanded="false" onClick={() => setCollapsed(false)}>
          <ChevronRight size={16} aria-hidden="true" />
          <span className="cp-co-cname">Since you last looked</span>
          {projects.slice(0, 8).map((p) => (
            <span key={p.id} className="cp-co-mini" title={p.name}>
              <b>{p.letter}</b>
              <MarkStrip marks={p.marks.slice(0, 6)} />
            </span>
          ))}
        </button>
      </Panel>
    )
  }

  return (
    <Panel className={`cp-co-panel ${offline ? 'is-offline' : ''}`} ref={root} aria-label="Briefing">
      <PanelHeader className="cp-co-head">
        <ScopeMenu scope={scope} onScope={setScope} onCollapse={() => setCollapsed(true)} />
        <span className="cp-ui-sp cp-co-spent">
          <span className="cp-co-k">Spent today</span> <span className="cp-ui-mono">{money(spent)}</span>
        </span>
      </PanelHeader>
      <PanelBody className="cp-co-body">
        <div ref={ref} className="cp-co-measure" />
        {body}
      </PanelBody>
    </Panel>
  )
}
