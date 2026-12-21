import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
  StatusDot,
  StatusPanel,
} from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import {
  Bot,
  Box,
  Calendar,
  CheckCircle2,
  ChevronDown,
  CircleDashed,
  Container,
  Cpu,
  Plug,
  ChevronRight,
  Clock,
  Cloud,
  Ellipsis,
  ExternalLink,
  Eye,
  GitCommitHorizontal,
  Globe,
  Hash,
  Link,
  Mail,
  MessageCircle,
  MessageSquare,
  Pause,
  Play,
  RotateCcw,
  Send,
  Server,
  Square,
  SquareTerminal,
  Terminal,
  Ticket,
  User,
  X,
} from '@iii-workers/icons'
import { useMemo, useRef, useState } from 'react'
import { respond } from './api'
import { outsideParts, outsideTitle, type OutsideParts, OUTSIDE_SUB, OUTSIDE_WORD } from './model-outside'
import { isTicket, ticketHasNoAgent, ticketKey, ticketTitle } from './company'
import {
  cpuShare,
  type DotTone,
  type FlatItem,
  flattenRows,
  FIRST_CHILDREN,
  type Flags,
  type MenuId,
  memShare,
  menuItems,
  minutesWord,
  offersAssign,
  pathText,
  type ProjectGroup,
  quickActions,
  type QuickId,
  type RowKind,
  rowKindOf,
  rowKindWord,
  startedByCell,
  statusOf,
  type StartedBy,
  startsOpen,
} from './model-work'
import { fromCloud } from './model'
import { isOutside, outsideKind } from './model-outside'
import type { NeedsHandlers } from './needsyou'
import type { TreeNode } from './model'
import type { ActivitySummary, AttentionItem, PreviewRequest } from './types'

/** What the tree asks of the page. */
export interface WorkHandlers extends NeedsHandlers {
  onNewWork: () => void
  onAssign: (ticket: ActivitySummary) => void
  onAsk: (activity: ActivitySummary) => void
  onMessage: (activity: ActivitySummary) => void
  onOpenChat: (activity: ActivitySummary) => void
  onOpen: (activityId: string) => void
  onOpenTicket: (ticket: ActivitySummary) => void
  onOpenPort?: (port: number) => void
  /** Stop something outside iii: asks once, then stops it. */
  onStopOutside?: (activity: ActivitySummary, anchor: HTMLElement | null) => void
  /** `open` on an agent outside tmux that can be opened. */
  onOpenTerminal?: (activity: ActivitySummary) => void
  /** Adopt an observed activity; without it the preview of `adopt` opens. */
  onAdopt?: (activity: ActivitySummary) => void
}

/** The class of a row in the preview: tinted, tagged, or left alone. */
export type BlastEffect = 'stop' | 'keep' | 'aff' | 'uses' | 'skip'

export interface TreeCtx {
  byId: ReadonlyMap<string, ActivitySummary>
  all: readonly ActivitySummary[]
  flags: Flags
  orphanItems: ReadonlyMap<string, AttentionItem>
  now: number
  cpuCount: number | null
  memTotal: number | null
  selectedId: string | null
  /** `detail`: the side panel is open, the tree keeps Name, Status, CPU, Memory and ⋯. */
  columns: 'full' | 'detail'
  narrow: boolean
  blast?: ReadonlyMap<string, { effect: BlastEffect; text: string }> | null
  handlers: WorkHandlers
  onSelect: (id: string | null) => void
  projectName: (id: string | null) => string | null
}

const KIND_ICON: Record<RowKind, typeof Bot> = {
  agent: Bot,
  subagent: Bot,
  workflow: Box,
  step: GitCommitHorizontal,
  shell: SquareTerminal,
  devserver: SquareTerminal,
  browser: Globe,
  schedule: Clock,
  worker: Server,
  ticket: Ticket,
  terminal: Bot,
  outsideport: Plug,
  outsideproc: Cpu,
  container: Container,
  other: Box,
}

const START_ICON = { you: User, chat: MessageSquare, slack: Hash, telegram: Send, whatsapp: MessageCircle, email: Mail, ticket: Ticket, schedule: Calendar, cloud: Cloud, terminal: Terminal, parent: Bot, seen: Eye, iii: Server, outside: CircleDashed, docker: Container } as const

const QUICK_ICON: Record<QuickId, typeof Bot> = {
  pause: Pause,
  resume: Play,
  stop: Square,
  close: X,
  restart: RotateCcw,
  run_now: Play,
  open_port: ExternalLink,
  open_pane: SquareTerminal,
  open_ticket: ExternalLink,
  assign: Bot,
  open_worker: Server,
  open_terminal: SquareTerminal,
}

/** A 40×4 bar on the active track plus a mono value; warn fill on a heavy row; "—" when unknown. */
export function ResourceBar({ value, label, warn }: { value: number | null; label: string; warn?: boolean }) {
  if (value == null) return <span className="cp-wk-res cp-ui-mono cp-ui-ghost">—</span>
  return (
    <span className="cp-wk-res">
      <span className={`cp-wk-bar ${warn ? 'is-warn' : ''}`} aria-hidden="true">
        <i style={{ width: `${Math.max(2, Math.round(value * 100))}%` }} />
      </span>
      <span className="cp-ui-mono">{label}</span>
    </span>
  )
}

function Guides({ guides, depth, last, leaf }: { guides: ('line' | 'blank')[]; depth: number; last: boolean; leaf: boolean }) {
  if (depth === 0) return null
  return (
    <span className="cp-wk-guides" aria-hidden="true">
      {guides.map((g, i) => (
        <i key={i} className={`cp-wk-g is-${g}`} />
      ))}
      <i className={`cp-wk-g ${last ? 'is-elbow' : 'is-tee'} ${leaf ? 'is-leaf' : ''}`} />
    </span>
  )
}

function descendants(node: TreeNode): { count: number; waits: boolean } {
  let count = 0
  let waits = false
  const walk = (n: TreeNode) => {
    for (const c of n.children) {
      count += 1
      if (c.activity.attention_count > 0 || c.activity.observed_state === 'waiting') waits = true
      walk(c)
    }
  }
  walk(node)
  return { count, waits }
}

const BLAST_WORD: Record<BlastEffect, string> = { stop: 'Will stop', keep: 'Kept · shared', aff: 'Loses port', uses: 'Uses port', skip: 'Skipped' }

function StatusCell({ a, rk, ctx }: { a: ActivitySummary; rk: RowKind; ctx: TreeCtx }) {
  const blast = ctx.blast?.get(a.id)
  if (blast) return <span className={`cp-wk-tag is-${blast.effect}`}>{blast.text || BLAST_WORD[blast.effect]}</span>
  const status = statusOf(a, rk, {
    orphan: ctx.flags.orphans.has(a.id),
    heavy: ctx.flags.heavy.has(a.id),
    waitsOn: ctx.flags.waits.get(a.id) ?? null,
    terminalWaits: ctx.flags.terminalWaits.has(a.id),
    noAgent: rk === 'ticket' && ticketHasNoAgent(a, ctx.all),
    now: ctx.now,
  })
  return (
    <span className="cp-wk-status">
      <span className={status.hollow ? 'cp-wk-ring' : undefined}>
        <StatusDot tone={status.dot as DotTone} pulse={status.pulse} />
      </span>
      <span className="cp-wk-word">{status.word}</span>
      <StatusDetail status={status} rk={rk} a={a} onAssign={ctx.handlers.onAssign} />
    </span>
  )
}

/** "· detail", and on a ticket with no agent the faint "· Assign" link, in the wide and the narrow row alike. */
export function StatusDetail({ status, rk, a, onAssign }: { status: { detail: string | null }; rk: RowKind; a: ActivitySummary; onAssign: (ticket: ActivitySummary) => void }) {
  if (!status.detail) return null
  return (
    <span className="cp-ui-faint cp-wk-detail">
      · {status.detail}
      {offersAssign(rk, status.detail) && (
        <>
          {' · '}
          <button type="button" className="cp-wk-link" onClick={() => onAssign(a)}>
            Assign
          </button>
        </>
      )}
    </span>
  )
}

function StartedCell({ by }: { by: StartedBy | null }) {
  if (!by) return <span className="cp-ui-ghost">—</span>
  const Icon = by.glyph === 'ticket-key' ? null : START_ICON[by.glyph]
  return (
    <span className={`cp-wk-by ${by.ended ? 'is-ended' : ''}`}>
      {Icon && <Icon size={16} />}
      <span className={by.glyph === 'ticket-key' ? 'cp-ui-mono' : undefined}>{by.word}</span>
    </span>
  )
}

function previewFor(a: ActivitySummary, action: string): PreviewRequest {
  return { action, target: { activity_id: a.id }, title: a.name }
}

function runQuick(id: QuickId, a: ActivitySummary, ctx: TreeCtx, anchor: HTMLElement | null = null) {
  const h = ctx.handlers
  if (id === 'stop' && isOutside(a) && h.onStopOutside) return h.onStopOutside(a, anchor)
  switch (id) {
    case 'open_terminal':
      return h.onOpenTerminal?.(a)
    case 'pause':
    case 'resume':
    case 'stop':
    case 'close':
    case 'restart':
      return h.onPreview(previewFor(a, id))
    case 'run_now':
      return h.onPreview(previewFor(a, 'run'))
    case 'open_port': {
      const port = a.ports?.[0]
      if (port != null) (h.onOpenPort ?? ((p) => window.open(`http://localhost:${p}`, '_blank', 'noopener')))(port)
      return
    }
    case 'open_pane':
      return h.onOpenPane({ activity: a })
    case 'open_ticket':
      return h.onOpenTicket(a)
    case 'assign':
      return h.onAssign(a)
    default:
      return h.onOpen(a.id)
  }
}

function runMenu(id: MenuId, a: ActivitySummary, ctx: TreeCtx, anchor: HTMLElement | null = null) {
  const h = ctx.handlers
  if (id === 'stop' && isOutside(a) && h.onStopOutside) return h.onStopOutside(a, anchor)
  switch (id) {
    case 'open_terminal':
      return h.onOpenTerminal?.(a)
    case 'details':
    case 'uses':
    case 'edit_schedule':
    case 'open_worker':
    case 'open_cloud':
      return h.onOpen(a.id)
    case 'session':
    case 'chat':
      return h.onOpenChat(a)
    case 'run_now':
      return h.onPreview(previewFor(a, 'run'))
    case 'pause':
    case 'resume':
    case 'stop':
    case 'close':
    case 'restart':
      return h.onPreview(previewFor(a, id))
    case 'copy_command':
      return void navigator.clipboard?.writeText(a.name)
    case 'open_port':
      return runQuick('open_port', a, ctx)
    case 'adopt':
      return h.onAdopt ? h.onAdopt(a) : h.onPreview(previewFor(a, 'adopt'))
    case 'keep': {
      const item = ctx.orphanItems.get(a.id)
      if (item) void respond(h.host.iii, item.id, 'keep').then(() => h.onChanged())
      return
    }
    case 'ask':
      return h.onAsk(a)
    case 'message':
      return h.onMessage(a)
    case 'assign':
      return h.onAssign(a)
    case 'open_pane':
      return h.onOpenPane({ activity: a })
    case 'open_ticket':
      return h.onOpenTicket(a)
  }
}

function RowMenu({ a, rk, ctx }: { a: ActivitySummary; rk: RowKind; ctx: TreeCtx }) {
  const items = menuItems(a, rk, { orphan: ctx.flags.orphans.has(a.id), fromCloud: fromCloud(a), noAgent: rk === 'ticket' && ticketHasNoAgent(a, ctx.all) })
  const trigger = useRef<HTMLButtonElement>(null)
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton ref={trigger} label="More actions" size={ctx.narrow ? 'lg' : 'sm'} variant="ghost">
          <Ellipsis size={16} />
        </IconButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {items.map((m, i) => (
          <span key={`${m.id}-${i}`}>
            {m.separatorBefore && <DropdownMenuSeparator />}
            <DropdownMenuItem disabled={m.disabled} onSelect={() => !m.note && runMenu(m.id, a, ctx, trigger.current)}>
              {m.note ? (
                <span className="cp-ui-faint cp-wk-note-line">
                  <Eye size={16} /> {m.label}
                </span>
              ) : (
                m.label
              )}
            </DropdownMenuItem>
          </span>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

function PortCell({ a }: { a: ActivitySummary }) {
  const own = a.ports?.[0]
  if (own != null)
    return (
      <a className="cp-wk-port cp-ui-mono" href={`http://localhost:${own}`} target="_blank" rel="noreferrer" onClick={(e) => e.stopPropagation()}>
        :{own}
      </a>
    )
  const uses = a.uses_ports?.[0]
  if (uses != null)
    return (
      <span className="cp-wk-port is-uses cp-ui-mono" title={`Uses :${uses}`}>
        <Link size={16} />:{uses}
      </span>
    )
  return <span className="cp-ui-ghost">—</span>
}

export interface RowProps {
  a: ActivitySummary
  parent: ActivitySummary | null
  ctx: TreeCtx
  depth?: number
  guides?: ('line' | 'blank')[]
  last?: boolean
  leaf?: boolean
  open?: boolean
  onToggle?: () => void
  /** "+n" chip when collapsed. */
  collapsed?: { count: number; waits: boolean } | null
  /** The path after the name, in the flat view. */
  path?: string | null
  dim?: boolean
  /** Same-kind siblings grouped into this one row: "Step name × n". */
  times?: { nodes: ActivitySummary[]; running: number; waiting: number }
}

export function WorkRow({ a, parent, ctx, depth = 0, guides = [], last = true, leaf = true, open, onToggle, collapsed, path, dim, times }: RowProps) {
  const rk = rowKindOf(a, parent)
  const Icon = KIND_ICON[rk]
  const orphan = ctx.flags.orphans.has(a.id)
  const heavy = ctx.flags.heavy.has(a.id)
  const by = startedByCell(a, parent, rk)
  const quick = quickActions(a, rk, { noAgent: rk === 'ticket' && ticketHasNoAgent(a, ctx.all), orphan }).slice(0, 2)
  const selected = ctx.selectedId === a.id
  const blast = ctx.blast?.get(a.id)
  const faded = ctx.blast != null && !blast
  const isTk = isTicket(a.kind)
  const nameEl = times ? (
    <span className="cp-wk-nm">
      {a.label || rowKindWord(rk)} <span className="cp-ui-faint">× {times.nodes.length}</span>
    </span>
  ) : isTk ? (
    <>
      <span className="cp-ui-mono cp-wk-key">{ticketKey(a)}</span>
      <span className="cp-wk-nm">{ticketTitle(a)}</span>
    </>
  ) : outsideKind(a) && rk !== 'terminal' ? (
    (() => {
      const o = outsideTitle(a)
      return (
        <>
          <span className="cp-wk-nm">{o.title}</span>
          {o.sub && <span className={`cp-wk-cmd ${o.mono ? 'cp-ui-mono' : ''}`}>{o.sub}</span>}
        </>
      )
    })()
  ) : rk === 'terminal' ? (
    <span className="cp-wk-nm">{a.name}</span>
  ) : (
    <>
      <span className="cp-wk-nm">{a.label || rowKindWord(rk)}</span>
      {a.name && a.name !== a.label && <span className={`cp-wk-cmd ${rk === 'shell' || rk === 'devserver' ? 'cp-ui-mono' : ''}`}>{a.name}</span>}
    </>
  )
  const caret = leaf ? (
    <span className="cp-wk-caret" />
  ) : (
    <IconButton label={open ? `Collapse ${a.name}` : `Expand ${a.name}`} size="xs" variant="ghost" data-toggle="" onClick={onToggle}>
      {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
    </IconButton>
  )
  const cls = [
    'cp-wk-row',
    ctx.narrow ? 'is-narrow' : '',
    selected ? 'is-selected' : '',
    blast ? `is-blast-${blast.effect}` : '',
    faded ? 'is-faded' : '',
    dim ? 'is-dim' : '',
    a.observed_state === 'unknown' ? 'is-unknown' : '',
  ]
    .filter(Boolean)
    .join(' ')
  const chip =
    collapsed && collapsed.count > 0 ? (
      <span className={`cp-wk-plus ${collapsed.waits ? 'is-warn' : ''}`}>
        {collapsed.waits && <StatusDot tone="warn" />}+{collapsed.count}
      </span>
    ) : null
  const main = (
    <span className="cp-wk-name">
      <Guides guides={guides} depth={depth} last={last} leaf={leaf} />
      {caret}
      <span className="cp-wk-glyph" aria-hidden="true">
        <Icon size={16} />
      </span>
      <button type="button" className="cp-wk-open" data-open="" onClick={() => (times && onToggle ? onToggle() : ctx.onSelect(selected ? null : a.id))} onDoubleClick={() => ctx.handlers.onOpen(a.id)}>
        {nameEl}
      </button>
      {chip}
      {path && !ctx.narrow && ctx.columns === 'full' && <span className="cp-wk-path cp-ui-faint">{path}</span>}
    </span>
  )
  const actions = (
    <span className="cp-wk-acts">
      {!ctx.narrow && ctx.columns === 'full' &&
        quick.map((q) => {
          const QI = QUICK_ICON[q.id]
          return (
            <IconButton key={q.id} label={q.label} size="sm" variant="ghost" onClick={(e) => runQuick(q.id, a, ctx, e.currentTarget)}>
              <QI size={16} />
            </IconButton>
          )
        })}
      <RowMenu a={a} rk={rk} ctx={ctx} />
    </span>
  )
  const sum = (pick: (x: ActivitySummary) => number | null) => {
    const vals = (times?.nodes ?? [a]).map(pick).filter((v): v is number => v != null)
    return vals.length ? vals.reduce((n, v) => n + v, 0) : null
  }
  const cpuSum = sum((x) => x.cpu_percent)
  const memSum = sum((x) => x.rss_bytes)
  const cpuEl = <ResourceBar value={cpuShare(cpuSum, ctx.cpuCount)} label={cpuSum != null ? `${Math.round(cpuSum)}%` : ''} warn={heavy} />
  const memEl = <ResourceBar value={memShare(memSum, ctx.memTotal)} label={memSum != null ? formatBytes(memSum) : ''} />
  if (ctx.narrow) {
    const status = statusOf(a, rk, { orphan, heavy, waitsOn: ctx.flags.waits.get(a.id) ?? null, terminalWaits: ctx.flags.terminalWaits.has(a.id), noAgent: rk === 'ticket' && ticketHasNoAgent(a, ctx.all), now: ctx.now })
    return (
      <div role="row" data-row="" data-key={`row:${a.id}`} tabIndex={-1} aria-level={depth + 1} aria-expanded={leaf ? undefined : open} className={cls}>
        <div className="cp-wk-l1" role="gridcell">
          {main}
          {cpuEl}
          {actions}
        </div>
        <div className="cp-wk-l2" role="gridcell">
          <StatusDot tone={status.dot as DotTone} pulse={status.pulse} />
          <span className="cp-wk-word">{status.word}</span>
          <StatusDetail status={status} rk={rk} a={a} onAssign={ctx.handlers.onAssign} />
          {by && <span className={`cp-ui-faint ${by.ended ? 'cp-wk-struck' : ''}`}>· {by.narrow}</span>}
          {(a.ports?.[0] != null || a.uses_ports?.[0] != null) && (
            <span className="cp-ui-faint">
              · <PortCell a={a} />
            </span>
          )}
        </div>
      </div>
    )
  }
  return (
    <div role="row" data-row="" data-key={`row:${a.id}`} tabIndex={-1} aria-level={depth + 1} aria-expanded={leaf ? undefined : open} className={cls} data-cols={ctx.columns}>
      <div role="gridcell" className="cp-wk-c-name">
        {main}
      </div>
      <div role="gridcell" className="cp-wk-c-status">
        {times ? (
          <span className="cp-wk-status">
            <StatusDot tone={times.waiting > 0 ? 'warn' : 'accent'} />
            <span className="cp-wk-word">{times.running} running</span>
            {times.waiting > 0 && <span className="cp-ui-faint">· {times.waiting} waiting</span>}
          </span>
        ) : (
          <StatusCell a={a} rk={rk} ctx={ctx} />
        )}
      </div>
      {ctx.columns === 'full' && (
        <div role="gridcell" className="cp-wk-c-by">
          <StartedCell by={by} />
        </div>
      )}
      <div role="gridcell" className="cp-wk-c-cpu">
        {cpuEl}
      </div>
      <div role="gridcell" className="cp-wk-c-mem">
        {memEl}
      </div>
      {ctx.columns === 'full' && (
        <>
          <div role="gridcell" className="cp-wk-c-port">
            <PortCell a={a} />
          </div>
          <div role="gridcell" className="cp-wk-c-age cp-ui-mono">
            {minutesWord(a.started_at, ctx.now) ?? '—'}
          </div>
        </>
      )}
      <div role="gridcell" className="cp-wk-c-act">
        {actions}
      </div>
    </div>
  )
}

function ColumnHeader({ columns }: { columns: 'full' | 'detail' }) {
  return (
    <div className="cp-wk-colh" role="row" data-cols={columns}>
      <span role="columnheader">Name</span>
      <span role="columnheader">Status</span>
      {columns === 'full' && <span role="columnheader">Started by</span>}
      <span role="columnheader">CPU</span>
      <span role="columnheader">Memory</span>
      {columns === 'full' && (
        <>
          <span role="columnheader">Port</span>
          <span role="columnheader" className="cp-wk-r">
            Age
          </span>
        </>
      )}
      <span role="columnheader" />
    </div>
  )
}

/** A line that stands for hidden rows: caret, glyph, label, count and a faint summary. */
export function FoldLine({ icon, label, count, summary, open, onToggle, tick }: { icon: React.ReactNode; label: string; count: number | string; summary?: string | null; open: boolean; onToggle: () => void; tick?: boolean }) {
  return (
    <button type="button" className="cp-wk-fold" data-row="" data-key={`fold:${label}`} tabIndex={-1} aria-expanded={open} onClick={onToggle}>
      {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
      <span className="cp-wk-glyph" aria-hidden="true">
        {icon}
      </span>
      <span className="cp-wk-nm">{label}</span>
      <Badge variant="default" className={tick ? 'cp-wk-tick' : undefined}>
        {count}
      </Badge>
      {summary && <span className="cp-ui-faint cp-wk-sum">{summary}</span>}
    </button>
  )
}

function groupTotals(totals: ProjectGroup['totals'], ctx: TreeCtx) {
  return (
    <span className="cp-wk-tot">
      <ResourceBar value={totals.hasCpu ? cpuShare(totals.cpu, ctx.cpuCount) : null} label="" />
      <span className="cp-ui-mono cp-ui-faint">
        {[totals.hasCpu ? `${Math.round(totals.cpu)}%` : null, totals.hasRss ? formatBytes(totals.rss) : null].filter(Boolean).join(' · ') || '—'}
      </span>
    </span>
  )
}

function toggled(set: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(set)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  return next
}

/** One Panel per project: header, treegrid, then the Finished and Scheduled folds. */
export function ProjectPanel({
  group,
  ctx,
  index,
  total,
  forceOpen,
  visibleIds,
}: {
  group: ProjectGroup
  ctx: TreeCtx
  index: number
  total: number
  forceOpen: boolean
  /** When a filter or search is on, only these ids show. */
  visibleIds: ReadonlySet<string> | null
}) {
  const [open, setOpen] = useState(() => startsOpen(group, index, total, forceOpen))
  const [closed, setClosed] = useState<ReadonlySet<string>>(new Set())
  const [shownAll, setShownAll] = useState<ReadonlySet<string>>(new Set())
  const [openGroups, setOpenGroups] = useState<ReadonlySet<string>>(new Set())
  const [finishedOpen, setFinishedOpen] = useState(false)
  const [scheduledOpen, setScheduledOpen] = useState(false)
  const roots = useMemo(() => (visibleIds ? pruneTree(group.roots, visibleIds) : group.roots), [group.roots, visibleIds])
  const items = useMemo(() => flattenRows(roots, closed, shownAll, openGroups, FIRST_CHILDREN), [roots, closed, shownAll, openGroups])
  const isOpen = open || forceOpen
  const h = ctx.handlers
  // With a filter on, the Finished fold keeps only the rows that match.
  const finished = useMemo(() => (visibleIds ? group.finished.filter((a) => visibleIds.has(a.id)) : group.finished), [group.finished, visibleIds])
  const lastEnded = finished[0]?.finished_at
  const finishedSummary = lastEnded ? `the last one ended ${minutesWord(lastEnded, ctx.now)} ago` : null
  const nextScheduled = group.scheduled.map((s) => s.next_run_at).filter((n): n is number => n != null).sort((x, y) => x - y)[0]
  return (
    <section className={`cp-wk-panel ${ctx.narrow ? 'is-narrow' : ''}`} aria-label={group.title} data-cols={ctx.columns}>
      <div className="cp-wk-ph">
        <button type="button" className="cp-wk-ph-t" data-row="" data-key={`project:${group.id}`} tabIndex={-1} aria-expanded={isOpen} onClick={() => setOpen(!open)}>
          {isOpen ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
          <span className="cp-wk-pname">{group.title}</span>
        </button>
        {group.running > 0 && <span className="cp-wk-chip">{group.running} running</span>}
        {group.needYou > 0 && <Badge variant="warn">{group.needYou === 1 ? '1 needs you' : `${group.needYou} need you`}</Badge>}
        <span className="cp-ui-sp" />
        {!ctx.narrow && groupTotals(group.totals, ctx)}
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <IconButton label={`More actions for ${group.title}`} size={ctx.narrow ? 'lg' : 'sm'} variant="ghost">
              <Ellipsis size={16} />
            </IconButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            {group.projectId && (
              <>
                <DropdownMenuItem onSelect={() => h.onPreview({ action: 'pause', target: { project_id: group.projectId ?? '' }, title: group.title })}>Pause project…</DropdownMenuItem>
                <DropdownMenuItem onSelect={() => h.onPreview({ action: 'stop', target: { project_id: group.projectId ?? '' }, title: group.title })}>Stop project…</DropdownMenuItem>
                <DropdownMenuSeparator />
              </>
            )}
            <DropdownMenuItem onSelect={() => setOpen(!isOpen)}>{isOpen ? 'Collapse' : 'Expand'}</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      {isOpen && (
        <div role="treegrid" aria-label={group.title} className="cp-wk-grid">
          {!ctx.narrow && <ColumnHeader columns={ctx.columns} />}
          {items.map((it) => {
            if (it.type === 'more')
              return (
                <button key={`more:${it.parentId}`} type="button" className="cp-wk-morerun" data-row="" data-key={`more:${it.parentId}`} tabIndex={-1} onClick={() => setShownAll(toggled(shownAll, it.parentId))}>
                  <Guides guides={it.guides} depth={it.depth} last leaf />
                  {it.count} more in this run
                </button>
              )
            if (it.type === 'group') {
              const e = it.entry
              const first = e.nodes[0]?.activity
              return first ? (
                <WorkRow
                  key={e.key}
                  a={first}
                  parent={it.parent}
                  ctx={ctx}
                  depth={it.depth}
                  guides={it.guides}
                  last={it.last}
                  leaf
                  times={{ nodes: e.nodes.map((n) => n.activity), running: e.running, waiting: e.waiting }}
                  collapsed={{ count: e.nodes.length, waits: e.waiting > 0 }}
                  onToggle={() => setOpenGroups(toggled(openGroups, e.key))}
                />
              ) : null
            }
            const a = it.node.activity
            const sub = descendants(it.node)
            const isClosed = closed.has(a.id)
            return (
              <WorkRow
                key={a.id}
                a={a}
                parent={it.parent}
                ctx={ctx}
                depth={it.depth}
                guides={it.guides}
                last={it.last}
                leaf={it.leaf}
                open={!isClosed}
                onToggle={() => setClosed(toggled(closed, a.id))}
                collapsed={isClosed ? sub : null}
              />
            )
          })}
          {!visibleIds && group.scheduled.length > 0 && (
            <>
              <FoldLine icon={<Clock size={16} />} label="Scheduled" count={group.scheduled.length} summary={nextScheduled ? `Scheduled task · next run in ${Math.max(0, Math.round((nextScheduled - ctx.now) / 60000))} min` : 'Scheduled task'} open={scheduledOpen} onToggle={() => setScheduledOpen(!scheduledOpen)} />
              {scheduledOpen && group.scheduled.map((a) => <WorkRow key={a.id} a={a} parent={null} ctx={ctx} />)}
            </>
          )}
          {finished.length > 0 && (
            <>
              <FoldLine icon={<CheckCircle2 size={16} />} label="Finished" count={finished.length} summary={finishedSummary} open={finishedOpen} onToggle={() => setFinishedOpen(!finishedOpen)} tick />
              {finishedOpen && finished.map((a) => <WorkRow key={a.id} a={a} parent={null} ctx={ctx} dim />)}
            </>
          )}
        </div>
      )}
    </section>
  )
}

/** The forest left when only `keep` ids and the ancestors that lead to them stay. */
function pruneTree(roots: TreeNode[], keep: ReadonlySet<string>): TreeNode[] {
  const walk = (node: TreeNode): TreeNode | null => {
    const children = node.children.map(walk).filter((n): n is TreeNode => n != null)
    return keep.has(node.activity.id) || children.length > 0 ? { activity: node.activity, children } : null
  }
  return roots.map(walk).filter((n): n is TreeNode => n != null)
}

/** The flat sorted view: one Panel, no lines or carets, each row with its path. */
export function FlatPanel({ rows, ctx, chip, onClear, projectNames }: { rows: ActivitySummary[]; ctx: TreeCtx; chip: string; onClear: () => void; projectNames: (id: string | null) => string | null }) {
  return (
    <section className="cp-wk-panel" aria-label="All work" data-cols={ctx.columns}>
      <div className="cp-wk-ph">
        <span className="cp-wk-pname">All work</span>
        <span className="cp-wk-sortchip">
          {chip}
          <IconButton label="Back to the tree" size="xs" variant="ghost" onClick={onClear}>
            <X size={16} />
          </IconButton>
        </span>
        <span className="cp-ui-sp cp-ui-faint cp-wk-sum">{rows.length} items · finished, scheduled and workers stay folded</span>
      </div>
      <div role="grid" aria-label="All work" className="cp-wk-grid is-flat">
        {!ctx.narrow && <ColumnHeader columns={ctx.columns} />}
        {rows.map((a) => (
          <WorkRow key={a.id} a={a} parent={a.parent_id ? (ctx.byId.get(a.parent_id) ?? null) : null} ctx={ctx} path={pathText(a, ctx.byId, projectNames(a.project_id))} />
        ))}
      </div>
    </section>
  )
}

/** Workers: one Panel at the end, collapsed by default. */
export function WorkersPanel({ rows, ctx }: { rows: ActivitySummary[]; ctx: TreeCtx }) {
  const [open, setOpen] = useState(false)
  if (rows.length === 0) return null
  const up = rows.filter((a) => a.observed_state !== 'unknown' && a.observed_state !== 'failed' && a.observed_state !== 'stopped').length
  return (
    <section className="cp-wk-panel" aria-label="Workers" data-cols={ctx.columns}>
      <div className="cp-wk-ph">
        <button type="button" className="cp-wk-ph-t" data-row="" data-key="workers" tabIndex={-1} aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
          <span className="cp-wk-pname">Workers</span>
        </button>
        <span className="cp-wk-chip">
          {up}/{rows.length} connected
        </span>
        <span className="cp-ui-sp" />
        {!ctx.narrow && (
          <span className="cp-ui-mono cp-ui-faint cp-wk-tot">
            {Math.round(rows.reduce((n, a) => n + (a.cpu_percent ?? 0), 0))}%
          </span>
        )}
      </div>
      {open && (
        <div role="grid" aria-label="Workers" className="cp-wk-grid is-flat">
          {!ctx.narrow && <ColumnHeader columns={ctx.columns} />}
          {rows.map((a) => (
            <WorkRow key={a.id} a={a} parent={null} ctx={ctx} />
          ))}
        </div>
      )}
    </section>
  )
}

export type { FlatItem }

/**
 * Outside iii (design/mensagens.md §5.5): programs on this machine that iii didn't start. A dashed part under the
 * projects and before Workers: the ports no project holds first, then the folded heavy processes and Docker
 * containers. Neutral and grey; never an alert. Hidden when there is nothing.
 */
export function OutsidePanel({ parts, ctx, problem, dockerDown }: { parts: OutsideParts; ctx: TreeCtx; problem?: 'cant_list' | null; dockerDown?: boolean }) {
  const [open, setOpen] = useState(true)
  const [heavyOpen, setHeavyOpen] = useState(false)
  const [dockerOpen, setDockerOpen] = useState(false)
  const empty = parts.ports.length + parts.heavy.length + parts.containers.length === 0
  if (empty && !problem && !dockerDown) return null
  const total = [parts.cpu != null ? `${Math.round(parts.cpu)}%` : null, parts.rss != null ? formatBytes(parts.rss) : null].filter(Boolean).join(' · ')
  const heaviest = parts.heavy[0]
  const containers = parts.containers.flatMap((g) => g.rows)
  const grouped = parts.containers.some((g) => g.project != null)
  return (
    <section className={`cp-wk-panel cp-os-panel ${ctx.narrow ? 'is-narrow' : ''}`} aria-label={OUTSIDE_WORD} data-cols={ctx.columns}>
      <div className="cp-wk-ph">
        <button type="button" className="cp-wk-ph-t" data-row="" data-key="outside" tabIndex={-1} aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
          <span className="cp-os-g" aria-hidden="true">
            <CircleDashed size={16} />
          </span>
          <span className="cp-wk-pname">{OUTSIDE_WORD}</span>
        </button>
        {!ctx.narrow && <span className="cp-ui-faint cp-wk-sum">{OUTSIDE_SUB}</span>}
        <span className="cp-ui-sp" />
        {!ctx.narrow && total && <span className="cp-ui-mono cp-ui-faint cp-wk-tot">{total}</span>}
      </div>
      {open && (
        <div role="grid" aria-label={OUTSIDE_WORD} className="cp-wk-grid is-flat">
          {problem === 'cant_list' && (
            <div className="cp-os-note">
              <StatusPanel variant="warn" headline="iii can't list this machine's processes" detail="So programs it didn't start don't show here. Everything iii started still does." />
            </div>
          )}
          {parts.ports.map((a) => (
            <WorkRow key={a.id} a={a} parent={null} ctx={ctx} />
          ))}
          {parts.heavy.length > 0 && (
            <>
              <FoldLine
                icon={<Cpu size={16} />}
                label="Heavy processes outside iii"
                count={parts.heavy.length}
                summary={heaviest ? `${outsideTitle(heaviest).title}${heaviest.cpu_percent != null ? ` ${Math.round(heaviest.cpu_percent)}% CPU` : ''}${heaviest.rss_bytes != null ? ` · ${formatBytes(heaviest.rss_bytes)}` : ''}` : null}
                open={heavyOpen}
                onToggle={() => setHeavyOpen(!heavyOpen)}
              />
              {heavyOpen && parts.heavy.map((a) => <WorkRow key={a.id} a={a} parent={null} ctx={ctx} depth={1} guides={['blank']} last={false} />)}
            </>
          )}
          {(containers.length > 0 || dockerDown) && (
            <div className={dockerDown ? 'cp-os-down' : undefined}>
              <FoldLine
                icon={<Container size={16} />}
                label="Docker containers"
                count={containers.length}
                summary={dockerDown ? "Docker isn't answering, so containers can't be listed" : 'not started by iii compose'}
                open={dockerOpen && !dockerDown}
                onToggle={() => !dockerDown && setDockerOpen(!dockerOpen)}
              />
              {dockerOpen &&
                !dockerDown &&
                parts.containers.map((g) => (
                  <div key={g.project ?? 'none'}>
                    {grouped && <p className="cp-os-proj cp-ui-meta">{g.project ?? 'Not from Docker compose'}</p>}
                    {g.rows.map((a) => (
                      <WorkRow key={a.id} a={a} parent={null} ctx={ctx} />
                    ))}
                  </div>
                ))}
            </div>
          )}
        </div>
      )}
    </section>
  )
}

export { outsideParts }
