/**
 * The drawings of Resources, History and Policies: inline SVG and a little
 * HTML, coloured from the console's tokens (through the stylesheet), sized by
 * the geometry in `charts.ts`.
 */

import { formatBytes } from '@iii-dev/console-ui/format'
import { Bot, Check, Cloud, Minus, RotateCw, User, X, Zap } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { type Cell, fillOf, gaugePath, type Marker, nestedTreemap, type PortNode, portGroups, TREE_H, TREE_HEADER, tickLine, trackPath, type TreeInput, TREE_W } from './charts'
import type { Fill } from './charts'
import { coresText } from './cores'
import { glyphIcon, TILE_GLYPH } from './glyphs'
import { glyphOf, type GlyphName } from './model'
import type { ActivitySummary, Lease } from './types'

// --- arc gauges -----------------------------------------------------------------

const C = 60
const R = 44

/** A gauge whose full arc is the limit (or 100% when the figure has no limit). `fill` overrides the colour. */
export function ArcGauge({ value, limit, text, label, sub, fill, mark = true }: { value: number | null; limit: number; text: string; label: string; sub?: string; fill?: Fill; mark?: boolean }) {
  const fraction = value == null || limit <= 0 ? 0 : value / limit
  const tone = fill ?? fillOf(fraction)
  return (
    <div className="cp-ui-g" role="img" aria-label={`${label}: ${text}${sub ? `, ${sub}` : ''}`}>
      {/* lint-allow no-inline-svg: a drawn gauge, not an icon */}
      <svg viewBox="0 0 120 100" width="100%" aria-hidden="true">
        <path className="cp-ui-g-track" d={trackPath(C, C, R)} />
        <path className={`cp-ui-g-arc is-${tone}`} d={gaugePath(C, C, R, fraction)} />
        {mark && limit > 0 && <line className="cp-ui-g-tick" {...tickLine(C, C, R, 1)} />}
        <text className="cp-ui-g-v" x={C} y={C + 4} textAnchor="middle">
          {text}
        </text>
      </svg>
      <span className="cp-ui-g-k">{label}</span>
      {sub && <span className="cp-ui-g-s">{sub}</span>}
    </div>
  )
}

/** Two rings: the inner is all machines against the limit across them, the outer is this one; the tick is where the shared limit cuts in. */
export function NestedGauge({ here, all, fleetLimit, ownLimit, text, label, sub }: { here: number; all: number; fleetLimit: number; ownLimit: number | null; text: string; label: string; sub: string }) {
  const outerMax = ownLimit ?? fleetLimit
  const outer = outerMax > 0 ? here / outerMax : 0
  const inner = fleetLimit > 0 ? all / fleetLimit : 0
  // This machine can use what the others leave of the shared limit.
  const cut = outerMax > 0 ? Math.max(0, (fleetLimit - (all - here)) / outerMax) : 0
  return (
    <div className="cp-ui-g" role="img" aria-label={`${label}: ${text}, ${sub}`}>
      {/* lint-allow no-inline-svg: a drawn gauge, not an icon */}
      <svg viewBox="0 0 120 100" width="100%" aria-hidden="true">
        <path className="cp-ui-g-track" d={trackPath(C, C, R)} />
        <path className="cp-ui-g-track" d={trackPath(C, C, R - 10)} />
        <path className={`cp-ui-g-arc is-${fillOf(outer)}`} d={gaugePath(C, C, R, outer)} />
        <path className={`cp-ui-g-arc is-inner is-${fillOf(inner)}`} d={gaugePath(C, C, R - 10, inner)} />
        {cut <= 1 && <line className="cp-ui-g-tick is-cut" {...tickLine(C, C, R, cut, 5)} />}
        <text className="cp-ui-g-v" x={C} y={C + 4} textAnchor="middle">
          {text}
        </text>
      </svg>
      <span className="cp-ui-g-k">{label}</span>
      <span className="cp-ui-g-s">{sub}</span>
    </div>
  )
}

/** A line with a soft area under it, scaled to `max` (or to the series' own top). */
export function Trend({ values, label, max, height = 28 }: { values: number[]; label: string; max?: number; height?: number }) {
  const width = 120
  if (values.length < 2) return <span className="cp-ui-trend is-empty" role="img" aria-label={`${label}: no readings yet`} style={{ height }} />
  const top = Math.max(max ?? 0, ...values, 1e-9)
  const step = width / (values.length - 1)
  const pts = values.map((v, i) => `${(i * step).toFixed(1)},${(height - 2 - (v / top) * (height - 4)).toFixed(1)}`)
  return (
    <span className="cp-ui-trend" role="img" aria-label={label} style={{ height }}>
      {/* lint-allow no-inline-svg: a drawn chart, not an icon */}
      <svg viewBox={`0 0 ${width} ${height}`} width="100%" height={height} preserveAspectRatio="none" aria-hidden="true">
        <polygon points={`0,${height} ${pts.join(' ')} ${width},${height}`} />
        <polyline points={pts.join(' ')} vectorEffect="non-scaling-stroke" />
      </svg>
    </span>
  )
}

// --- treemap --------------------------------------------------------------------


const pct = (n: number, whole: number) => `${((n / whole) * 100).toFixed(3)}%`

/** Machine → project → activity. Area is the share of what is measured; a cell opens its owner. */
export function Treemap({
  input,
  owners,
  names,
  series,
  measure,
  onOpen,
  describe,
}: {
  input: TreeInput[]
  owners: Map<string, ActivitySummary>
  names: (key: string) => string
  series: (key: string) => ReactNode
  measure: 'cpu' | 'memory'
  onOpen: (id: string) => void
  describe: (a: ActivitySummary) => string
}) {
  const tree = nestedTreemap(input)
  const total = input.reduce((s, p) => s + p.value, 0)
  const valueOf = new Map<string, number>(input.flatMap((p) => p.children.map((c: Cell) => [c.key, c.value] as const)))
  return (
    <div className="cp-ui-tm" role="group" aria-label={`${measure === 'cpu' ? 'CPU' : 'Memory'} by project and activity`}>
      {tree.map((p) => {
        const owner = input.find((i) => i.key === p.key)
        return (
          <div key={p.key} className="cp-ui-tm-p" style={{ left: pct(p.rect.x, TREE_W), top: pct(p.rect.y, TREE_H), width: pct(p.rect.w, TREE_W), height: pct(p.rect.h, TREE_H) }}>
            <div className="cp-ui-tm-pl" style={{ height: pct(TREE_HEADER, p.rect.h) }}>
              <b className="cp-ui-trunc">{names(p.key)}</b>
              <span className="cp-ui-trunc">{fmtShare(owner?.value ?? 0, total, measure)}</span>
              {series(p.key)}
            </div>
          </div>
        )
      })}
      {tree.flatMap((p) =>
        p.children.map((c) => {
          const a = owners.get(c.key)
          if (!a) return null
          const share = total > 0 ? (valueOf.get(c.key) ?? 0) / total : 0
          const big = c.rect.w >= 14 && c.rect.h >= 9
          const Icon = glyphIcon(glyphOf(a.kind))
          return (
            <button
              key={c.key}
              type="button"
              className="cp-ui-tm-c"
              title={describe(a)}
              aria-label={describe(a)}
              style={{ left: pct(c.rect.x, TREE_W), top: pct(c.rect.y, TREE_H), width: pct(c.rect.w, TREE_W), height: pct(c.rect.h, TREE_H), ['--share' as string]: String(Math.min(1, share * 3)) }}
              onClick={() => onOpen(a.id)}
            >
              {big && (
                <>
                  <b className="cp-ui-trunc">
                    <Icon size={TILE_GLYPH} aria-hidden="true" /> {a.name}
                  </b>
                  <span className="cp-ui-mono cp-ui-trunc">{measure === 'cpu' ? coresText((a.cpu_percent ?? 0) / 100) : formatBytes(a.rss_bytes ?? 0)}</span>
                </>
              )}
            </button>
          )
        }),
      )}
    </div>
  )
}

function fmtShare(value: number, total: number, measure: 'cpu' | 'memory'): string {
  const own = measure === 'cpu' ? coresText(value / 100) : formatBytes(value)
  return total > 0 && measure === 'memory' ? `${own} · ${Math.round((value / total) * 100)}%` : own
}

// --- ports ----------------------------------------------------------------------

/** Each owner with a line to the ports it holds. */
export function PortGraph({ ports, name, glyph, onOpen }: { ports: (PortNode & { id: string | null })[]; name: (owner: string | null) => string; glyph: (owner: string | null) => GlyphName; onOpen: (id: string) => void }) {
  const groups = portGroups(ports.map((p) => ({ port: p.port, owner: p.owner })))
  return (
    <ul className="cp-ui-pg" aria-label="Ports and who holds them">
      {groups.map((g) => {
        const Icon = glyphIcon(glyph(g.owner))
        const id = g.owner
        return (
          <li key={g.owner ?? '_none'} className="cp-ui-pg-r">
            {id ? (
              <button type="button" className="cp-ui-nchip" onClick={() => onOpen(id)}>
                <i>
                  <Icon size={TILE_GLYPH} />
                </i>
                {name(id)}
              </button>
            ) : (
              <span className="cp-ui-nchip is-none">Not tied to an activity</span>
            )}
            <span className="cp-ui-pg-l" aria-hidden="true" />
            <span className="cp-ui-pg-p">
              {g.ports.map((port) => (
                <span key={port} className="cp-ui-port cp-ui-mono">
                  :{port}
                </span>
              ))}
            </span>
          </li>
        )
      })}
    </ul>
  )
}

// --- the admission queue --------------------------------------------------------

const WAITING = new Set(['waiting', 'queued', 'pending'])

export interface QueueLane {
  cls: string
  running: Lease[]
  waiting: Lease[]
  /** How many may run at once, when a limit says. */
  limit: number | null
}

export function queueLanes(leases: Lease[], limits: Record<string, number | null | undefined>): QueueLane[] {
  const classes = new Map<string, Lease[]>()
  for (const l of leases) classes.set(l.class ?? 'Work', [...(classes.get(l.class ?? 'Work') ?? []), l])
  return [...classes.entries()].map(([cls, list]) => {
    const waiting = list.filter((l) => WAITING.has(l.state ?? '') || (l.position != null && l.position > 0)).sort((a, b) => (a.position ?? 0) - (b.position ?? 0))
    return { cls, waiting, running: list.filter((l) => !waiting.includes(l)), limit: limits[cls] ?? null }
  })
}

export function QueueTokens({ lanes }: { lanes: QueueLane[] }) {
  return (
    <div className="cp-ui-lanes">
      {lanes.map((lane) => {
        const free = lane.limit != null ? Math.max(0, lane.limit - lane.running.length) : 0
        return (
          <div key={lane.cls} className="cp-ui-lane">
            <div className="cp-ui-lane-l">
              <b>{lane.cls.charAt(0).toUpperCase() + lane.cls.slice(1).replace(/_/g, ' ')}</b>
              {lane.limit != null && <span className="cp-ui-meta">{lane.limit} at once</span>}
            </div>
            <div className="cp-ui-toks" role="list">
              {lane.running.map((l, i) => (
                <span key={String(l.lease_id ?? `r${i}`)} className="cp-ui-tk" role="listitem" aria-label="Running" />
              ))}
              {Array.from({ length: Math.min(free, 8) }, (_, i) => (
                <span key={`f${i}`} className="cp-ui-tk is-free" role="listitem" aria-label="Free" />
              ))}
              {lane.waiting.length > 0 && <span className="cp-ui-tk-div" aria-hidden="true" />}
              {lane.waiting.map((l, i) => (
                <span key={String(l.lease_id ?? `w${i}`)} className="cp-ui-tk is-wait" role="listitem" aria-label={`Waiting, number ${l.position ?? i + 1}`}>
                  <i>{l.position ?? i + 1}</i>
                </span>
              ))}
            </div>
            <span className="cp-ui-meta">{lane.waiting.length > 0 ? `${lane.waiting.length} waits to start` : free > 0 ? `${free} free` : 'Nothing waits'}</span>
          </div>
        )
      })}
    </div>
  )
}

// --- what the machine can guarantee ---------------------------------------------

export type Mark = 'yes' | 'partial' | 'no'

export function GuaranteeMarks({ rows }: { rows: { label: string; mark: Mark; hint: string }[] }) {
  return (
    <div className="cp-ui-gts">
      {rows.map((r) => (
        <div key={r.label} className="cp-ui-gt">
          <span className={`cp-ui-gi is-${r.mark}`} aria-hidden="true">
            {r.mark === 'yes' ? <Check size={16} /> : r.mark === 'no' ? <X size={16} /> : <Minus size={16} />}
          </span>
          <span className="cp-ui-gt-x">
            <b>{r.label}</b>
            <span className="cp-ui-meta">
              {r.mark === 'yes' ? 'Yes' : r.mark === 'no' ? 'No' : 'Partly'} · {r.hint}
            </span>
          </span>
        </div>
      ))}
    </div>
  )
}

// --- who asked ------------------------------------------------------------------

/** The round marker of a command shows who asked. */
export function OriginIcon({ origin, size = TILE_GLYPH }: { origin: string; size?: number }) {
  if (origin === 'agent') return <Bot size={size} aria-hidden="true" />
  if (origin === 'cloud') return <Cloud size={size} aria-hidden="true" />
  if (origin === 'policy') return <Zap size={size} aria-hidden="true" />
  if (origin === 'catchup') return <RotateCw size={size} aria-hidden="true" />
  return <User size={size} aria-hidden="true" />
}

export function markerClass(m: Marker): string {
  return `cp-ui-mk is-${m.shape} is-${m.tone}`
}
