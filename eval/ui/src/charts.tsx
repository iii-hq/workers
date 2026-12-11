import { type ReactNode, useEffect, useRef, useState } from 'react'
import { axis, fmtMean, fmtNum, swarm } from './model'

const R = 4.5
const STEP = 2 * R + 1
const LABEL_W = 96

function useWidth() {
  const ref = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  useEffect(() => {
    const el = ref.current
    if (!el || typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(([e]) => setWidth(Math.floor(e.contentRect.width)))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  return [ref, width] as const
}

const mean = (xs: number[]) => xs.reduce((a, b) => a + b, 0) / xs.length

/** One dot per case, control above candidate, on one axis; dots that would touch stack. */
export function DotChart({ title, note, control, candidate, unit }: { title: string; note?: ReactNode; control: number[]; candidate: number[]; unit: string }) {
  const [ref, width] = useWidth()
  const sides = [
    { label: 'Control', kind: 'control', values: control },
    { label: 'Candidate', kind: 'candidate', values: candidate },
  ].filter((s) => s.values.length)
  if (!sides.length) return null
  const W = Math.max(width, 260)
  const { lo, hi, ticks } = axis(sides.flatMap((s) => s.values))
  const x1 = W - 18
  const sx = (v: number) => LABEL_W + ((v - lo) / (hi - lo)) * (x1 - LABEL_W)
  let top = 0
  const bands = sides.map((s) => {
    const sorted = [...s.values].sort((a, b) => a - b)
    const levels = swarm(sorted.map(sx), STEP)
    const deep = Math.max(...levels.map(Math.abs))
    // a tall stack (many equal values) overlaps its dots rather than growing past four steps each way
    const dy = deep > 4 ? (4 * STEP) / deep : STEP
    const h = Math.max((2 * Math.min(deep, 4) + 1) * STEP + 14, 40)
    const band = { ...s, sorted, levels, dy, y: top, h, mean: mean(s.values) }
    top += h
    return band
  })
  const H = top + 30
  const label = `${title}: ${bands.map((b) => `${b.label.toLowerCase()} mean ${fmtMean(b.mean)} over ${b.values.length} cases`).join(', ')}`
  return (
    <figure className="eval-ui-chart">
      <figcaption className="eval-ui-chart__head">
        <span className="eval-ui-chart__title">{title}</span>
        {note ? <span className="eval-ui-hint">{note}</span> : null}
      </figcaption>
      <div ref={ref}>
        {width > 0 ? (
          // lint-allow no-inline-svg: a data chart drawn from the proof's values, not an icon
          <svg width={W} height={H} viewBox={`0 0 ${W} ${H}`} role="img" aria-label={label} className="eval-ui-chart__svg">
            {bands.map((b) => {
              const cy = b.y + b.h / 2
              const mx = sx(b.mean)
              return (
                <g key={b.kind}>
                  <text x={0} y={cy - 2} className="eval-ui-chart__side">{b.label}</text>
                  <text x={0} y={cy + 12} className="eval-ui-chart__tick">mean {fmtMean(b.mean)}</text>
                  <line x1={LABEL_W} x2={x1} y1={cy} y2={cy} className="eval-ui-chart__grid" />
                  <line x1={mx} x2={mx} y1={b.y + 3} y2={b.y + b.h - 3} className="eval-ui-chart__mean" />
                  {b.sorted.map((v, i) => (
                    <circle key={i} cx={sx(v)} cy={cy + b.levels[i] * b.dy} r={R} className={`eval-ui-dot eval-ui-dot--${b.kind}`}>
                      <title>{`${b.label}: ${fmtMean(v)} ${unit}`}</title>
                    </circle>
                  ))}
                </g>
              )
            })}
            <line x1={LABEL_W} x2={x1} y1={top + 4} y2={top + 4} className="eval-ui-chart__axis" />
            {ticks.map((t) => (
              <text key={t} x={sx(t)} y={top + 20} textAnchor="middle" className="eval-ui-chart__tick">{fmtNum(t, 1)}</text>
            ))}
          </svg>
        ) : null}
      </div>
    </figure>
  )
}

export function ChartLegend() {
  return (
    <p className="eval-ui-legend">
      <span><i className="eval-ui-key eval-ui-key--control" aria-hidden="true" />Control</span>
      <span><i className="eval-ui-key eval-ui-key--candidate" aria-hidden="true" />Candidate</span>
      <span><i className="eval-ui-key eval-ui-key--mean" aria-hidden="true" />Mean</span>
      <span className="eval-ui-hint">One dot per case</span>
    </p>
  )
}
