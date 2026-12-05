// A deployment's stages drawn to one time scale (canvas "Next", every board): the same picture for a
// deploy going on, the ones before it, a short rollback and a stop at Workers. Presentational only: the
// caller says how long each part is and where the scale ends, so bars drawn side by side compare.

export type BarPart = {
  /** The canvas group (`stageRows` keys: plan, build, data, workers, routes). */
  key: string
  /** How long the part is drawn: what it took, or for a stage still going, what it usually takes. */
  ms: number
  state: 'done' | 'run' | 'next' | 'failed'
  /** `run` only: the share of `ms` already spent, 0 to 1. */
  fill?: number
}

/** `main` 12 px (a deployment's own page), `card` 8 px (a card), `row` 6 px (a list row). */
export type BarSize = 'main' | 'card' | 'row'

/**
 * One bar. `scaleMs` is the full width; parts past it are clipped. `past`: a deployment that no longer
 * serves (replaced, a history row), drawn lighter. `label` names the bar for screen readers.
 */
export function StageBar({
  parts,
  scaleMs,
  size = 'main',
  past = false,
  label,
}: {
  parts: BarPart[]
  scaleMs: number
  size?: BarSize
  past?: boolean
  label: string
}) {
  const pct = (ms: number) => `${Math.max(0, Math.min(100, (ms / Math.max(1, scaleMs)) * 100)).toFixed(2)}%`
  return (
    <span className="iii-cloud-sbar" data-size={size} data-past={past || undefined} role="img" aria-label={label}>
      {parts.map((p) => (
        <span key={p.key} className="iii-cloud-sbar-part" data-state={p.state} style={{ width: pct(p.ms) }}>
          {p.state === 'run' ? (
            <span
              className="iii-cloud-sbar-fill"
              style={{ width: `${Math.round(Math.max(0, Math.min(1, p.fill ?? 0)) * 100)}%` }}
            />
          ) : null}
        </span>
      ))}
    </span>
  )
}

/** Where the scale ends: the longest bar drawn, rounded up to the next 20 s so the bars never touch the edge. */
export function barScale(totalsMs: number[]): number {
  const longest = Math.max(0, ...totalsMs)
  return Math.ceil((longest + 1) / 20_000) * 20_000
}
