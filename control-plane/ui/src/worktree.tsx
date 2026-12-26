import {
  Badge,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  StatusDot,
  StatusPanel,
} from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { Ban, Bot, Calendar, CheckCircle2, ChevronDown, ChevronRight, CircleDashed, CircleStop, Clock, Cloud, Container, Cpu, Ellipsis, ExternalLink, Eye, Folder, Hash, Link, ListOrdered, Mail, MessageCircle, MessageSquare, Pause, Play, RotateCcw, Send, Server, Square, SquareTerminal, Terminal, Ticket, Unplug, User, X } from '@iii-workers/icons'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { respond } from './api'
import { Button, DropdownMenuItem, IconButton } from './held'
import { outsideParts, outsideTitle, type OutsideParts, outsideWhere, OUTSIDE_SUB, OUTSIDE_WORD } from './model-outside'
import { projectLetter, ticketHasNoAgent } from './company'
import { CoreRuler } from './coreruler'
import { coresOf, coresText, coresWord } from './cores'
import type { Mark } from './confirm'
import { failedStep } from './first'
import { KIND_ICON } from './kinds'
import {
  actsOnMachine,
  COLUMN,
  type ColumnId,
  columnsFor,
  columnsTemplate,
  type DotTone,
  flatColumns,
  type FlatItem,
  flattenRows,
  FIRST_CHILDREN,
  type Flags,
  type MenuId,
  menuItems,
  minutesWord,
  offersAssign,
  isWorker,
  pathText,
  type ProjectGroup,
  quickActions,
  type QuickId,
  type SortKey,
  type RowKind,
  rowKindOf,
  rowKindWord,
  rowTitle,
  startedByCell,
  statusOf,
  type StartedBy,
  startsOpen,
} from './model-work'
import { fromCloud } from './model'
import { isOutside } from './model-outside'
import type { NeedsHandlers } from './needsyou'
import type { TreeNode } from './model'
import type { ActivitySummary, AttentionItem, PreviewRequest } from './types'
import { Age } from './ui'

/** What the tree asks of the page. */
export interface WorkHandlers extends NeedsHandlers {
  onNewWork: () => void
  onAssign: (ticket: ActivitySummary) => void
  onAsk: (activity: ActivitySummary) => void
  onMessage: (activity: ActivitySummary) => void
  onOpen: (activityId: string) => void
  onOpenTicket: (ticket: ActivitySummary) => void
  onOpenPort?: (port: number) => void
  /** `open` on an agent outside tmux that can be opened. */
  onOpenTerminal?: (activity: ActivitySummary) => void
  /** Adopt an observed activity; without it the preview of `adopt` opens. */
  onAdopt?: (activity: ActivitySummary) => void
}

/** The class of a row in the preview: tinted, tagged, or left alone. */

export interface TreeCtx {
  byId: ReadonlyMap<string, ActivitySummary>
  all: readonly ActivitySummary[]
  /** What finished too. */
  known: readonly ActivitySummary[]
  flags: Flags
  orphanItems: ReadonlyMap<string, AttentionItem>
  /** The others at work in the folder of a work, by its id. */
  together: ReadonlyMap<string, readonly string[]>
  now: number
  cpuCount: number | null
  selectedId: string | null
  /** The tree beside a panel, or in a middling width: Name, Status, CPU and ⋯. */
  tight: boolean
  narrow: boolean
  /** What an open question would touch; the rest fades. */
  marks?: ReadonlyMap<string, Mark> | null
  /** The question in the place of one row. */
  line?: { id: string; node: ReactNode } | null
  handlers: WorkHandlers
  onSelect: (id: string | null) => void
  projectName: (id: string | null) => string | null
  /** The machine's own count of a project's running work (`null` is what has no project): one number everywhere. */
  running: (projectId: string | null) => number | null
  /** The same, of what waits for the person there: the number on its chip. */
  needs: (projectId: string | null) => number | null
  /** What iii cloud runs of a project, under its name; null without the `iii-cloud` worker. */
  cloud: (projectId: string | null) => ReactNode
  /** Opens the correction of what a project is linked to in iii cloud; null where there is nothing to correct. */
  onLinks: (projectId: string | null) => (() => void) | null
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

/** CPU of a row, a fold or a project: a column per core and the number of cores. */
export function CpuValue({ percent, cpuCount, warn, size }: { percent: number | null; cpuCount: number | null; warn?: boolean; size?: 'sm' | 'lg' }) {
  const cores = coresOf(percent)
  if (cores == null) return null
  return (
    <span className="cp-wk-res">
      <CoreRuler cores={cores} cpuCount={cpuCount} warn={warn} size={size} />
      <span className="cp-ui-mono" aria-label={`CPU ${coresText(cores)}`}>
        {coresWord(cores)}
      </span>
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

const MARK_ICON = { stop: CircleStop, keep: Link, left: Ban, aff: Unplug } as const

function rowStatus(a: ActivitySummary, rk: RowKind, ctx: TreeCtx) {
  return statusOf(a, rk, {
    orphan: ctx.flags.orphans.has(a.id),
    heavy: ctx.flags.heavy.get(a.id) ?? null,
    waitsOn: ctx.flags.waits.get(a.id) ?? null,
    terminalWaits: ctx.flags.terminalWaits.has(a.id),
    noAgent: rk === 'ticket' && ticketHasNoAgent(a, ctx.all),
    step: a.observed_state === 'failed' ? failedStep(a, ctx.known) : null,
    now: ctx.now,
  })
}

function StatusCell({ a, rk, ctx }: { a: ActivitySummary; rk: RowKind; ctx: TreeCtx }) {
  const mark = ctx.marks?.get(a.id)
  if (mark && mark.effect !== 'look' && mark.effect !== 'check') {
    const Icon = MARK_ICON[mark.effect]
    return (
      <span className={`cp-wk-tag is-${mark.effect}`}>
        <Icon size={16} />
        {mark.text}
      </span>
    )
  }
  const status = rowStatus(a, rk, ctx)
  if (mark?.text)
    return (
      <span className="cp-wk-status">
        <StatusDot tone={status.dot as DotTone} />
        <span className="cp-ui-faint">{mark.text}</span>
      </span>
    )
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

/** Where a row of the flat list runs. What an open question would do to it comes first. */
function WhereCell({ a, where, mark, rk, ctx }: { a: ActivitySummary; where: string | null; mark: Mark | undefined; rk: RowKind; ctx: TreeCtx }) {
  if (mark) return <StatusCell a={a} rk={rk} ctx={ctx} />
  const Icon = isOutside(a) ? CircleDashed : isWorker(a) ? Server : Folder
  return (
    <span className="cp-wk-where" title={where ?? undefined}>
      <Icon size={16} aria-hidden="true" />
      <span className="cp-ui-trunc">{where ?? 'No project'}</span>
    </span>
  )
}

function StartedCell({ by }: { by: StartedBy | null }) {
  if (!by) return null
  const Icon = by.glyph === 'ticket-key' ? null : START_ICON[by.glyph]
  return (
    <span className={`cp-wk-by ${by.ended ? 'is-ended' : ''}`}>
      {Icon && <Icon size={16} />}
      <span className={`cp-ui-trunc ${by.glyph === 'ticket-key' ? 'cp-ui-mono' : ''}`}>{by.word}</span>
    </span>
  )
}

function previewFor(a: ActivitySummary, action: string): PreviewRequest {
  return { action, target: { activity_id: a.id }, title: a.name, from: 'row' }
}

function runQuick(id: QuickId, a: ActivitySummary, ctx: TreeCtx) {
  const h = ctx.handlers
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

function runMenu(id: MenuId, a: ActivitySummary, ctx: TreeCtx) {
  const h = ctx.handlers
  switch (id) {
    case 'open_terminal':
      return h.onOpenTerminal?.(a)
    case 'details':
    case 'uses':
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
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton label={`More actions for ${rowTitle(a, rk).name}`} size={ctx.narrow ? 'lg' : 'sm'} variant="ghost">
          <Ellipsis size={16} />
        </IconButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {items.map((m, i) => (
          <span key={`${m.id}-${i}`}>
            {m.separatorBefore && <DropdownMenuSeparator />}
            <DropdownMenuItem acts={actsOnMachine(m.id)} disabled={m.disabled} onSelect={() => !m.note && runMenu(m.id, a, ctx)}>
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

/** The port a row holds, or the one it calls: a word after its name. */
function PortWord({ a }: { a: ActivitySummary }) {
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
  return null
}

export interface RowProps {
  a: ActivitySummary
  parent: ActivitySummary | null
  ctx: TreeCtx
  columns: readonly ColumnId[]
  depth?: number
  guides?: ('line' | 'blank')[]
  last?: boolean
  leaf?: boolean
  open?: boolean
  onToggle?: () => void
  /** "+n" chip when collapsed. */
  collapsed?: { count: number; waits: boolean } | null
  /** In the flat list: where it runs, in place of its status and who started it. */
  where?: string | null
  dim?: boolean
  /** Same-kind siblings grouped into this one row: "Step name × n". */
  times?: { nodes: ActivitySummary[]; running: number; waiting: number }
}

export function WorkRow({ a, parent, ctx, columns, depth = 0, guides = [], last = true, leaf = true, open, onToggle, collapsed, where, dim, times }: RowProps) {
  const rk = rowKindOf(a, parent)
  const Icon = KIND_ICON[rk]
  const orphan = ctx.flags.orphans.has(a.id)
  // A tree counts as a whole: the row says the number the strip says.
  const heavy = times ? undefined : ctx.flags.heavy.get(a.id)
  const flat = where !== undefined
  const by = startedByCell(a, parent, rk)
  const quick = quickActions(a, rk, { noAgent: rk === 'ticket' && ticketHasNoAgent(a, ctx.all), orphan }).slice(0, 2)
  const selected = ctx.selectedId === a.id
  const mark = ctx.marks?.get(a.id)
  const faded = ctx.marks != null && !mark
  const title = rowTitle(a, rk)
  const nameEl = times ? (
    <span className="cp-wk-nm">
      {title.name} <span className="cp-ui-faint">× {times.nodes.length}</span>
    </span>
  ) : (
    <>
      <span className={`cp-wk-nm ${title.mono ? 'cp-ui-mono' : ''}`}>{title.name}</span>
      {title.sub && <span className="cp-wk-cmd cp-ui-mono">{title.sub}</span>}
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
    mark ? `is-mark-${mark.effect}` : '',
    faded ? 'is-faded' : '',
    dim ? 'is-dim' : '',
    flat && heavy && !mark ? 'is-hot' : '',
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
      <span className="cp-wk-glyph" role="img" aria-label={rowKindWord(rk)} title={rowKindWord(rk)}>
        <Icon size={16} />
      </span>
      <button type="button" className="cp-wk-open" data-open="" onClick={() => (times && onToggle ? onToggle() : ctx.onSelect(selected ? null : a.id))} onDoubleClick={() => ctx.handlers.onOpen(a.id)}>
        {nameEl}
      </button>
      {!times && !ctx.narrow && <PortWord a={a} />}
      {chip}
    </span>
  )
  const stopNow = flat && heavy && (ctx.narrow || !ctx.tight) && heavy.capabilities.includes('stop') && (
    <Button acts size={ctx.narrow ? 'lg' : 'sm'} variant="destructive" onClick={() => ctx.handlers.onPreview(previewFor(a, 'stop'))}>
      Stop
    </Button>
  )
  const actions = (
    <span className={`cp-wk-acts ${stopNow ? 'is-shown' : ''}`}>
      {stopNow}
      {!stopNow && !ctx.narrow && !ctx.tight &&
        quick.map((q) => {
          const QI = QUICK_ICON[q.id]
          return (
            <IconButton acts={actsOnMachine(q.id)} key={q.id} label={q.label} size="sm" variant="ghost" onClick={() => runQuick(q.id, a, ctx)}>
              <QI size={16} />
            </IconButton>
          )
        })}
      {!(stopNow && ctx.narrow) && <RowMenu a={a} rk={rk} ctx={ctx} />}
    </span>
  )
  const sum = (pick: (x: ActivitySummary) => number | null) => {
    const vals = (times?.nodes ?? [a]).map(pick).filter((v): v is number => v != null)
    return vals.length ? vals.reduce((n, v) => n + v, 0) : null
  }
  const cpuEl = <CpuValue percent={heavy?.cpu_percent ?? sum((x) => x.cpu_percent)} cpuCount={ctx.cpuCount} warn={heavy?.why === 'cpu'} size={flat && !ctx.narrow && !ctx.tight ? 'lg' : 'sm'} />
  const memSum = heavy?.rss_bytes ?? sum((x) => x.rss_bytes)
  const said = a.line && !mark && (
    <div className="cp-wk-said" role="gridcell" title={a.line}>
      {a.line}
    </div>
  )
  const others = times || mark ? undefined : ctx.together.get(a.id)
  const beside = others?.length ? (
    <div className="cp-wk-said" role="gridcell">
      Works in the same folder as {ctx.byId.get(others[0])?.name ?? 'another agent'}
      {others.length > 1 && ` and ${others.length - 1} more`}
      {' · '}
      <button type="button" className="cp-wk-link" onClick={() => ctx.handlers.onOpen(others[0])}>
        Open
      </button>
    </div>
  ) : null
  if (ctx.line?.id === a.id && !times)
    return (
      <div role="row" data-row="" data-key={`row:${a.id}`} tabIndex={-1} className="cp-wk-line">
        <div role="gridcell">{ctx.line.node}</div>
      </div>
    )
  if (ctx.narrow) {
    const own = rowStatus(a, rk, ctx)
    // In the flat list the heavy one says how much, in place of what it is doing.
    const status = flat && heavy ? { ...own, dot: 'warn', pulse: false, word: heavy.why === 'memory' ? formatBytes(heavy.rss_bytes) : coresText(heavy.cpu_percent / 100) } : own
    const marked = mark?.text ?? null
    return (
      <div role="row" data-row="" data-key={`row:${a.id}`} tabIndex={-1} aria-level={depth + 1} aria-expanded={leaf ? undefined : open} className={cls}>
        <div className="cp-wk-l1" role="gridcell">
          {main}
          {cpuEl}
          {actions}
        </div>
        <div className="cp-wk-l2" role="gridcell">
          <StatusDot tone={mark?.effect === 'stop' ? 'alert' : mark?.effect === 'aff' ? 'warn' : (status.dot as DotTone)} pulse={!mark && status.pulse} />
          <span className="cp-wk-word">{marked ?? status.word}</span>
          {!marked && !flat && <StatusDetail status={status} rk={rk} a={a} onAssign={ctx.handlers.onAssign} />}
          {!marked && flat && where && <span className="cp-ui-faint">· {where}</span>}
          {!marked && !flat && by && <span className={`cp-ui-faint ${by.ended ? 'cp-wk-struck' : ''}`}>· {by.narrow}</span>}
          {!flat && (a.ports?.[0] != null || a.uses_ports?.[0] != null) && (
            <span className="cp-ui-faint">
              · <PortWord a={a} />
            </span>
          )}
        </div>
        {said}
        {beside}
      </div>
    )
  }
  return (
    <div role="row" data-row="" data-key={`row:${a.id}`} tabIndex={-1} aria-level={depth + 1} aria-expanded={leaf ? undefined : open} className={cls}>
      {columns.map((c) => (
        <div key={c} role="gridcell" className={`cp-wk-c-${c} ${c === 'mem' || c === 'age' ? 'cp-ui-mono' : ''}`}>
          {c === 'name' ? (
            main
          ) : c === 'status' ? (
            times ? (
              <span className="cp-wk-status">
                <StatusDot tone={times.waiting > 0 ? 'warn' : 'accent'} />
                <span className="cp-wk-word">{times.running} running</span>
                {times.waiting > 0 && <span className="cp-ui-faint">· {times.waiting} waiting</span>}
              </span>
            ) : (
              <StatusCell a={a} rk={rk} ctx={ctx} />
            )
          ) : c === 'where' ? (
            <WhereCell a={a} where={where ?? null} mark={mark} ctx={ctx} rk={rk} />
          ) : c === 'by' ? (
            <StartedCell by={by} />
          ) : c === 'cpu' ? (
            cpuEl
          ) : c === 'mem' ? (
            memSum != null && formatBytes(memSum)
          ) : c === 'age' ? (
            <Age at={a.started_at} />
          ) : (
            actions
          )}
        </div>
      ))}
      {said}
      {beside}
    </div>
  )
}

function ColumnHeader({ columns, tight }: { columns: readonly ColumnId[]; tight: boolean }) {
  const flat = columns.includes('where')
  return (
    <div className="cp-wk-colh" role="row">
      {columns.map((c) => (
        <span key={c} role="columnheader">
          {flat && c === 'cpu' && !tight ? 'CPU, a column per core' : COLUMN[c].label}
        </span>
      ))}
    </div>
  )
}

/** The rows of a panel and the grid they share. */
function Grid({ columns, tight, narrow, label, role = 'grid', carets, children }: { columns: readonly ColumnId[]; tight: boolean; narrow: boolean; label: string; role?: 'grid' | 'treegrid'; /** Some row opens: every row keeps room for the arrow. */ carets?: boolean; children: React.ReactNode }) {
  return (
    <div role={role} aria-label={label} className={`cp-wk-grid ${carets ? '' : 'is-flat'}`} style={{ ['--wk-cols' as string]: columnsTemplate(columns, tight) }}>
      {!narrow && <ColumnHeader columns={columns} tight={tight} />}
      {children}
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

function toggled(set: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(set)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  return next
}

/** How much of a project waits for the person, beside its name: folded, or with the deployment's fix in its line, it says so too. */
function Needs({ n }: { n: number }) {
  return n > 0 ? (
    <span className="cp-wk-needs-n" title={`${n} ${n === 1 ? 'needs' : 'need'} you`}>
      {n}
      <span className="cp-ui-vh"> {n === 1 ? 'needs' : 'need'} you</span>
    </span>
  ) : null
}

/** The chosen project where its panel isn't: nothing of it runs, or the rows are sorted. Its name and its line. */
export function ProjectHead({ id, title, ctx }: { id: string; title: string; ctx: TreeCtx }) {
  const onLinks = ctx.onLinks(id)
  return (
    <section className="cp-wk-panel" aria-label={title}>
      <div className="cp-wk-ph is-still">
        <span className="cp-wk-mark" aria-hidden="true">
          {projectLetter(title)}
        </span>
        <span className="cp-wk-pname">{title}</span>
        <Needs n={ctx.needs(id) ?? 0} />
        <span className="cp-ui-sp" />
        {onLinks && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <IconButton label={`More actions for ${title}`} size={ctx.narrow ? 'lg' : 'sm'} variant="ghost">
                <Ellipsis size={16} />
              </IconButton>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onSelect={onLinks}>Projects in iii cloud…</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </div>
      {ctx.cloud(id)}
    </section>
  )
}

/** One Panel per project: header, treegrid, then the fold of what ended. */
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
  const roots = useMemo(() => (visibleIds ? pruneTree(group.roots, visibleIds) : group.roots), [group.roots, visibleIds])
  const items = useMemo(() => flattenRows(roots, closed, shownAll, openGroups, FIRST_CHILDREN, ctx.flags.orphans), [roots, closed, shownAll, openGroups, ctx.flags.orphans])
  const isOpen = open || forceOpen
  const h = ctx.handlers
  const running = ctx.running(group.projectId) ?? group.running
  const onLinks = ctx.onLinks(group.projectId)
  // With a filter on, the fold of what ended keeps only the rows that match.
  const finished = useMemo(() => (visibleIds ? group.finished.filter((a) => visibleIds.has(a.id)) : group.finished), [group.finished, visibleIds])
  const lastEnded = finished[0]?.finished_at
  const finishedSummary = lastEnded ? `the last one ended ${minutesWord(lastEnded, ctx.now)} ago` : null
  const columns = columnsFor(
    [...items.flatMap((it) => (it.type === 'row' ? [it.node.activity] : it.type === 'group' ? it.entry.nodes.map((n) => n.activity) : [])), ...(finishedOpen ? finished : [])],
    ctx.tight,
  )
  return (
    <section className={`cp-wk-panel ${ctx.narrow ? 'is-narrow' : ''}`} aria-label={group.title}>
      <div className="cp-wk-ph">
        <button type="button" className="cp-wk-ph-t" data-row="" data-key={`project:${group.id}`} tabIndex={-1} aria-expanded={isOpen} onClick={() => setOpen(!open)}>
          {isOpen ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
          {group.projectId && (
            <span className="cp-wk-mark" aria-hidden="true">
              {projectLetter(group.title)}
            </span>
          )}
          <span className="cp-wk-pname">{group.title}</span>
        </button>
        <Needs n={ctx.needs(group.projectId) ?? group.needYou} />
        {running > 0 && <span className="cp-ui-faint cp-wk-prun">{running} running</span>}
        <span className="cp-ui-sp" />
        <span className="cp-wk-tot">
          <CpuValue percent={group.totals.hasCpu ? group.totals.cpu : null} cpuCount={ctx.cpuCount} />
        </span>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <IconButton label={`More actions for ${group.title}`} size={ctx.narrow ? 'lg' : 'sm'} variant="ghost">
              <Ellipsis size={16} />
            </IconButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            {group.projectId && (
              <>
                <DropdownMenuItem acts onSelect={() => h.onPreview({ action: 'pause', target: { project_id: group.projectId ?? '' }, title: group.title })}>Pause project…</DropdownMenuItem>
                <DropdownMenuItem acts onSelect={() => h.onPreview({ action: 'stop', target: { project_id: group.projectId ?? '' }, title: group.title })}>Stop project…</DropdownMenuItem>
                <DropdownMenuSeparator />
              </>
            )}
            {onLinks && <DropdownMenuItem onSelect={onLinks}>Projects in iii cloud…</DropdownMenuItem>}
            <DropdownMenuItem onSelect={() => setOpen(!isOpen)}>{isOpen ? 'Collapse' : 'Expand'}</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      {ctx.cloud(group.projectId)}
      {isOpen && (
        <Grid role="treegrid" label={group.title} columns={columns} tight={ctx.tight} narrow={ctx.narrow} carets={items.some((it) => it.type === 'row' && !it.leaf)}>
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
                  columns={columns}
                  depth={it.depth}
                  guides={it.guides}
                  last={it.last}
                  leaf
                  times={{ nodes: e.nodes.map((n) => n.activity), running: e.running, waiting: e.waiting }}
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
                columns={columns}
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
          {finished.length > 0 && (
            <>
              <FoldLine icon={<CheckCircle2 size={16} />} label="Ended" count={finished.length} summary={finishedSummary} open={finishedOpen} onToggle={() => setFinishedOpen(!finishedOpen)} tick />
              {finishedOpen && finished.map((a) => <WorkRow key={a.id} a={a} parent={null} ctx={ctx} columns={columns} dim />)}
            </>
          )}
        </Grid>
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

/** The flat list: everything there is, in one order, with where each thing runs. */
export function FlatPanel({ rows, title, sort, cores, perCore, ctx }: { rows: ActivitySummary[]; title: string; sort: SortKey; /** Cores in use on the whole machine. */ cores: number | null; perCore: readonly number[] | null; ctx: TreeCtx }) {
  const columns = flatColumns(rows, ctx.tight)
  const Icon = sort === 'cpu' ? Cpu : ListOrdered
  const hot = [...ctx.flags.heavy.values()].some((h) => h.why === 'cpu')
  // Asked for in the strip or in the bar, both above it: what was asked for comes into sight.
  const box = useRef<HTMLElement | null>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new order is a new question
  useEffect(() => {
    box.current?.scrollIntoView({ block: 'nearest' })
  }, [sort])
  return (
    <section ref={box} className={`cp-wk-panel cp-wk-flat ${ctx.narrow ? 'is-narrow' : ''}`} aria-label={title}>
      <div className="cp-wk-ph is-plain">
        <Icon size={16} aria-hidden="true" />
        <span className="cp-wk-pname">{title}</span>
        {sort === 'cpu' && cores != null && ctx.cpuCount && (
          <span className="cp-ui-sp cp-wk-res">
            <CoreRuler cores={cores} cpuCount={ctx.cpuCount} perCore={perCore} size={ctx.narrow ? 'sm' : 'lg'} warn={hot ? 'hot' : false} />
            <span className="cp-ui-mono cp-ui-faint">{ctx.narrow ? cores.toFixed(1) : `${cores.toFixed(1)} of ${ctx.cpuCount} cores`}</span>
          </span>
        )}
      </div>
      {rows.length === 0 ? (
        <p className="cp-ui-meta cp-wk-nothing">Nothing here has a reading yet. The next one comes in a few seconds.</p>
      ) : (
        <Grid label={title} columns={columns} tight={ctx.tight} narrow={ctx.narrow}>
          {rows.map((a) => (
            <WorkRow key={a.id} a={a} parent={a.parent_id ? (ctx.byId.get(a.parent_id) ?? null) : null} ctx={ctx} columns={columns} where={whereText(a, ctx)} />
          ))}
        </Grid>
      )}
    </section>
  )
}

const whereText = (a: ActivitySummary, ctx: TreeCtx): string | null =>
  isOutside(a) && !a.project_id ? outsideWhere(a) : isWorker(a) ? 'Worker' : pathText(a, ctx.byId, ctx.projectName(a.project_id)) || null

/** Workers: one Panel at the end, collapsed by default. */
export function WorkersPanel({ rows, ctx }: { rows: ActivitySummary[]; ctx: TreeCtx }) {
  const [open, setOpen] = useState(false)
  if (rows.length === 0) return null
  const up = rows.filter((a) => a.observed_state !== 'unknown' && a.observed_state !== 'failed' && a.observed_state !== 'stopped').length
  const columns = columnsFor(rows, ctx.tight)
  const cpu = rows.some((a) => a.cpu_percent != null) ? rows.reduce((n, a) => n + (a.cpu_percent ?? 0), 0) : null
  return (
    <section className={`cp-wk-panel ${ctx.narrow ? 'is-narrow' : ''}`} aria-label="Workers">
      <div className="cp-wk-ph">
        <button type="button" className="cp-wk-ph-t" data-row="" data-key="workers" tabIndex={-1} aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
          <span className="cp-wk-pname">Workers</span>
        </button>
        <span className="cp-ui-faint cp-wk-prun">
          {up === rows.length ? `${up} connected` : `${up} of ${rows.length} connected`}
        </span>
        <span className="cp-ui-sp" />
        <span className="cp-wk-tot">
          <CpuValue percent={cpu} cpuCount={ctx.cpuCount} />
        </span>
      </div>
      {open && (
        <Grid label="Workers" columns={columns} tight={ctx.tight} narrow={ctx.narrow}>
          {rows.map((a) => (
            <WorkRow key={a.id} a={a} parent={null} ctx={ctx} columns={columns} />
          ))}
        </Grid>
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
  const heaviest = parts.heavy[0]
  const containers = parts.containers.flatMap((g) => g.rows)
  const grouped = parts.containers.some((g) => g.project != null)
  const columns = columnsFor([...parts.ports, ...(heavyOpen ? parts.heavy : []), ...(dockerOpen ? containers : [])], ctx.tight)
  return (
    <section className={`cp-wk-panel cp-os-panel ${ctx.narrow ? 'is-narrow' : ''}`} aria-label={OUTSIDE_WORD}>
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
        <span className="cp-wk-tot">
          <CpuValue percent={parts.cpu} cpuCount={ctx.cpuCount} />
        </span>
      </div>
      {open && (
        <Grid label={OUTSIDE_WORD} columns={columns} tight={ctx.tight} narrow={ctx.narrow || parts.ports.length === 0}>
          {problem === 'cant_list' && (
            <div className="cp-os-note">
              <StatusPanel variant="warn" headline="iii can't list this machine's processes" detail="So programs it didn't start don't show here. Everything iii started still does." />
            </div>
          )}
          {parts.ports.map((a) => (
            <WorkRow key={a.id} a={a} parent={null} ctx={ctx} columns={columns} />
          ))}
          {parts.heavy.length > 0 && (
            <>
              <FoldLine
                icon={<Cpu size={16} />}
                label="Heavy processes outside iii"
                count={parts.heavy.length}
                summary={heaviest ? `${outsideTitle(heaviest).title}${heaviest.cpu_percent != null ? ` ${coresText(coresOf(heaviest.cpu_percent) ?? 0)}` : ''}${heaviest.rss_bytes != null ? ` · ${formatBytes(heaviest.rss_bytes)}` : ''}` : null}
                open={heavyOpen}
                onToggle={() => setHeavyOpen(!heavyOpen)}
              />
              {heavyOpen && parts.heavy.map((a) => <WorkRow key={a.id} a={a} parent={null} ctx={ctx} columns={columns} depth={1} guides={['blank']} last={false} />)}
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
                      <WorkRow key={a.id} a={a} parent={null} ctx={ctx} columns={columns} />
                    ))}
                  </div>
                ))}
            </div>
          )}
        </Grid>
      )}
    </section>
  )
}

export { outsideParts }
