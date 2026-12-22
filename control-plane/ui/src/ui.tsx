/**
 * Pieces the console's kit does not have, built from its tokens (see the
 * report's list): sparkline, slot cells, memory bar, numbered pin, count tile,
 * node chip and a fact list.
 */

import type { ReactNode } from 'react'
import { glyphIcon, TILE_GLYPH } from './glyphs'
import { type GlyphName, type Tone } from './model'

/** The colour of a state, as the scoped class the stylesheet maps to a token. */
export function toneClass(tone: Tone): string {
  return `cp-ui-t-${tone}`
}

export function Sparkline({ values, label, width = 64, height = 18 }: { values: number[]; label: string; width?: number; height?: number }) {
  if (values.length < 2) {
    return <span className="cp-ui-spark is-empty" role="img" aria-label={`${label}: no readings yet`} style={{ width, height }} />
  }
  const max = Math.max(100, ...values)
  const step = width / (values.length - 1)
  const points = values.map((v, i) => `${(i * step).toFixed(1)},${(height - 2 - (v / max) * (height - 4)).toFixed(1)}`)
  return (
    <span className="cp-ui-spark" style={{ width, height }} role="img" aria-label={label}>
      {/* lint-allow no-inline-svg: a drawn chart, not an icon */}
      <svg viewBox={`0 0 ${width} ${height}`} width={width} height={height} aria-hidden="true">
        <polyline points={points.join(' ')} />
      </svg>
    </span>
  )
}

export function MemBar({ fraction, warn }: { fraction: number | null; warn?: boolean }) {
  return (
    <span className={`cp-ui-mbar ${warn ? 'is-warn' : ''}`} aria-hidden="true">
      {fraction != null && <i style={{ width: `${Math.round(fraction * 100)}%` }} />}
    </span>
  )
}

/** A dot per agent: filled while it works, hollow while it waits or idles. */
export function Slots({ count, working }: { count: number; working: number }) {
  const shown = Math.min(count, 8)
  return (
    <span className="cp-ui-slots" aria-hidden="true">
      {Array.from({ length: shown }, (_, i) => (
        <i key={`slot-${i}`} className={i < working ? undefined : 'is-off'} />
      ))}
    </span>
  )
}

export function PinMark({ n, tone }: { n: number; tone: 'fail' | 'warn' | 'ink' }) {
  return (
    <span className={`cp-ui-qpin is-${tone}`} role="img" aria-label={`Pin ${n} on the map`}>
      {n}
    </span>
  )
}

/** A number under a word, with what it means in a few words, as the preview and the safe-to-stop row show. */
export function CountTile({
  tone,
  icon,
  n,
  delta,
  word,
  hint,
}: {
  tone: 'stop' | 'keep' | 'aff' | 'skip'
  icon: ReactNode
  n: number
  delta?: number
  word: string
  hint?: string
}) {
  return (
    <div className={`cp-ui-ct is-${tone}`}>
      <span className="cp-ui-ct-n">
        {icon}
        {n}
        {delta ? <em>{delta > 0 ? `+${delta}` : delta}</em> : null}
      </span>
      <span className="cp-ui-ct-k">{word}</span>
      {hint ? <span className="cp-ui-ct-w">{hint}</span> : null}
    </div>
  )
}

/** A node in a sentence: the kind's glyph in a tile and a name. */
export function NodeChip({ glyph, name, square, onClick }: { glyph: GlyphName; name: string; square?: boolean; onClick?: () => void }) {
  const Icon = glyphIcon(glyph)
  const body = (
    <>
      <i className={square ? 'is-square' : ''}>
        <Icon size={TILE_GLYPH} />
      </i>
      {name}
    </>
  )
  return onClick ? (
    <button type="button" className="cp-ui-nchip" onClick={onClick}>
      {body}
    </button>
  ) : (
    <span className="cp-ui-nchip">{body}</span>
  )
}

/** Label and value rows for the technical details. */
export function FactList({ rows }: { rows: { label: string; value: ReactNode; mono?: boolean }[] }) {
  return (
    <dl className="cp-ui-facts">
      {rows.map((row) => (
        <div key={row.label}>
          <dt>{row.label}</dt>
          <dd className={row.mono ? 'is-mono' : ''}>{row.value}</dd>
        </div>
      ))}
    </dl>
  )
}

/** One-sentence drawings for empty, loading and error states are the kit's EmptyState and StatusPanel; this is the small map drawing they sit on. */
export function MapDrawing({ kind }: { kind: 'empty' | 'assembling' | 'broken' }) {
  return (
    // lint-allow no-inline-svg: a state drawing, not an icon
    <svg className={`cp-ui-drawing is-${kind}`} viewBox="0 0 160 80" width={160} height={80} aria-hidden="true">
      <rect className="cp-ui-d-rg" x={6} y={6} width={148} height={68} rx={12} />
      {kind === 'broken' ? (
        <>
          <path className="cp-ui-d-ed" d="M34,40 L66,40" />
          <path className="cp-ui-d-ed" d="M94,40 L126,40" />
          <circle className="cp-ui-d-nd" cx={26} cy={40} r={8} />
          <circle className="cp-ui-d-nd" cx={134} cy={40} r={8} />
        </>
      ) : (
        <>
          <path className="cp-ui-d-ed" d="M44,40 C60,40 64,24 80,24" />
          <path className="cp-ui-d-ed" d="M44,40 C60,40 64,56 80,56" />
          <path className="cp-ui-d-ed" d="M96,24 L116,24" />
          <circle className="cp-ui-d-nd" cx={34} cy={40} r={10} />
          <circle className="cp-ui-d-nd" cx={88} cy={24} r={8} />
          <circle className="cp-ui-d-nd" cx={88} cy={56} r={8} />
          <circle className="cp-ui-d-nd" cx={126} cy={24} r={6} />
        </>
      )}
    </svg>
  )
}
