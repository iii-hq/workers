import {
  type DateTimePreferences,
  formatDateTime,
} from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { useLayoutEffect, useMemo, useRef } from 'react'

function formatTick(t: number, format: DateTimePreferences): string {
  return formatDateTime(
    t,
    {
      locale: 'en-US',
      date: false,
      time: {
        hour12: false,
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
      },
    },
    format,
  )
}

// Favor the most recent complete label. Tick marks remain at the full cadence.
export function fitLabels(
  labels: { left: number; width: number }[],
  nowX: number,
) {
  const visible = labels.map(() => false)
  let edge = nowX
  for (let i = labels.length - 1; i >= 0; i--) {
    const { left, width } = labels[i]
    if (left + width > edge) continue
    visible[i] = true
    edge = left - 4
  }
  return visible
}

export function RulerLabels({
  ticks,
  timeBase,
  pxPerMs,
  nowX,
}: {
  ticks: number[]
  timeBase: number
  pxPerMs: number
  nowX: number
}) {
  const format = useDateTimeFormat()
  const ref = useRef<HTMLDivElement>(null)
  const labels = useMemo(
    () =>
      ticks.map((t) => ({
        t,
        left: (t - timeBase) * pxPerMs + 4,
        text: formatTick(t, format),
      })),
    [ticks, timeBase, pxPerMs, format],
  )
  useLayoutEffect(() => {
    if (!ref.current) return
    const nodes = Array.from(ref.current.querySelectorAll('span'))
    function fit() {
      const visible = fitLabels(
        nodes.map((node, i) => ({
          left: labels[i].left,
          width: node.getBoundingClientRect().width,
        })),
        nowX,
      )
      nodes.forEach((node, i) => {
        // Never `visible`: that would show through where the whole tab is hidden.
        node.style.visibility = visible[i] ? '' : 'hidden'
      })
    }
    fit()
    // Font loading and zoom can change label widths after first paint.
    const observer = new ResizeObserver(fit)
    for (const node of nodes) observer.observe(node)
    return () => observer.disconnect()
  }, [labels, nowX])
  return (
    <div
      ref={ref}
      className="absolute inset-0 font-mono text-[11px] text-muted-foreground tabular-nums whitespace-nowrap"
    >
      {labels.map(({ t, left, text }) => (
        <span
          key={t}
          className="absolute top-1/2 -translate-y-1/2"
          style={{ left }}
        >
          {text}
        </span>
      ))}
    </div>
  )
}
