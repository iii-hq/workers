/**
 * Pieces the console's kit does not have, built from its tokens (see the
 * report's list): sparkline, slot cells, memory bar, numbered pin, count tile,
 * node chip and a fact list.
 */

import { Meter, Timestamp } from '@iii-dev/native-ui-web/parts'
import type { ReactNode } from 'react'
import { glyphIcon, TILE_GLYPH } from './glyphs'
import { type GlyphName, type Tone } from './model'
import { minutesWord } from './model-work'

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
    <span className="nui-root cp-ui-mbar" aria-hidden="true">
      <Meter segments={[{ value: fraction ?? 0, color: warn ? 'var(--color-warn)' : 'var(--color-ink-faint)' }]} max={1} thickness={6} />
    </span>
  )
}

/** How long ago, in the page's words ("3 min"), kept current by itself. The full moment shows on hover. */
export function Age({ at }: { at: number | null | undefined }) {
  return <Timestamp at={at ?? null} format={(from, now) => minutesWord(from, now) ?? ''} />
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
